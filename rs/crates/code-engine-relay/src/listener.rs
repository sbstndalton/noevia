//! `startEngineRelayFromEnv`'s server (#1876): HTTP/1.1 on one address, the relay's handler behind
//! it, and the limits that keep slow or token-less connections from pinning it: the request head
//! within `headers_timeout`, the whole request body within `request_timeout`, at most
//! `max_connections` open (a connection over the limit is closed at once), and a stalled response
//! reader detached after `client_send_timeout` so it cannot pin the relay slot, native machine
//! turn, or upstream engine. Every JSON answer carries `Content-Length` and
//! `Cache-Control: no-store`; a relayed answer streams with the machine's status and content type.
//! A [`Reply::Cut`] (the lease closed) drops the connection without an answer, and so does a cut
//! or slow-reader detach in the middle of a relayed answer.
use crate::bind::Limits;
use crate::{BodyFail, BodySource, Chunk, Machines, Relay, Relayed, Reply, Request};
use bytes::Bytes;
use http_body_util::{combinators::UnsyncBoxBody, BodyExt, Full};
use hyper::body::{Frame, Incoming};
use hyper::header::{HeaderValue, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Semaphore};
use tokio_util::sync::CancellationToken;

/// Frames buffered for a client that is still reading but temporarily slow (matches chat's
/// `chat_detach::CLIENT_FRAMES`).
pub const CLIENT_FRAMES: usize = 16;

type Error = Box<dyn std::error::Error + Send + Sync>;
type Body = UnsyncBoxBody<Bytes, Error>;
type FrameItem = Result<Frame<Bytes>, Error>;

/// The lease closed (or the client stalled) while the request was in flight: the connection goes,
/// with no answer or clean final chunk.
#[derive(Debug)]
struct Cut;

impl std::fmt::Display for Cut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the relay lease closed")
    }
}

impl std::error::Error for Cut {}

/// Shared monotonic write-progress clock for a single client connection: `TimedWriteStream`
/// advances it on every socket write returning `> 0` bytes so `pump` does not time out a healthy
/// reader that is actively draining a large buffered frame while `mpsc` remains full.
struct WriteProgress {
    origin: tokio::time::Instant,
    last_ns: AtomicU64,
}

impl WriteProgress {
    fn new() -> Self {
        Self {
            origin: tokio::time::Instant::now(),
            last_ns: AtomicU64::new(0),
        }
    }

    fn mark(&self) {
        let ns = u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.last_ns.fetch_max(ns, Ordering::Release);
    }

    fn last_at(&self) -> tokio::time::Instant {
        self.origin + Duration::from_nanos(self.last_ns.load(Ordering::Acquire))
    }
}

/// Wraps a client `TcpStream` with a per-write progress bound: if `poll_write` / `poll_write_vectored`
/// / `poll_flush` / `poll_shutdown` stays `Pending` without making forward progress for `timeout`,
/// it fails the socket with `TimedOut` so hyper tears down the wedged connection and releases its
/// response body and connection slot. Any write progress clears the timer and updates
/// [`WriteProgress`]; idle reads (including slow upstream generation) are untouched.
struct TimedWriteStream {
    inner: TcpStream,
    timeout: Duration,
    deadline: Option<Pin<Box<tokio::time::Sleep>>>,
    timed_out: Arc<AtomicBool>,
    progress: Arc<WriteProgress>,
}

impl TimedWriteStream {
    fn new(
        inner: TcpStream,
        timeout: Duration,
        timed_out: Arc<AtomicBool>,
        progress: Arc<WriteProgress>,
    ) -> Self {
        Self {
            inner,
            timeout,
            deadline: None,
            timed_out,
            progress,
        }
    }

    fn poll_bounded<T>(
        &mut self,
        cx: &mut Context<'_>,
        res: Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        match res {
            Poll::Ready(out) => {
                self.deadline = None;
                Poll::Ready(out)
            }
            Poll::Pending => {
                let deadline = self
                    .deadline
                    .get_or_insert_with(|| Box::pin(tokio::time::sleep(self.timeout)));
                if deadline.as_mut().poll(cx).is_ready() {
                    self.deadline = None;
                    self.timed_out.store(true, Ordering::Release);
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "stalled client write",
                    )));
                }
                Poll::Pending
            }
        }
    }
}

impl AsyncRead for TimedWriteStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for TimedWriteStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let res = Pin::new(&mut this.inner).poll_write(cx, buf);
        if matches!(res, Poll::Ready(Ok(n)) if n > 0) {
            this.progress.mark();
        }
        this.poll_bounded(cx, res)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let res = Pin::new(&mut this.inner).poll_write_vectored(cx, bufs);
        if matches!(res, Poll::Ready(Ok(n)) if n > 0) {
            this.progress.mark();
        }
        this.poll_bounded(cx, res)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let res = Pin::new(&mut this.inner).poll_flush(cx);
        this.poll_bounded(cx, res)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let res = Pin::new(&mut this.inner).poll_shutdown(cx);
        this.poll_bounded(cx, res)
    }
}

/// The client's side of a pumped relay stream: preserves exact FIFO chunk order and fails closed
/// without a clean EOF if the pump cuts the stream.
struct ClientBody {
    rx: mpsc::Receiver<FrameItem>,
    cut: CancellationToken,
}

impl hyper::body::Body for ClientBody {
    type Data = Bytes;
    type Error = Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<FrameItem>> {
        if self.cut.is_cancelled() {
            return Poll::Ready(Some(Err(Box::new(Cut) as Error)));
        }
        self.rx.poll_recv(cx)
    }
}

/// Pump chunks from `relayed` into the client's bounded `mpsc` queue in strict FIFO order.
/// Detaches a stalled reader once the buffer fills and neither a slot frees nor any socket bytes
/// are written for a full `send_timeout`, immediately dropping `relayed` (freeing the upstream
/// stream, concurrency slot, and machine turn) and cancelling `conn_cut` so hyper closes the
/// socket without a clean final chunk.
async fn pump<M: Machines>(
    mut relayed: Relayed<M::Upstream>,
    tx: mpsc::Sender<FrameItem>,
    send_timeout: Duration,
    conn_cut: CancellationToken,
    write_timed_out: Arc<AtomicBool>,
    write_progress: Arc<WriteProgress>,
) {
    let cancel = relayed.cancel_token();
    let deadline_at = relayed.deadline();
    let mut cut = false;
    loop {
        let chunk = tokio::select! {
            biased;
            () = tx.closed() => {
                if write_timed_out.load(Ordering::Acquire) {
                    relayed.note_failed("slowReader");
                }
                break;
            }
            chunk = relayed.next() => chunk,
        };
        match chunk {
            Chunk::Data(d) => {
                let frame = Ok(Frame::data(Bytes::from(d)));
                match tx.try_send(frame) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        if write_timed_out.load(Ordering::Acquire) {
                            relayed.note_failed("slowReader");
                        }
                        break;
                    }
                    Err(mpsc::error::TrySendError::Full(frame)) => {
                        let send = tx.send(frame);
                        tokio::pin!(send);
                        let wait_start = tokio::time::Instant::now();
                        let mut stall_at = write_progress.last_at().max(wait_start) + send_timeout;
                        let stall = tokio::time::sleep_until(stall_at);
                        tokio::pin!(stall);
                        let deadline = tokio::time::sleep_until(deadline_at);
                        tokio::pin!(deadline);
                        let mut stop = false;
                        loop {
                            tokio::select! {
                                biased;
                                () = cancel.cancelled() => {
                                    cut = true;
                                    stop = true;
                                    break;
                                }
                                sent = &mut send => {
                                    if sent.is_err() {
                                        if write_timed_out.load(Ordering::Acquire) {
                                            relayed.note_failed("slowReader");
                                        }
                                        stop = true;
                                    }
                                    break;
                                }
                                () = &mut stall => {
                                    let latest = write_progress.last_at().max(wait_start);
                                    let next_stall_at = latest + send_timeout;
                                    if next_stall_at > stall_at {
                                        stall_at = next_stall_at;
                                        stall.as_mut().reset(stall_at);
                                        continue;
                                    }
                                    relayed.note_failed("slowReader");
                                    cut = true;
                                    stop = true;
                                    break;
                                }
                                () = &mut deadline => {
                                    // Match `Relayed::next()` / Node parity: stop reading upstream,
                                    // release the turn/slot, and let buffered frames drain to a
                                    // clean EOF while `TimedWriteStream` still guards against stalls.
                                    relayed.note_failed("answerCut");
                                    stop = true;
                                    break;
                                }
                            }
                        }
                        if stop {
                            break;
                        }
                    }
                }
            }
            Chunk::End => break,
            Chunk::Cut => {
                cut = true;
                break;
            }
        }
    }
    drop(relayed);
    if cut {
        conn_cut.cancel();
    }
}

/// The request body as hyper gives it, read whole within the request's time.
struct ReqBody {
    body: Incoming,
    within: Duration,
}

impl BodySource for ReqBody {
    async fn read(self, cap: usize) -> Result<Vec<u8>, BodyFail> {
        let mut body = self.body;
        let reading = async {
            let mut out = Vec::new();
            while let Some(frame) = body.frame().await {
                let frame = frame.map_err(|_| BodyFail::Failed)?;
                if let Ok(data) = frame.into_data() {
                    if out.len() + data.len() > cap {
                        return Err(BodyFail::TooLarge);
                    }
                    out.extend_from_slice(&data);
                }
            }
            Ok(out)
        };
        tokio::time::timeout(self.within, reading)
            .await
            .unwrap_or(Err(BodyFail::TimedOut))
    }
}

fn text(v: Option<&HeaderValue>) -> Option<String> {
    // Node reads header values as Latin-1.
    v.map(|v| v.as_bytes().iter().map(|&b| char::from(b)).collect())
}

fn json(status: u16, body: String) -> Response<Body> {
    let n = body.len();
    let mut res = Response::new(
        Full::new(Bytes::from(body))
            .map_err(|never: std::convert::Infallible| -> Error { match never {} })
            .boxed_unsync(),
    );
    *res.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let h = res.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    h.insert(CONTENT_LENGTH, HeaderValue::from(n));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

async fn answer<M: Machines>(
    relay: &Relay<M>,
    req: hyper::Request<Incoming>,
    limits: Limits,
    conn_cut: CancellationToken,
    write_timed_out: Arc<AtomicBool>,
    write_progress: Arc<WriteProgress>,
) -> Result<Response<Body>, Cut> {
    let (parts, body) = req.into_parts();
    let request = Request {
        method: parts.method.as_str().to_string(),
        url: parts
            .uri
            .path_and_query()
            .map_or_else(|| "/".to_string(), |p| p.as_str().to_string()),
        authorization: text(parts.headers.get(hyper::header::AUTHORIZATION)),
        accept: text(parts.headers.get(hyper::header::ACCEPT)),
        body: ReqBody {
            body,
            within: limits.request_timeout,
        },
    };
    match relay.handle(request).await {
        Reply::Json { status, body } => Ok(json(status, body)),
        Reply::Cut => Err(Cut),
        Reply::Stream(relayed) => {
            let status = StatusCode::from_u16(relayed.status()).unwrap_or(StatusCode::BAD_GATEWAY);
            let ctype = HeaderValue::from_str(relayed.content_type())
                .unwrap_or_else(|_| HeaderValue::from_static("application/json"));
            let (tx, rx) = mpsc::channel(CLIENT_FRAMES);
            tokio::spawn(pump::<M>(
                relayed,
                tx,
                limits.client_send_timeout,
                conn_cut.clone(),
                write_timed_out,
                write_progress,
            ));
            let mut res = Response::new(BodyExt::boxed_unsync(ClientBody { rx, cut: conn_cut }));
            *res.status_mut() = status;
            res.headers_mut().insert(CONTENT_TYPE, ctype);
            res.headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            Ok(res)
        }
    }
}

/// Serve `relay` on `listener` until `stop` resolves (connections already open finish on their own).
pub async fn serve<M: Machines>(
    listener: TcpListener,
    relay: Arc<Relay<M>>,
    limits: Limits,
    stop: impl Future<Output = ()>,
) {
    let slots = Arc::new(Semaphore::new(limits.max_connections));
    tokio::pin!(stop);
    loop {
        let (stream, _) = tokio::select! {
            () = &mut stop => return,
            accepted = listener.accept() => match accepted {
                Ok(a) => a,
                // A failed accept (out of descriptors, a reset) is that connection's alone.
                Err(_) => continue,
            },
        };
        // `maxConnections`: one over the limit is closed at once.
        let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
            drop(stream);
            continue;
        };
        let relay = Arc::clone(&relay);
        tokio::spawn(async move {
            let _slot = slot;
            let conn_cut = CancellationToken::new();
            let write_timed_out = Arc::new(AtomicBool::new(false));
            let write_progress = Arc::new(WriteProgress::new());
            let service = service_fn({
                let conn_cut = conn_cut.clone();
                let write_timed_out = Arc::clone(&write_timed_out);
                let write_progress = Arc::clone(&write_progress);
                move |req| {
                    let relay = Arc::clone(&relay);
                    let conn_cut = conn_cut.clone();
                    let write_timed_out = Arc::clone(&write_timed_out);
                    let write_progress = Arc::clone(&write_progress);
                    async move {
                        answer(&relay, req, limits, conn_cut, write_timed_out, write_progress).await
                    }
                }
            });
            let io = TokioIo::new(TimedWriteStream::new(
                stream,
                limits.client_send_timeout,
                write_timed_out,
                write_progress,
            ));
            let conn = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(limits.headers_timeout)
                .keep_alive(true)
                .serve_connection(io, service);
            tokio::select! {
                biased;
                () = conn_cut.cancelled() => {}
                _ = conn => {}
            }
        });
    }
}
