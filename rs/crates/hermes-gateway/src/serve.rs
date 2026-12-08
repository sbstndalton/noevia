//! The HTTP listener, the upstream client and streaming.
//!
//! Served under [`MOUNT`] only, so a reverse proxy can hand `/hermes/*` of the web origin to this
//! process unchanged. Order per request: switch, pause, route allowlist, sign-in, body (bounded),
//! the decisions in [`crate::gateway`], then one fresh connection to that account's instance. No
//! proxy settings, no name lookup, no redirects: the address comes from the operator's table.
//!
//! Ids in Hermes's answer are saved to the ledger before the bytes that carry them reach the client.
//! Log lines hold the status, the route, the derived profile and how the user signed in; never a
//! header value, a body or a key.

use crate::body::MAX_BODY_BYTES;
use crate::gateway::{AccountPolicy, InboundRequest, Prepared, Refusal, UpstreamRequest};
use crate::headers::{filter_response_headers, valid_session_id};
use crate::identity::{AuthenticatedUser, ProfileName};
use crate::ids::{body_names_ids, from_json, SseScanner};
use crate::ledger::Kind;
use crate::login::LoginRefusal;
use crate::routes::{self, Route, SessionOp};
use crate::settings::Live;
use bytes::Bytes;
use http_body::{Frame, SizeHint};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::header::{HeaderName, HeaderValue, CACHE_CONTROL, CONTENT_TYPE, HOST};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use server_auth::Creds;
use std::collections::HashMap;
use std::convert::Infallible;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::{TcpListener, TcpSocket};
use tokio::sync::{mpsc, Semaphore};
use tokio::time::{sleep, timeout};

/// The only path prefix served.
pub const MOUNT: &str = "/hermes";

/// Largest answer buffered to read ids from it.
const MAX_BUFFERED_RESPONSE: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub header_read: Duration,
    pub body_read: Duration,
    pub connect: Duration,
    /// Until the instance's response headers (a non-streamed turn can run for minutes).
    pub response_head: Duration,
    /// Longest silence inside a response.
    pub idle: Duration,
    /// Longest a response may last.
    pub total: Duration,
    /// Requests in flight per account.
    pub per_account: usize,
    pub connections: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            header_read: Duration::from_secs(15),
            body_read: Duration::from_secs(30),
            connect: Duration::from_secs(5),
            response_head: Duration::from_secs(600),
            idle: Duration::from_secs(300),
            total: Duration::from_secs(1800),
            per_account: 8,
            connections: 256,
        }
    }
}

pub struct Service {
    /// `None` when the switch is off: every request is 404.
    live: Option<Live>,
    limits: Limits,
    in_flight: Mutex<HashMap<ProfileName, usize>>,
}

impl Service {
    pub fn new(live: Option<Live>, limits: Limits) -> Arc<Service> {
        Arc::new(Service {
            live,
            limits,
            in_flight: Mutex::new(HashMap::new()),
        })
    }

    fn live(&self) -> Option<&Live> {
        self.live.as_ref()
    }
}

/// One of an account's requests in flight, released when dropped.
struct Slot {
    service: Arc<Service>,
    profile: ProfileName,
}

impl Slot {
    fn take(service: &Arc<Service>, profile: &ProfileName) -> Option<Slot> {
        let mut map = service.in_flight.lock().ok()?;
        let count = map.entry(profile.clone()).or_insert(0);
        if *count >= service.limits.per_account {
            return None;
        }
        *count += 1;
        Some(Slot {
            service: Arc::clone(service),
            profile: profile.clone(),
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut map) = self.service.in_flight.lock() {
            if let Some(count) = map.get_mut(&self.profile) {
                *count = count.saturating_sub(1);
            }
        }
    }
}

/// The upstream connection's driver, stopped with whatever holds it.
struct Connection(tokio::task::JoinHandle<()>);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub enum Body {
    Full(Option<Bytes>),
    Stream(mpsc::Receiver<Result<Bytes, io::Error>>),
}

impl http_body::Body for Body {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        match self.get_mut() {
            Body::Full(data) => Poll::Ready(data.take().map(|d| Ok(Frame::data(d)))),
            Body::Stream(rx) => rx
                .poll_recv(cx)
                .map(|next| next.map(|r| r.map(Frame::data))),
        }
    }

    fn size_hint(&self) -> SizeHint {
        match self {
            Body::Full(data) => SizeHint::with_exact(data.as_ref().map_or(0, |d| d.len() as u64)),
            Body::Stream(_) => SizeHint::default(),
        }
    }
}

fn reply(status: u16, body: Bytes) -> Response<Body> {
    let mut res = Response::new(Body::Full(Some(body)));
    *res.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    secure(&mut res);
    res.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    res
}

fn secure(res: &mut Response<Body>) {
    let headers = res.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
}

fn error(status: u16, code: &'static str) -> Response<Body> {
    reply(status, Bytes::from(format!("{{\"error\":\"{code}\"}}")))
}

fn refusal(r: &Refusal) -> Response<Body> {
    let code = match r {
        Refusal::Disabled | Refusal::NotFound => "not_found",
        Refusal::Unauthenticated => "unauthorized",
        Refusal::BadHeader(_) => "refused_header",
        Refusal::BadBody(_) => "refused_body",
        Refusal::NotProvisioned => "not_provisioned",
        Refusal::Unavailable => "unavailable",
    };
    error(r.status(), code)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Answers one request.
pub async fn handle(service: Arc<Service>, req: Request<Incoming>) -> Response<Body> {
    let Some(live) = service.live() else {
        return refusal(&Refusal::Disabled);
    };
    // A pause file that cannot be checked counts as present.
    if live
        .pause_file
        .as_ref()
        .is_some_and(|p| !matches!(p.try_exists(), Ok(false)))
    {
        return error(503, "paused");
    }
    let full_path = req.uri().path().to_string();
    let Some(path) = full_path.strip_prefix(MOUNT).filter(|p| p.starts_with('/')) else {
        return refusal(&Refusal::NotFound);
    };
    let method = req.method().as_str().to_string();
    match routes::classify(&method, path) {
        Err(_) => return refusal(&Refusal::NotFound),
        Ok(route) if route.is_local() => {
            return reply(200, Bytes::from_static(b"{\"status\":\"ok\"}"))
        }
        Ok(_) => {}
    }

    let creds = Creds::from_headers(
        &method,
        req.headers()
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_bytes())),
    );
    let user = {
        let service = Arc::clone(&service);
        let pathname = full_path.clone();
        tokio::task::spawn_blocking(move || {
            service
                .live()
                .ok_or(LoginRefusal::Unavailable)?
                .login
                .authenticate(&creds, &pathname, now_ms())
        })
        .await
        .unwrap_or(Err(LoginRefusal::Unavailable))
    };
    let user: AuthenticatedUser = match user {
        Ok(user) => user,
        Err(why) => {
            let (status, code) = match why {
                LoginRefusal::Unauthorized => (401, "unauthorized"),
                LoginRefusal::Csrf => (403, "invalid_csrf"),
                LoginRefusal::BrowserOnly => (403, "browser_session_required"),
                LoginRefusal::Unavailable => (503, "unavailable"),
            };
            eprintln!("hermes-gateway: refused {status} {code}");
            return error(status, code);
        }
    };

    let (parts, body) = req.into_parts();
    let headers: Vec<(String, String)> = parts
        .headers
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_string(),
                server_auth::request::latin1(v.as_bytes()),
            )
        })
        .collect();
    let body = match timeout(
        service.limits.body_read,
        Limited::new(body, MAX_BODY_BYTES).collect(),
    )
    .await
    {
        Ok(Ok(collected)) => collected.to_bytes(),
        Ok(Err(e)) if e.is::<http_body_util::LengthLimitError>() => {
            return error(413, "body_too_large")
        }
        Ok(Err(_)) => return error(400, "bad_body"),
        Err(_) => return error(408, "body_timeout"),
    };

    let prepared = live.gateway.prepare(
        InboundRequest {
            method: &method,
            path,
            query: parts.uri.query(),
            headers: &headers,
            body: &body,
        },
        Some(&user),
        AccountPolicy::default(),
        &live.ledger,
    );
    let upstream = match prepared {
        Ok(Prepared::Forward(upstream)) => upstream,
        Ok(Prepared::Local(_)) => return refusal(&Refusal::NotFound),
        Err(why) => {
            // {:?} escapes anything a client put into a header or field name; cut so that name
            // cannot flood the log.
            let shown: String = format!("{why:?}").chars().take(120).collect();
            eprintln!("hermes-gateway: refused {} {shown}", why.status());
            return refusal(&why);
        }
    };
    let Some(slot) = Slot::take(&service, &upstream.scope.profile) else {
        return error(429, "too_many_requests");
    };
    let label = upstream.route.label();
    let profile = upstream.scope.profile.clone();
    let res = match forward(&service, upstream, slot).await {
        Ok(res) => res,
        Err((status, code)) => error(status, code),
    };
    eprintln!(
        "hermes-gateway: {} {label} profile={} via={:?}",
        res.status().as_u16(),
        profile.as_str(),
        user.via
    );
    res
}

type Failure = (u16, &'static str);

const UNREACHABLE: Failure = (502, "upstream_unreachable");
const BAD_ANSWER: Failure = (502, "upstream_bad_response");
const NOT_SAVED: Failure = (503, "ownership_not_saved");

async fn forward(
    service: &Arc<Service>,
    upstream: UpstreamRequest,
    slot: Slot,
) -> Result<Response<Body>, Failure> {
    let live = service.live().ok_or(UNREACHABLE)?;
    let limits = service.limits;

    let socket = TcpSocket::new_v4().map_err(|_| UNREACHABLE)?;
    if let Some(source) = live.upstream_source {
        socket.bind((source, 0).into()).map_err(|_| UNREACHABLE)?;
    }
    let stream = timeout(limits.connect, socket.connect(upstream.target.into()))
        .await
        .map_err(|_| UNREACHABLE)?
        .map_err(|_| UNREACHABLE)?;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|_| UNREACHABLE)?;
    let connection = Connection(tokio::spawn(async move {
        let _ = conn.await;
    }));

    let uri = match &upstream.query {
        Some(query) => format!("{}?{query}", upstream.path),
        None => upstream.path.clone(),
    };
    let method = Method::from_bytes(upstream.method.as_bytes()).map_err(|_| UNREACHABLE)?;
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(HOST, upstream.target.to_string())
        .body(Full::new(Bytes::from(upstream.body.unwrap_or_default())))
        .map_err(|_| UNREACHABLE)?;
    for (name, value) in &upstream.headers {
        let mut value = HeaderValue::from_str(value).map_err(|_| (400, "refused_header"))?;
        value.set_sensitive(matches!(*name, "authorization" | "x-hermes-session-key"));
        request
            .headers_mut()
            .insert(HeaderName::from_static(name), value);
    }
    let response = timeout(limits.response_head, sender.send_request(request))
        .await
        .map_err(|_| (504, "upstream_timeout"))?
        .map_err(|_| UNREACHABLE)?;

    let (head, incoming) = response.into_parts();
    let status = head.status;
    // A 401 here means the instance's key does not match: that is ours to fix, not the user's
    // sign-in. Redirects are never followed or passed on.
    if status.is_informational() || status.is_redirection() || status == StatusCode::UNAUTHORIZED {
        return Err(BAD_ANSWER);
    }
    let media = head
        .headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .map(|v| v.trim().to_ascii_lowercase())
        .unwrap_or_default();
    // This answers on the web origin, so only data types pass (never HTML or script).
    if media != "application/json" && media != "text/event-stream" {
        return if status.is_success() {
            Err(BAD_ANSWER)
        } else {
            Ok(error(status.as_u16(), "upstream_error"))
        };
    }

    let received: Vec<(String, String)> = head
        .headers
        .iter()
        .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
        .collect();
    let mut passed = filter_response_headers(&received);
    passed.retain(|(n, v)| n != "x-hermes-session-id" || valid_session_id(v));

    let profile = upstream.scope.profile.clone();
    let route = upstream.route;
    if status.is_success() {
        let from_header: Vec<(Kind, String)> = passed
            .iter()
            .filter(|(n, _)| n == "x-hermes-session-id")
            .map(|(_, v)| (Kind::Session, v.clone()))
            .collect();
        live.ledger
            .record(&profile, &from_header)
            .map_err(|_| NOT_SAVED)?;
        match &route {
            Route::Session {
                id,
                op: SessionOp::Delete,
            } => live
                .ledger
                .forget(&profile, Kind::Session, id)
                .map_err(|_| NOT_SAVED)?,
            Route::DeleteResponse { id } => live
                .ledger
                .forget(&profile, Kind::Response, id)
                .map_err(|_| NOT_SAVED)?,
            _ => {}
        }
    }

    let streamed = media == "text/event-stream";
    let body = if !streamed && status.is_success() && body_names_ids(&route) {
        let collected = timeout(
            limits.total,
            Limited::new(incoming, MAX_BUFFERED_RESPONSE).collect(),
        )
        .await
        .map_err(|_| (504, "upstream_timeout"))?
        .map_err(|_| BAD_ANSWER)?
        .to_bytes();
        let document = serde_json::from_slice(&collected).map_err(|_| BAD_ANSWER)?;
        live.ledger
            .record(&profile, &from_json(&route, &document))
            .map_err(|_| NOT_SAVED)?;
        Body::Full(Some(collected))
    } else {
        let scanner = (streamed && status.is_success() && body_names_ids(&route))
            .then(|| SseScanner::new(route));
        let (tx, rx) = mpsc::channel(8);
        tokio::spawn(pump(Pump {
            incoming,
            tx,
            scanner,
            profile,
            slot,
            _connection: connection,
        }));
        Body::Stream(rx)
    };

    let mut res = Response::new(body);
    *res.status_mut() = status;
    for (name, value) in passed {
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(&value),
        ) {
            res.headers_mut().insert(name, value);
        }
    }
    secure(&mut res);
    if streamed {
        res.headers_mut().insert(
            HeaderName::from_static("x-accel-buffering"),
            HeaderValue::from_static("no"),
        );
    }
    Ok(res)
}

struct Pump {
    incoming: Incoming,
    tx: mpsc::Sender<Result<Bytes, io::Error>>,
    scanner: Option<SseScanner>,
    profile: ProfileName,
    slot: Slot,
    _connection: Connection,
}

/// Passes the answer on frame by frame. Ends when the instance ends, the client leaves, the response
/// goes quiet or runs too long, or an id cannot be saved. Leaving closes the upstream connection; it
/// does not stop a run (stop is an explicit request).
async fn pump(mut p: Pump) {
    let limits = p.slot.service.limits;
    let deadline = sleep(limits.total);
    tokio::pin!(deadline);
    let cut = |why: &'static str| Err(io::Error::other(why));
    loop {
        let next = tokio::select! {
            () = p.tx.closed() => return,
            () = &mut deadline => {
                let _ = p.tx.try_send(cut("response too long"));
                return;
            }
            next = timeout(limits.idle, p.incoming.frame()) => next,
        };
        let data = match next {
            Ok(None) => return,
            Ok(Some(Ok(frame))) => match frame.into_data() {
                Ok(data) => data,
                Err(_) => continue, // trailers are not passed on
            },
            Ok(Some(Err(_))) => {
                let _ = p.tx.send(cut("upstream failed")).await;
                return;
            }
            Err(_) => {
                let _ = p.tx.send(cut("upstream went quiet")).await;
                return;
            }
        };
        if let Some(scanner) = p.scanner.as_mut() {
            let ids = scanner.feed(&data);
            let saved = p
                .slot
                .service
                .live()
                .is_some_and(|live| live.ledger.record(&p.profile, &ids).is_ok());
            if !saved {
                let _ = p.tx.send(cut("ownership not saved")).await;
                return;
            }
        }
        // A client that stops reading does not hold the stream open for ever.
        if !matches!(timeout(limits.idle, p.tx.send(Ok(data))).await, Ok(Ok(()))) {
            return;
        }
    }
}

/// Accepts connections until the process ends.
pub async fn serve(listener: TcpListener, service: Arc<Service>) {
    let permits = Arc::new(Semaphore::new(service.limits.connections));
    loop {
        let Ok(permit) = Arc::clone(&permits).acquire_owned().await else {
            return;
        };
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) => {
                eprintln!("hermes-gateway: accept failed: {}", e.kind());
                sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let service = Arc::clone(&service);
        tokio::spawn(async move {
            let header_read = service.limits.header_read;
            let handler = service_fn(move |req| {
                let service = Arc::clone(&service);
                async move { Ok::<_, Infallible>(handle(service, req).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(header_read)
                .serve_connection(TokioIo::new(stream), handler)
                .await;
            drop(permit);
        });
    }
}
