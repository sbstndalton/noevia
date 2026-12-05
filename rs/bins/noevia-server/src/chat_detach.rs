//! noevia-rs#918: a native turn that outlives its client. Leaving a streaming reply (a reload, a closed tab, a
//! navigation the page does not survive) drops the client's connection, and the browser sends nothing else; before
//! this the front read that as Stop (#679) and kept the reply as interrupted. A client that asks for it with
//! [`HEADER`] (`x-noevia-detach: 1`) gets a turn that runs to its end whether or not it is still connected, and
//! only an explicit [`STOP_PATH`] (`POST /api/chat/stop {"chatId"}`) ends it early, as a client that left did before.
//!
//! The contract a client takes on with the header:
//! - The answer says whether the front keeps the turn: one stream event `{"type":"detach","kept":true|false}`
//!   ([`event`]) as soon as that is known, and, when it is already known as the headers go out, the response
//!   header [`KEPT_HEADER`] (`x-noevia-detached: 1`). Only `kept: true` hands the reply to the front: then
//!   chat_native.rs appends it after the turn's user message (`appendIfLast`) when the turn ends (the 4 s partial
//!   saver runs meanwhile), and the client does not save it itself. `kept: false`, or no detach event at all,
//!   is today's turn: the client saves the reply, and its leaving is Stop.
//! - Stop is a [`STOP_PATH`] request, not only an aborted fetch. A Stop after the turn's `done` went out comes too
//!   late and changes nothing.
//!
//! How: [`drain`] wraps the turn's whole answer (the event stream chat_wire.rs writes, under the gate's lease that
//! chat_admission.rs holds) and polls it from a task of its own, forwarding each frame while the client reads.
//! When the client of a kept turn goes, the task goes on reading and dropping frames, so the lease, the wire and the
//! native turn see nothing change and the turn ends as it would have; only a card the turn waits on is withdrawn
//! (nobody is left to answer it, and the turn must not hold the gate for the card's 5 minutes). A turn not yet
//! kept when its client goes (core still preparing), or one core keeps for itself ([`Detach::disown`]), ends with
//! its client, as before. Shutdown waits for running drains ([`idle`]).
//!
//! Follow-ups (not here): only the newest detached turn of a chat can be stopped; a reloaded page has no stream
//! to reattach to and reads the partial.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};
use std::task::{Context, Poll};

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Request, Response, StatusCode};
use bytes::Bytes;
use http_body::Frame;
use http_body_util::BodyExt;
use tokio::sync::{mpsc, watch, Notify};

use crate::{identity, reply, App};

/// The request header a client sends on `POST /api/chat` to have its turn outlive it.
pub const HEADER: &str = "x-noevia-detach";
/// The response header of a turn the front keeps (known as the headers go out).
pub const KEPT_HEADER: &str = "x-noevia-detached";
/// The explicit Stop for a detached turn.
pub const STOP_PATH: &str = "/api/chat/stop";
/// Frames held for a client that is still there but slow (the wire's own queue is behind this one).
const CLIENT_FRAMES: usize = 16;
/// A Stop request's body: `{"chatId": "..."}`.
const STOP_BODY_LIMIT: usize = 4096;

/// What a detached turn is, as far as its client leaving goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Core is still preparing: whose turn it is is not known yet.
    Pending,
    /// The front runs the turn and keeps its reply.
    Kept,
    /// Core runs the turn itself: its client leaving ends it, as before.
    Disowned,
    /// An explicit Stop.
    Stopped,
}

/// One detached turn: its chat (the request's `chatId`), its state, and what its drain saw.
pub struct Detach {
    key: (String, String),
    turn: u64,
    state: watch::Sender<State>,
    /// The client has gone (its side of the drain closed).
    gone: watch::Sender<bool>,
    /// chat_wire.rs `completed`: the turn's `done` (or failure) has gone out.
    completed: OnceLock<Arc<AtomicBool>>,
}

/// The newest detached turn per (user, chat), while it lives (the turn and its drain hold it).
type Turns = HashMap<(String, String), (u64, Weak<Detach>)>;
static TURNS: LazyLock<Mutex<Turns>> = LazyLock::new(Mutex::default);
static NEXT_TURN: AtomicU64 = AtomicU64::new(1);

/// Drains running, for the shutdown ([`idle`]).
static DRAINS: AtomicUsize = AtomicUsize::new(0);
static DRAINED: Notify = Notify::const_new();

/// Whether the client asked for a detached turn (exactly `1`).
pub fn asked(headers: &HeaderMap) -> bool {
    headers.get(HEADER).is_some_and(|v| v.as_bytes() == b"1")
}

/// The stream line that tells the client whether the front keeps the turn (NDJSON, as core and the native turn
/// write their events; chat_wire.rs frames it).
pub fn event(kept: bool) -> Bytes {
    Bytes::from(format!("{{\"type\":\"detach\",\"kept\":{kept}}}\n"))
}

/// The request's `chatId` when it is a non-empty string.
fn chat_of(body: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    v.get("chatId")?
        .as_str()
        .filter(|c| !c.is_empty())
        .map(str::to_string)
}

impl Detach {
    /// The turn `body` asks for, registered as its chat's newest detached turn; `None` without a `chatId`
    /// (nothing to stop it by, so the turn is not detached).
    pub fn start(user: &str, body: &[u8]) -> Option<Arc<Self>> {
        let chat = chat_of(body)?;
        let key = (user.to_string(), chat);
        let turn = NEXT_TURN.fetch_add(1, Ordering::Relaxed);
        let d = Arc::new(Self {
            key: key.clone(),
            turn,
            state: watch::Sender::new(State::Pending),
            gone: watch::Sender::new(false),
            completed: OnceLock::new(),
        });
        if let Ok(mut turns) = TURNS.lock() {
            turns.insert(key, (turn, Arc::downgrade(&d)));
        }
        Some(d)
    }

    /// The front runs the turn and keeps its reply: true when this settled it (the client is told once).
    pub fn keep(&self) -> bool {
        self.settle(State::Kept)
    }

    /// Core keeps the turn: its client leaving ends it. True when this settled it.
    pub fn disown(&self) -> bool {
        self.settle(State::Disowned)
    }

    fn settle(&self, to: State) -> bool {
        self.state.send_if_modified(|s| {
            let pending = *s == State::Pending;
            if pending {
                *s = to;
            }
            pending
        })
    }

    /// Whether the front keeps the turn.
    pub fn kept(&self) -> bool {
        *self.state.borrow() == State::Kept
    }

    /// Whether the turn was ended by an explicit Stop ([`STOP_PATH`]): its reply is kept as stopped, not interrupted
    /// (noevia-rs#974).
    pub fn stopped(&self) -> bool {
        *self.state.borrow() == State::Stopped
    }

    /// Resolves once the client of this turn has gone (at once when it already has).
    pub async fn client_gone(&self) {
        let mut gone = self.gone.subscribe();
        let _ = gone.wait_for(|g| *g).await;
    }

    fn done(&self) -> bool {
        self.completed
            .get()
            .is_some_and(|c| c.load(Ordering::SeqCst))
    }

    /// An explicit Stop: false when it comes too late (the turn's `done` went out) or the turn was stopped already.
    fn stop(&self) -> bool {
        if self.done() {
            return false;
        }
        self.state.send_if_modified(|s| {
            let changed = *s != State::Stopped;
            *s = State::Stopped;
            changed
        })
    }
}

impl Drop for Detach {
    fn drop(&mut self) {
        if let Ok(mut turns) = TURNS.lock() {
            if turns.get(&self.key).is_some_and(|(t, _)| *t == self.turn) {
                turns.remove(&self.key);
            }
        }
    }
}

/// Stops the newest detached turn of `user`'s `chat`: whether that stopped a running turn.
fn stop(user: &str, chat: &str) -> bool {
    let found = TURNS
        .lock()
        .ok()
        .and_then(|turns| turns.get(&(user.to_string(), chat.to_string())).cloned())
        .and_then(|(_, d)| d.upgrade());
    found.is_some_and(|d| d.stop())
}

type Item = Result<Frame<Bytes>, axum::Error>;

/// The client's side of a drained answer.
struct Client(mpsc::Receiver<Item>);

impl http_body::Body for Client {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Item>> {
        self.0.poll_recv(cx)
    }
}

/// `res` read to its end by a task of its own, whatever the client does (see the module docs). `completed` is
/// chat_wire.rs's: set once the turn's `done` went out. A turn already kept carries [`KEPT_HEADER`].
pub fn drain(res: Response<Body>, d: Arc<Detach>, completed: Arc<AtomicBool>) -> Response<Body> {
    let _ = d.completed.set(completed);
    let (mut parts, body) = res.into_parts();
    if d.kept() {
        parts
            .headers
            .insert(KEPT_HEADER, HeaderValue::from_static("1"));
    }
    let (tx, rx) = mpsc::channel(CLIENT_FRAMES);
    DRAINS.fetch_add(1, Ordering::SeqCst);
    tokio::spawn(run(body, tx, d));
    Response::from_parts(parts, Body::new(Client(rx)))
}

/// Ends a drain's count, however its task ends.
struct Counted;

impl Drop for Counted {
    fn drop(&mut self) {
        if DRAINS.fetch_sub(1, Ordering::SeqCst) == 1 {
            DRAINED.notify_waiters();
        }
    }
}

/// Resolves once no drain runs (the shutdown waits for detached turns to end and save, main.rs).
pub async fn idle() {
    loop {
        let drained = DRAINED.notified();
        if DRAINS.load(Ordering::SeqCst) == 0 {
            return;
        }
        drained.await;
    }
}

async fn run(mut body: Body, tx: mpsc::Sender<Item>, d: Arc<Detach>) {
    let _counted = Counted;
    let mut state = d.state.subscribe();
    let mut client = Some(tx);
    loop {
        let now = *state.borrow_and_update();
        // A Stop after the turn's `done` went out comes too late (the reply is whole).
        if now == State::Stopped && !d.done() {
            break;
        }
        // Not (or not yet) the front's turn: its client leaving ends it, as before.
        if client.is_none() && matches!(now, State::Pending | State::Disowned) {
            break;
        }
        let frame = tokio::select! {
            f = body.frame() => f,
            _ = state.changed() => continue,
            () = gone(client.as_ref()) => {
                client = None;
                d.gone.send_replace(true);
                continue;
            }
        };
        let Some(frame) = frame else { break };
        let mut lost = false;
        if let Some(c) = &client {
            // The frame is sent whole whatever else changes (the turn kept or disowned meanwhile); only a Stop while
            // the client is slow lets it go with the answer.
            let send = c.send(frame);
            tokio::pin!(send);
            loop {
                tokio::select! {
                    sent = &mut send => {
                        lost = sent.is_err();
                        break;
                    }
                    _ = state.changed() => {
                        if *state.borrow_and_update() == State::Stopped && !d.done() {
                            break;
                        }
                    }
                }
            }
        }
        if lost {
            client = None;
            d.gone.send_replace(true);
        }
    }
    // Dropping the answer ends the turn as a client leaving did (chat_native.rs), and gives the lease back.
    drop(body);
}

/// Resolves once the client has gone (never while there is none to watch: the loop has already seen it go).
async fn gone(client: Option<&mpsc::Sender<Item>>) {
    match client {
        Some(c) => c.closed().await,
        None => std::future::pending().await,
    }
}

/// An NDJSON answer with `first` as its first line.
struct Prefixed {
    first: Option<Bytes>,
    inner: Body,
}

impl http_body::Body for Prefixed {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Item>> {
        if let Some(first) = self.first.take() {
            return Poll::Ready(Some(Ok(Frame::data(first))));
        }
        Pin::new(&mut self.inner).poll_frame(cx)
    }
}

/// A turn that asked to be detached and is not (no `chatId`, or an account the native executor does not run): its
/// NDJSON answer (before chat_wire.rs frames it) says so first, `{"type":"detach","kept":false}`.
pub fn not_kept(res: Response<Body>) -> Response<Body> {
    let (parts, inner) = res.into_parts();
    let body = Prefixed {
        first: Some(event(false)),
        inner,
    };
    Response::from_parts(parts, Body::new(body))
}

/// `POST /api/chat/stop` (lib.rs routes only POST here): the request gate (as for the turn: signed in, CSRF), then
/// `{"chatId"}`; answers `{"stopped": true}` when that stopped a detached turn of the person's in that chat.
pub async fn serve(app: &Arc<App>, req: Request<Body>) -> Response<Body> {
    let (parts, body) = req.into_parts();
    let creds = identity::creds_of(&parts);
    let layer = Arc::clone(&app.identity);
    let now = identity::now_ms();
    let gated =
        tokio::task::spawn_blocking(move || layer.gate_blocking(&creds, STOP_PATH, now)).await;
    let authn = match gated {
        Ok(Ok(id)) => id,
        Ok(Err(rejection)) => return axum::response::IntoResponse::into_response(rejection),
        Err(_) => {
            return axum::response::IntoResponse::into_response(identity::Rejection::Unavailable)
        }
    };
    let chat = match crate::account_routes::read_body(body, STOP_BODY_LIMIT).await {
        Ok(b) if !b.over => chat_of(&b.bytes),
        _ => None,
    };
    let Some(chat) = chat else {
        return reply::error(StatusCode::BAD_REQUEST, "chatId is required", true);
    };
    let stopped = stop(&authn.user.id, &chat);
    reply::json(
        StatusCode::OK,
        &serde_json::json!({ "stopped": stopped }),
        true,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_exactly_one_asks() {
        for (v, want) in [("1", true), ("0", false), ("true", false), ("", false)] {
            let mut h = HeaderMap::new();
            h.insert(HEADER, v.parse().unwrap());
            assert_eq!(asked(&h), want, "{v:?}");
        }
        assert!(!asked(&HeaderMap::new()));
    }

    #[test]
    fn the_event_is_one_ndjson_line() {
        assert_eq!(
            event(true),
            Bytes::from_static(b"{\"type\":\"detach\",\"kept\":true}\n")
        );
        assert_eq!(
            event(false),
            Bytes::from_static(b"{\"type\":\"detach\",\"kept\":false}\n")
        );
    }

    #[test]
    fn a_turn_without_a_chat_is_not_detached() {
        assert!(Detach::start("qa-user", br#"{"message":"QA"}"#).is_none());
        assert!(Detach::start("qa-user", br#"{"chatId":""}"#).is_none());
        assert!(Detach::start("qa-user", b"not json").is_none());
    }

    #[test]
    fn stop_reaches_only_the_newest_turn_of_that_persons_chat() {
        let old = Detach::start("qa-user-stop", br#"{"chatId":"qa-chat-stop"}"#).unwrap();
        let new = Detach::start("qa-user-stop", br#"{"chatId":"qa-chat-stop"}"#).unwrap();
        assert!(!stop("qa-other-user", "qa-chat-stop"));
        assert!(stop("qa-user-stop", "qa-chat-stop"));
        assert_eq!(*new.state.borrow(), State::Stopped);
        assert_eq!(*old.state.borrow(), State::Pending);
        // Stopped already: nothing more is stopped.
        assert!(!stop("qa-user-stop", "qa-chat-stop"));
        drop(old);
        assert_eq!(*new.state.borrow(), State::Stopped);
        drop(new);
        assert!(!stop("qa-user-stop", "qa-chat-stop"));
    }

    #[test]
    fn keep_and_disown_settle_a_pending_turn_once() {
        let d = Detach::start("qa-user-keep", br#"{"chatId":"qa-chat-keep"}"#).unwrap();
        assert!(d.keep());
        assert!(!d.keep());
        assert!(!d.disown());
        assert!(d.kept());
        assert!(d.stop());
        assert!(!d.keep());
        assert_eq!(*d.state.borrow(), State::Stopped);
    }

    /// A body that yields `frames` one by one, then stays open until told to end, and says when it is dropped.
    struct Script {
        frames: mpsc::UnboundedReceiver<Bytes>,
        dropped: Arc<AtomicBool>,
    }

    impl http_body::Body for Script {
        type Data = Bytes;
        type Error = axum::Error;

        fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Item>> {
            self.frames
                .poll_recv(cx)
                .map(|b| b.map(|b| Ok(Frame::data(b))))
        }
    }

    impl Drop for Script {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    fn scripted() -> (
        Response<Body>,
        mpsc::UnboundedSender<Bytes>,
        Arc<AtomicBool>,
    ) {
        let (tx, frames) = mpsc::unbounded_channel();
        let dropped = Arc::new(AtomicBool::new(false));
        let body = Script {
            frames,
            dropped: Arc::clone(&dropped),
        };
        (Response::new(Body::new(body)), tx, dropped)
    }

    async fn settle() {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    fn not_done() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    #[tokio::test]
    async fn a_kept_turn_is_read_to_its_end_after_its_client_left() {
        let d = Detach::start("qa-user-a", br#"{"chatId":"qa-chat-a"}"#).unwrap();
        d.keep();
        let (res, feed, dropped) = scripted();
        let res = drain(res, Arc::clone(&d), not_done());
        assert_eq!(res.headers().get(KEPT_HEADER).unwrap(), "1");
        let mut client = res.into_body();
        feed.send(Bytes::from_static(b"first")).unwrap();
        let first = client.frame().await.unwrap().unwrap().into_data().unwrap();
        assert_eq!(first, Bytes::from_static(b"first"));
        drop(client);
        // The turn learns that its client has gone (its open card is withdrawn, chat_native.rs).
        tokio::time::timeout(std::time::Duration::from_secs(5), d.client_gone())
            .await
            .unwrap();
        // The client is gone; the turn's answer is still read.
        assert!(feed.send(Bytes::from_static(b"rest")).is_ok());
        settle().await;
        assert!(
            !dropped.load(Ordering::SeqCst),
            "the answer was dropped with its client"
        );
        drop(feed);
        settle().await;
        assert!(dropped.load(Ordering::SeqCst));
        drop(d);
        assert!(
            !stop("qa-user-a", "qa-chat-a"),
            "an ended turn stays registered"
        );
    }

    /// A frame waiting for a slow client is not lost when the turn is kept meanwhile (the detach event is sent
    /// right then).
    #[tokio::test]
    async fn a_frame_in_flight_survives_the_turn_being_kept() {
        let d = Detach::start("qa-user-flight", br#"{"chatId":"qa-chat-flight"}"#).unwrap();
        let (res, feed, _dropped) = scripted();
        let res = drain(res, Arc::clone(&d), not_done());
        // More frames than the client channel holds, none read yet: the drain waits to send one.
        for i in 0..(CLIENT_FRAMES + 4) {
            feed.send(Bytes::from(format!("{i}\n"))).unwrap();
        }
        settle().await;
        d.keep();
        settle().await;
        drop(feed);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let want: String = (0..(CLIENT_FRAMES + 4)).map(|i| format!("{i}\n")).collect();
        assert_eq!(body, Bytes::from(want));
    }

    #[tokio::test]
    async fn a_stop_drops_the_answer() {
        let d = Detach::start("qa-user-b", br#"{"chatId":"qa-chat-b"}"#).unwrap();
        d.keep();
        let (res, _feed, dropped) = scripted();
        let res = drain(res, Arc::clone(&d), not_done());
        drop(res);
        settle().await;
        assert!(!dropped.load(Ordering::SeqCst));
        assert!(stop("qa-user-b", "qa-chat-b"));
        settle().await;
        assert!(dropped.load(Ordering::SeqCst));
    }

    /// Review m3: a Stop once the turn's `done` went out comes too late: the answer is read to its end.
    #[tokio::test]
    async fn a_stop_after_done_changes_nothing() {
        let d = Detach::start("qa-user-done", br#"{"chatId":"qa-chat-done"}"#).unwrap();
        d.keep();
        let completed = not_done();
        let (res, feed, dropped) = scripted();
        let res = drain(res, Arc::clone(&d), Arc::clone(&completed));
        completed.store(true, Ordering::SeqCst);
        assert!(!stop("qa-user-done", "qa-chat-done"));
        settle().await;
        assert!(!dropped.load(Ordering::SeqCst));
        drop(res);
        drop(feed);
        settle().await;
        assert!(dropped.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_turn_not_kept_ends_when_its_client_leaves() {
        // Left while core still prepares: the answer goes, as before (core then keeps an interrupted reply).
        let d = Detach::start("qa-user-c", br#"{"chatId":"qa-chat-c"}"#).unwrap();
        let (res, _feed, dropped) = scripted();
        let res = drain(res, Arc::clone(&d), not_done());
        assert!(res.headers().get(KEPT_HEADER).is_none());
        drop(res);
        settle().await;
        assert!(dropped.load(Ordering::SeqCst));
        // Disowned: the same.
        let d = Detach::start("qa-user-c2", br#"{"chatId":"qa-chat-c2"}"#).unwrap();
        let (res, _feed, dropped) = scripted();
        let res = drain(res, Arc::clone(&d), not_done());
        d.disown();
        settle().await;
        assert!(!dropped.load(Ordering::SeqCst));
        drop(res);
        settle().await;
        assert!(dropped.load(Ordering::SeqCst));
    }

    /// Review m2: the shutdown waits for a running drain (a kept turn whose client left) to end.
    #[tokio::test]
    async fn shutdown_waits_for_a_running_drain() {
        let d = Detach::start("qa-user-idle", br#"{"chatId":"qa-chat-idle"}"#).unwrap();
        d.keep();
        let (res, feed, _dropped) = scripted();
        let res = drain(res, Arc::clone(&d), not_done());
        drop(res);
        settle().await;
        assert!(DRAINS.load(Ordering::SeqCst) >= 1);
        let waiting = tokio::time::timeout(std::time::Duration::from_millis(200), idle()).await;
        assert!(waiting.is_err(), "idle while a detached turn still runs");
        drop(feed);
        tokio::time::timeout(std::time::Duration::from_secs(10), idle())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_turn_not_kept_says_so_first() {
        let (res, feed, _dropped) = scripted();
        let res = not_kept(res);
        feed.send(Bytes::from_static(b"{\"type\":\"meta\"}\n"))
            .unwrap();
        drop(feed);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            body,
            Bytes::from_static(b"{\"type\":\"detach\",\"kept\":false}\n{\"type\":\"meta\"}\n")
        );
    }
}
