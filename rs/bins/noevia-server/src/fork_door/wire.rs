//! SSH transport, shared upstream sender (`send_upstream`), single HTTP/SSE/non-101 response pump
//! (holding pooled line AND semaphore permit until EOF), 50 MB streaming uploads with idle-progress
//! timeout and `413`, and WebSocket relay (binary allowed ONLY on `/ws/voice`).

use super::handover::{is_bare_root_nav, is_top_level_doc_nav, origin_equals, same_origin_ok, signed_out_response};
use super::headers::{sanitize_request_headers, sanitize_response_headers, single_cookie, single_header};
use super::session::{ensure_t3_door_session, session_still_live_sync, DoorSession, LiveSet, LiveToken};
use super::settings::{
    decode_canonical_b64url_32, note, Settings, ALLOWED_WS_PATHS, CONNECT_TIMEOUT, DOOR_COOKIE,
    HOST_ALIAS, HTTP_QUEUE_TIMEOUT, MAX_REQ_BODY, MAX_WS_FRAME_BYTES, REJECT_WS_BINARY,
    RESPONSE_IDLE_TIMEOUT, TOO_MANY_RETRY_AFTER, VOICE_WS_PATH,
};
use super::ws_guard::WsFrameGuard;
use super::{not_found_response, plain_down_response, sha256_bytes, State};
use crate::{egress, identity, App};
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode, Uri};
use bytes::Bytes;
use http_body::Body as HttpBody;
use http_body_util::{BodyExt, Limited};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::timeout;

pub struct SshPipe {
    stdout: ChildStdout,
    stdin: ChildStdin,
    _child: Child,
}

impl SshPipe {
    pub fn open(line: &super::novie_tab::door::Line) -> std::io::Result<Self> {
        let mut child = line.start(HOST_ALIAS)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "ssh stdio missing"));
        };
        Ok(Self { stdout, stdin, _child: child })
    }
}

impl AsyncRead for SshPipe {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdout).poll_read(cx, buf)
    }
}

impl AsyncWrite for SshPipe {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stdin).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdin).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdin).poll_shutdown(cx)
    }
}

/// Tracks EOF, >limit detection (`413` instead of `502` + `mark_down`), and upload byte progress
/// so a slow moving 50 MB upload is NOT killed at 30 s while a stalled one times out.
pub struct EofTrackBody<B> {
    inner: B,
    done: Arc<AtomicBool>,
    too_large: Arc<AtomicBool>,
    last_progress_ms: Arc<AtomicI64>,
}

impl<B> EofTrackBody<B> {
    pub fn new(inner: B) -> (Self, Arc<AtomicBool>) {
        let (b, done, _, _) = Self::new_tracked(inner);
        (b, done)
    }

    pub fn new_tracked(inner: B) -> (Self, Arc<AtomicBool>, Arc<AtomicBool>, Arc<AtomicI64>) {
        let done = Arc::new(AtomicBool::new(false));
        let too_large = Arc::new(AtomicBool::new(false));
        let last_progress_ms = Arc::new(AtomicI64::new(identity::now_ms()));
        (
            Self {
                inner,
                done: Arc::clone(&done),
                too_large: Arc::clone(&too_large),
                last_progress_ms: Arc::clone(&last_progress_ms),
            },
            done,
            too_large,
            last_progress_ms,
        )
    }
}

fn is_length_limit_error(err: &(dyn std::error::Error + 'static)) -> bool {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(e) = cur {
        if e.is::<http_body_util::LengthLimitError>() { return true; }
        cur = e.source();
    }
    false
}

impl<B> HttpBody for EofTrackBody<B>
where
    B: HttpBody<Error = axum::BoxError> + Unpin,
{
    type Data = B::Data;
    type Error = B::Error;
    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        match Pin::new(&mut self.inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => {
                self.last_progress_ms.store(identity::now_ms(), Ordering::Release);
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(e))) => {
                if is_length_limit_error(e.as_ref()) {
                    self.too_large.store(true, Ordering::Release);
                }
                Poll::Ready(Some(Err(e)))
            }
            Poll::Ready(None) => {
                self.done.store(true, Ordering::Release);
                self.last_progress_ms.store(identity::now_ms(), Ordering::Release);
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
    fn is_end_stream(&self) -> bool {
        let ended = self.inner.is_end_stream();
        if ended { self.done.store(true, Ordering::Release); }
        ended
    }
    fn size_hint(&self) -> hyper::body::SizeHint { self.inner.size_hint() }
}

pub struct PooledConn {
    pub sender: egress::Http1SendRequest<EofTrackBody<Limited<Body>>>,
    driver: tokio::task::AbortHandle,
    pub last_used: Instant,
}

impl PooledConn {
    pub fn driver_abort(&self) -> tokio::task::AbortHandle { self.driver.clone() }

    #[cfg(test)]
    pub(super) async fn mock_for_test() -> Result<(Self, tokio::io::DuplexStream), hyper::Error> {
        let (client, server) = tokio::io::duplex(1024);
        let (sender, conn) = egress::http1_handshake_io(hyper_util::rt::TokioIo::new(client)).await?;
        let driver = egress::spawn_in_context(async move { let _ = conn.with_upgrades().await; });
        Ok((
            Self { sender, driver: driver.abort_handle(), last_used: Instant::now() },
            server,
        ))
    }
}

impl Drop for PooledConn {
    fn drop(&mut self) { self.driver.abort(); }
}

/// Opens a new SSH pipe + HTTP/1.1 connection. When `live` is supplied, registers the driver
/// inside `live` immediately (returns `Err(())` if the session closed during connect).
pub async fn open_http_conn(
    line: &super::novie_tab::door::Line,
    live: Option<&Arc<LiveSet>>,
) -> Result<(PooledConn, Option<LiveToken>), ()> {
    if live.is_some_and(|l| l.is_closed()) { return Err(()); }
    let pipe = SshPipe::open(line).map_err(|_| ())?;
    let (sender, conn) = timeout(CONNECT_TIMEOUT, egress::http1_handshake_io(hyper_util::rt::TokioIo::new(pipe)))
        .await.map_err(|_| ())?.map_err(|_| ())?;
    let driver = egress::spawn_in_context(async move { let _ = conn.with_upgrades().await; });
    let pooled = PooledConn { sender, driver: driver.abort_handle(), last_used: Instant::now() };
    let tok = match live {
        Some(l) => Some(l.register_task(pooled.driver.clone()).ok_or(())?),
        None => None,
    };
    Ok((pooled, tok))
}

fn wants_json(h: &HeaderMap) -> bool {
    h.get(header::ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|s| s.to_ascii_lowercase().contains("application/json"))
}

fn starting_response(json_reply: bool) -> Response<Body> {
    let mut r = plain_down_response(StatusCode::SERVICE_UNAVAILABLE, "Starting…", None, json_reply);
    r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("6"));
    r
}

fn too_many_connections_response(json_reply: bool) -> Response<Body> {
    let mut r = plain_down_response(StatusCode::TOO_MANY_REQUESTS, "Too many connections.", None, json_reply);
    r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static(TOO_MANY_RETRY_AFTER));
    r
}

/// RAII guard owning both the active upstream HTTP slot (`http_slots`) and the bounded queue
/// admission permit (`http_admitted`). Field order releases `_active` before `_admit` so queued
/// waiters claim freed slots ahead of new arrivals; drop on EOF, cancel, timeout, or panic leaks nothing.
pub(super) struct HttpSlotGuard {
    _active: OwnedSemaphorePermit,
    _admit: OwnedSemaphorePermit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HttpSlotReject {
    QueueFull,
    QueueTimeout,
}

/// Fails closed immediately with `QueueFull` when `http_admitted` is saturated, and fails closed
/// with `QueueTimeout` if no active slot opens within `queue_timeout`.
pub(super) async fn acquire_http_slot(
    state: &State,
    queue_timeout: Duration,
) -> Result<HttpSlotGuard, HttpSlotReject> {
    let admit = Arc::clone(&state.http_admitted)
        .try_acquire_owned()
        .map_err(|_| HttpSlotReject::QueueFull)?;
    let active = timeout(queue_timeout, Arc::clone(&state.http_slots).acquire_owned())
        .await
        .map_err(|_| HttpSlotReject::QueueTimeout)?
        .map_err(|_| HttpSlotReject::QueueFull)?;
    Ok(HttpSlotGuard { _active: active, _admit: admit })
}

fn wants_upgrade(h: &HeaderMap) -> bool {
    h.contains_key(header::UPGRADE)
        || h.get_all(header::CONNECTION).iter().any(|v| v.to_str().is_ok_and(|s| s.to_ascii_lowercase().contains("upgrade")))
}

fn has_upgrade_token(h: &HeaderMap) -> bool {
    let mut has_conn_upgrade = false;
    for v in h.get_all(header::CONNECTION) {
        let Ok(s) = v.to_str() else { return false; };
        if s.split(',').any(|t| t.trim().eq_ignore_ascii_case("upgrade")) {
            has_conn_upgrade = true;
        }
    }
    has_conn_upgrade
}

fn is_valid_ws_key(k: &str) -> bool {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    k.len() == 24
        && k.ends_with("==")
        && STANDARD.decode(k).ok().is_some_and(|b| b.len() == 16 && STANDARD.encode(&b) == k)
}

pub(super) fn is_ws_handshake(method: &Method, h: &HeaderMap) -> bool {
    if h.contains_key(header::TRANSFER_ENCODING) { return false; }
    if !matches!(single_header(h, "content-length"), Ok(None) | Ok(Some("0"))) { return false; }
    *method == Method::GET
        && has_upgrade_token(h)
        && matches!(single_header(h, "upgrade"), Ok(Some(u)) if u.eq_ignore_ascii_case("websocket"))
        && matches!(single_header(h, "sec-websocket-version"), Ok(Some("13")))
        && matches!(single_header(h, "sec-websocket-key"), Ok(Some(k)) if is_valid_ws_key(k))
}

/// WebSocket-only origin rule (Chromium omits `Sec-Fetch-Site` on WS upgrades):
/// `Origin` must match `settings.door_origin` exactly once, and `Sec-Fetch-Site`
/// must be either absent or exactly `same-origin`.
pub(super) fn ws_origin_ok(h: &HeaderMap, expected: &str) -> bool {
    match single_header(h, "sec-fetch-site") {
        Ok(None) | Ok(Some("same-origin")) => {}
        _ => return false,
    }
    origin_equals(h, expected)
}

fn method_allowed(m: &Method) -> bool {
    matches!(*m, Method::GET | Method::HEAD | Method::POST | Method::PUT | Method::PATCH | Method::DELETE | Method::OPTIONS)
}

fn is_sse(h: &HeaderMap) -> bool {
    h.get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.trim_start().to_ascii_lowercase().starts_with("text/event-stream"))
}

fn req_wants_sse(h: &HeaderMap) -> bool {
    h.get_all(header::ACCEPT).iter().any(|v| {
        v.to_str().is_ok_and(|s| {
            s.split(',').next().is_some_and(|first| {
                first
                    .split(';')
                    .next()
                    .is_some_and(|m| m.trim().eq_ignore_ascii_case("text/event-stream"))
            })
        })
    })
}

fn upstream_says_close(h: &HeaderMap) -> bool {
    h.get_all(header::CONNECTION).iter().any(|v| v.to_str().is_ok_and(|s| s.split(',').any(|t| t.trim().eq_ignore_ascii_case("close"))))
}

fn navigation_origin_ok(h: &HeaderMap, expected: &str) -> bool {
    match single_header(h, "sec-fetch-site") {
        Ok(Some("same-origin" | "none")) => {}
        _ => return false,
    }
    match single_header(h, "origin") {
        Ok(None) => true,
        Ok(Some(v)) => !v.eq_ignore_ascii_case("null") && v.eq_ignore_ascii_case(expected),
        Err(()) => false,
    }
}

/// Awaits `send_request` with an idle-progress watchdog: resets whenever upload chunks arrive,
/// fires only after `idle_limit` with zero progress (never kills a moving 50 MB upload at 30 s).
async fn send_with_idle_progress<F>(fut: F, last_progress_ms: &AtomicI64, idle_limit: Duration) -> Result<hyper::Response<hyper::body::Incoming>, ()>
where
    F: std::future::Future<Output = Result<hyper::Response<hyper::body::Incoming>, hyper::Error>>,
{
    tokio::pin!(fut);
    let poll_step = Duration::from_millis(250).min(idle_limit / 4 + Duration::from_millis(1));
    loop {
        tokio::select! {
            res = &mut fut => return res.map_err(|_| ()),
            _ = tokio::time::sleep(poll_step) => {
                let last = last_progress_ms.load(Ordering::Acquire);
                let idle_ms = identity::now_ms().saturating_sub(last);
                if idle_ms >= idle_limit.as_millis() as i64 {
                    return Err(());
                }
            }
        }
    }
}

/// Shared upstream exchange for both HTTP and WebSocket paths (strips absolute-form URI,
/// registers driver in `LiveSet` before first byte, manages `mark_down`/`mark_up`, `413`, `401`).
#[allow(clippy::too_many_arguments, clippy::result_large_err)]
async fn send_upstream(
    settings: &Settings,
    state: &State,
    session: &DoorSession,
    mut req: Request<Body>,
    ws: bool,
    max_body: usize,
    allow_reuse: bool,
    json_reply: bool,
) -> Result<(PooledConn, Option<LiveToken>, hyper::Response<hyper::body::Incoming>, Arc<AtomicBool>), Response<Body>> {
    // Strip any scheme/authority (never forward absolute-form URIs to T3).
    let pq = req.uri().path_and_query()
        .and_then(|p| p.as_str().parse::<Uri>().ok())
        .ok_or_else(not_found_response)?;
    *req.uri_mut() = pq;
    if !ws {
        match single_header(req.headers(), "content-length") {
            Ok(Some(raw)) => {
                let Ok(cl) = raw.trim().parse::<u64>() else {
                    return Err(not_found_response());
                };
                if cl > max_body as u64 {
                    return Err(plain_down_response(StatusCode::PAYLOAD_TOO_LARGE, "Upload too large.", None, json_reply));
                }
            }
            Ok(None) => {}
            Err(()) => return Err(not_found_response()),
        }
    }
    let (mut parts, body) = req.into_parts();
    parts.headers = sanitize_request_headers(&parts.headers, ws, &session.vaulted_cookie_pairs());
    let (tracked, req_done, too_large, last_progress) = EofTrackBody::new_tracked(Limited::new(body, max_body));
    let (mut pooled, tok) = if allow_reuse {
        let mut reused = None;
        if let Some((mut c, t)) = session.live.take_idle_registered() {
            if matches!(timeout(CONNECT_TIMEOUT, c.sender.ready()).await, Ok(Ok(()))) {
                reused = Some((c, Some(t)));
            }
        }
        match reused {
            Some(pair) => pair,
            None => open_http_conn(&settings.line, Some(&session.live)).await.map_err(|_| {
                if session.live.is_closed() { return not_found_response(); }
                state.mark_down();
                plain_down_response(StatusCode::BAD_GATEWAY, "Not answering right now.", Some(&state.down_since_rfc3339()), json_reply)
            })?,
        }
    } else {
        open_http_conn(&settings.line, Some(&session.live)).await.map_err(|_| {
            if session.live.is_closed() { return not_found_response(); }
            state.mark_down();
            plain_down_response(StatusCode::BAD_GATEWAY, "Not answering right now.", Some(&state.down_since_rfc3339()), json_reply)
        })?
    };
    let res = match send_with_idle_progress(
        pooled.sender.send_request(Request::from_parts(parts, tracked)),
        &last_progress,
        RESPONSE_IDLE_TIMEOUT,
    ).await {
        Ok(r) => r,
        Err(()) => {
            if session.live.is_closed() {
                return Err(not_found_response());
            }
            if too_large.load(Ordering::Acquire) {
                return Err(plain_down_response(StatusCode::PAYLOAD_TOO_LARGE, "Upload too large.", None, json_reply));
            }
            state.mark_down();
            return Err(plain_down_response(StatusCode::BAD_GATEWAY, "Not answering right now.", Some(&state.down_since_rfc3339()), json_reply));
        }
    };
    state.mark_up();
    if res.status() == StatusCode::UNAUTHORIZED && settings.door_auth.is_some() {
        let _ = ensure_t3_door_session(settings, session, true).await;
        return Err(starting_response(json_reply));
    }
    Ok((pooled, tok, res, req_done))
}

pub async fn serve_proxied(
    app: &Arc<App>,
    settings: &Settings,
    state: &State,
    rate_key: &str,
    mut req: Request<Body>,
) -> Response<Body> {
    let since = Instant::now();
    let req_path = req.uri().path().to_owned();
    let has_query = req.uri().query().is_some();
    let json_reply = wants_json(req.headers());
    if !method_allowed(req.method()) { return not_found_response(); }
    let ws = wants_upgrade(req.headers());
    if ws {
        if !ALLOWED_WS_PATHS.contains(&req_path.as_str())
            || !is_ws_handshake(req.method(), req.headers())
            || !ws_origin_ok(req.headers(), &settings.door_origin)
        {
            note("ws", "bad_origin", since);
            return not_found_response();
        }
    } else {
        let ok = if is_top_level_doc_nav(req.method(), req.headers()) {
            navigation_origin_ok(req.headers(), &settings.door_origin)
        } else {
            same_origin_ok(req.headers(), &settings.door_origin, !matches!(*req.method(), Method::GET | Method::HEAD))
        };
        if !ok { note("proxy", "bad_origin", since); return not_found_response(); }
    }
    // Rule 2: no valid session = bare not_found_response() (no Set-Cookie). The one exception is
    // the bare address opened as a page, which is sent to the sign-in.
    let bare_root = is_bare_root_nav(req.method(), req.uri(), req.headers());
    // A session that is known here but no longer valid gets that same exception.
    let ended = || {
        if bare_root {
            signed_out_response(settings, state, rate_key, true)
        } else {
            not_found_response()
        }
    };
    let Some(token) = single_cookie(req.headers(), DOOR_COOKIE).ok().flatten()
        .filter(|t| decode_canonical_b64url_32(t).is_some()) else {
        note("proxy", "no_cookie", since);
        return signed_out_response(settings, state, rate_key, bare_root);
    };
    let hash = sha256_bytes(&token);
    let Some(session) = state.sessions.lock().ok().and_then(|m| m.get(&hash).cloned()) else {
        return signed_out_response(settings, state, rate_key, bare_root);
    };
    if session.revoked.load(Ordering::Acquire) || session.live.is_closed() || identity::now_ms() >= session.expires_at_ms {
        return ended();
    }
    // Rule 1: check Noevia DB on EVERY request before forwarding.
    let (app_c, sid_c, acc_c, ep) = (Arc::clone(app), session.main_session_id_hash.clone(), session.account_id.clone(), session.credential_epoch);
    let db_alive = timeout(
        settings.hard_cut.min(CONNECT_TIMEOUT),
        tokio::task::spawn_blocking(move || session_still_live_sync(&app_c, &sid_c, &acc_c, ep).unwrap_or(false)),
    ).await.is_ok_and(|r| r.unwrap_or(false));
    if !db_alive {
        session.cut(Some(settings), Some(state), "closed_recheck");
        note("proxy", "db_revoked", since);
        return ended();
    }
    match ensure_t3_door_session(settings, &session, false).await {
        Ok(true) => {}
        Ok(false) | Err(()) => {
            if session.revoked.load(Ordering::Acquire) || session.live.is_closed() {
                return not_found_response();
            }
            return starting_response(json_reply);
        }
    }
    if ws {
        let Ok(permit) = Arc::clone(&state.ws_slots).try_acquire_owned() else {
            return too_many_connections_response(json_reply);
        };
        let on_upgrade = hyper::upgrade::on(&mut req);
        return relay_ws(settings, state, session, req, on_upgrade, permit, req_path, json_reply, since).await;
    }
    let mut sse_permit = if req_wants_sse(req.headers()) {
        match Arc::clone(&state.sse_slots).try_acquire_owned() {
            Ok(p) => Some(p),
            Err(_) => {
                if session.revoked.load(Ordering::Acquire) || session.live.is_closed() {
                    return not_found_response();
                }
                return too_many_connections_response(json_reply);
            }
        }
    } else {
        None
    };
    let Ok(slot) = acquire_http_slot(state, HTTP_QUEUE_TIMEOUT).await else {
        if session.revoked.load(Ordering::Acquire) || session.live.is_closed() {
            return not_found_response();
        }
        return too_many_connections_response(json_reply);
    };
    let (pooled, _tok, res, req_done) = match send_upstream(
        settings, state, &session, req, false, MAX_REQ_BODY, true, json_reply,
    ).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let (mut rparts, incoming) = res.into_parts();
    if rparts.status == StatusCode::SWITCHING_PROTOCOLS {
        note("http", "unexpected_101", since);
        return plain_down_response(StatusCode::BAD_GATEWAY, "Unsafe response refused.", None, json_reply);
    }
    // Check Connection: close BEFORE sanitize_response_headers strips Connection!
    let says_close = upstream_says_close(&rparts.headers);
    if let Err(reason) = sanitize_response_headers(&mut rparts.headers, rparts.status, &req_path, has_query, settings, &session.upstream_cookies) {
        note("http", reason, since);
        return plain_down_response(StatusCode::BAD_GATEWAY, "Unsafe response refused.", None, json_reply);
    }
    let sse = is_sse(&rparts.headers);
    if sse {
        if sse_permit.is_none() {
            match Arc::clone(&state.sse_slots).try_acquire_owned() {
                Ok(p) => sse_permit = Some(p),
                Err(_) => {
                    drop(incoming);
                    drop(pooled);
                    if session.revoked.load(Ordering::Acquire) || session.live.is_closed() {
                        return not_found_response();
                    }
                    return too_many_connections_response(json_reply);
                }
            }
        }
    } else {
        sse_permit = None;
    }
    let reusable = !says_close && !sse;
    stream_http_response(session, rparts, incoming, pooled, slot, sse_permit, reusable, req_done, since)
}

/// ONE shared body pump for HTTP, SSE, `Connection: close`, and non-101 WS responses.
/// Holds `pooled`, `sse_slot` (when SSE), AND `slot` INSIDE the pump until EOF / client disconnect / timeout.
#[allow(clippy::too_many_arguments)]
fn stream_http_response(
    session: Arc<DoorSession>,
    rparts: axum::http::response::Parts,
    mut incoming: hyper::body::Incoming,
    pooled: PooledConn,
    slot: HttpSlotGuard,
    sse_slot: Option<OwnedSemaphorePermit>,
    reusable: bool,
    req_done: Arc<AtomicBool>,
    since: Instant,
) -> Response<Body> {
    let sse = is_sse(&rparts.headers);
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(16);
    let sess_c = Arc::clone(&session);
    let pump = egress::spawn_in_context(async move {
        // Drop order (reverse): `conn` aborts its driver BEFORE releasing `_sse_slot` and `_slot`.
        let _slot = slot;
        let _sse_slot = sse_slot;
        let mut conn = Some(pooled);
        let outcome = loop {
            let next = if sse {
                tokio::select! {
                    _ = tx.closed() => break "client_closed",
                    f = incoming.frame() => f,
                }
            } else {
                tokio::select! {
                    _ = tx.closed() => break "client_closed",
                    r = timeout(RESPONSE_IDLE_TIMEOUT, incoming.frame()) => match r {
                        Ok(f) => f,
                        Err(_) => break "idle_timeout",
                    },
                }
            };
            match next {
                Some(Ok(f)) => {
                    if let Ok(data) = f.into_data() {
                        if tx.send(Ok(data)).await.is_err() { break "client_closed"; }
                    }
                }
                Some(Err(_)) => { let _ = tx.send(Err(std::io::Error::other("upstream read failed"))).await; break "upstream_error"; }
                None => break "ok",
            }
        };
        if outcome == "ok" && reusable && req_done.load(Ordering::Acquire) {
            if let Some(c) = conn.take() { let _ = sess_c.live.put_idle(c); }
        }
        note("http", outcome, since);
    });
    let token = session.live.register_task(pump.abort_handle());
    if token.is_none() { return not_found_response(); }
    let stream = futures_util::stream::unfold((rx, token), |(mut rx, tok)| async move {
        rx.recv().await.map(|item| (item, (rx, tok)))
    });
    Response::from_parts(rparts, Body::from_stream(stream))
}

#[allow(clippy::too_many_arguments)]
async fn relay_ws(
    settings: &Settings,
    state: &State,
    session: Arc<DoorSession>,
    req: Request<Body>,
    on_upgrade: hyper::upgrade::OnUpgrade,
    permit: OwnedSemaphorePermit,
    req_path: String,
    json_reply: bool,
    since: Instant,
) -> Response<Body> {
    let Some(expected_accept) = single_header(req.headers(), "sec-websocket-key")
        .ok().flatten()
        .map(|k| screen_view::accept_key(k.as_bytes()))
    else {
        return not_found_response();
    };
    let (pooled, _tok, mut res, _req_done) = match send_upstream(
        settings, state, &session, req, true, 0, false, json_reply,
    ).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    if res.status() != StatusCode::SWITCHING_PROTOCOLS {
        note("ws", "non_101_refused", since);
        drop(res);
        drop(pooled);
        return not_found_response();
    }
    if res.headers().contains_key(header::SET_COOKIE) {
        note("ws", "set_cookie_refused", since);
        drop(res);
        drop(pooled);
        return not_found_response();
    }
    let upgrade_ok = matches!(single_header(res.headers(), "upgrade"), Ok(Some(u)) if u.eq_ignore_ascii_case("websocket"));
    let conn_ok = has_upgrade_token(res.headers());
    let Some(accept) = single_header(res.headers(), "sec-websocket-accept")
        .ok().flatten()
        .filter(|s| *s == expected_accept)
        .and_then(|s| HeaderValue::from_str(s).ok()) else {
        note("ws", "bad_accept", since);
        drop(res);
        drop(pooled);
        return not_found_response();
    };
    if !upgrade_ok || !conn_ok {
        note("ws", "bad_upgrade_reply", since);
        drop(res);
        drop(pooled);
        return not_found_response();
    }
    let proto = match single_header(res.headers(), "sec-websocket-protocol") {
        Ok(Some(p)) => HeaderValue::from_str(p).ok(),
        Ok(None) => None,
        Err(()) => {
            drop(res);
            drop(pooled);
            return not_found_response();
        }
    };
    let up_upgrade = hyper::upgrade::on(&mut res);
    let reject_binary = REJECT_WS_BINARY && req_path != VOICE_WS_PATH;
    let (tok_tx, tok_rx) = tokio::sync::oneshot::channel();
    let sess_c = Arc::clone(&session);
    let relay = egress::spawn_in_context(async move {
        let _keep = (pooled, permit);
        let Ok(_live_tok) = tok_rx.await else { return; };
        let (cli, up) = match timeout(CONNECT_TIMEOUT, async { tokio::try_join!(on_upgrade, up_upgrade) }).await {
            Ok(Ok(pair)) => pair,
            Ok(Err(_)) => { note("ws", "upgrade_err", since); return; }
            Err(_) => { note("ws", "upgrade_timeout", since); return; }
        };
        let (mut cr, mut cw) = tokio::io::split(hyper_util::rt::TokioIo::new(cli));
        let (mut ur, mut uw) = tokio::io::split(hyper_util::rt::TokioIo::new(up));
        let mut c2u_guard = WsFrameGuard::new(MAX_WS_FRAME_BYTES, true, reject_binary);
        let mut u2c_guard = WsFrameGuard::new(MAX_WS_FRAME_BYTES, false, reject_binary);
        let c2u = async {
            let mut buf = vec![0u8; 16384];
            loop {
                let Ok(n) = cr.read(&mut buf).await else { break "client_err"; };
                if n == 0 { break "ok"; }
                let Some(chunk) = buf.get(..n) else { break "client_err"; };
                if let Err(e) = c2u_guard.feed(chunk) { break e.word(); }
                if uw.write_all(chunk).await.is_err() { break "upstream_err"; }
            }
        };
        let u2c = async {
            let mut buf = vec![0u8; 16384];
            loop {
                let Ok(n) = ur.read(&mut buf).await else { break "upstream_err"; };
                if n == 0 { break "ok"; }
                let Some(chunk) = buf.get(..n) else { break "upstream_err"; };
                if let Err(e) = u2c_guard.feed(chunk) { break e.word(); }
                if cw.write_all(chunk).await.is_err() { break "client_err"; }
            }
        };
        let word = tokio::select! { w = c2u => w, w = u2c => w };
        let _ = sess_c.revoked.load(Ordering::Acquire);
        note("ws", word, since);
    });
    let Some(live_tok) = session.live.register_task(relay.abort_handle()) else {
        return not_found_response();
    };
    let _ = tok_tx.send(live_tok);
    let mut out = Response::new(Body::empty());
    *out.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    out.headers_mut().insert(header::SEC_WEBSOCKET_ACCEPT, accept);
    if let Some(p) = proto { out.headers_mut().insert(header::SEC_WEBSOCKET_PROTOCOL, p); }
    out.headers_mut().insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    out.headers_mut().insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    out
}