//! In-memory run registry and live AG-UI SSE streaming for specialist runs (PR A).
//!
//! Single owner behind `App::specialist_runs`:
//! - Enforces at most 1 active run per `(user_id, specialist_id)` and unique `runId`.
//! - Buffers up to [`MAX_BUFFERED_EVENTS`] AG-UI events per run with monotonic `<runId>:<seq>`
//!   ids and keeps finished runs for [`FINISHED_RUN_TTL`] (10 min).
//! - Streams live events from `chat_prepare_native` / `chat_native` through
//!   [`server_specialists::events::LiveTranslator`] without gaps or duplicates.
//! - Never writes conversation history (`history-<chat>.json` stays owned by the existing chat
//!   path).

use crate::identity::now_ms;
use axum::body::Body;
use bytes::Bytes;
use futures_util::Stream;
use http_body_util::BodyExt;
use js_json::wtf16;
use serde::Serialize;
use serde_json::Value;
use server_specialists::events::{frame_with_id, Event, LiveTranslator};
use std::collections::{HashMap, VecDeque};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::sync::{oneshot, watch};

pub const MAX_BUFFERED_EVENTS: usize = 2000;
pub const FINISHED_RUN_TTL: Duration = Duration::from_secs(600);
pub const LIST_RUNS_LIMIT: usize = 20;
pub const PING_INTERVAL: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    Running,
    Finished,
    Error,
    Cancelled,
}

impl RunStatus {
    pub fn is_terminal(self) -> bool {
        !matches!(self, RunStatus::Running)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    pub run_id: String,
    pub specialist_id: String,
    pub chat_id: String,
    pub status: RunStatus,
    pub created_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
}

#[derive(Debug, Clone)]
struct BufferedEvent {
    seq: u64,
    frame: String,
}

struct RunInner {
    summary: RunSummary,
    translator: LiveTranslator,
    events: VecDeque<BufferedEvent>,
    first_seq: u64,
    next_seq: u64,
    finished_instant: Option<Instant>,
    cancel_tx: Option<oneshot::Sender<()>>,
}

impl RunInner {
    fn push_event(&mut self, event: &Event) {
        let seq = self.next_seq;
        let id = format!("{}:{seq}", self.summary.run_id);
        let Some(frame) = frame_with_id(&id, event) else {
            return;
        };
        self.next_seq += 1;
        if self.events.len() >= MAX_BUFFERED_EVENTS {
            self.events.pop_front();
            self.first_seq += 1;
        }
        self.events.push_back(BufferedEvent { seq, frame });
    }

    fn push_events(&mut self, events: Vec<Event>) {
        for ev in &events {
            self.push_event(ev);
            match ev {
                Event::RunFinished(fin) => {
                    self.summary.status = RunStatus::Finished;
                    self.summary.finished_at = Some(now_ms());
                    self.summary.result = fin.result.clone();
                    self.finished_instant = Some(Instant::now());
                    self.cancel_tx = None;
                }
                Event::RunError(err) => {
                    if self.summary.status != RunStatus::Cancelled {
                        self.summary.status = if err.code.as_deref() == Some("cancelled") {
                            RunStatus::Cancelled
                        } else {
                            RunStatus::Error
                        };
                        self.summary.error = Some(err.message.clone());
                        self.summary.finished_at = Some(now_ms());
                        self.finished_instant = Some(Instant::now());
                    }
                    self.cancel_tx = None;
                }
                _ => {}
            }
        }
    }
}

pub struct RunHandle {
    inner: Mutex<RunInner>,
    seq_watch: watch::Sender<u64>,
}

impl RunHandle {
    fn push_ndjson(&self, ev: &js_json::JValue) -> bool {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner.summary.status.is_terminal() {
            return true;
        }
        let translated = inner.translator.push(ev);
        if !translated.is_empty() {
            inner.push_events(translated);
            let _ = self.seq_watch.send_replace(inner.next_seq);
        }
        inner.summary.status.is_terminal()
    }

    fn finish_eof(&self) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner.summary.status.is_terminal() {
            return;
        }
        let events = inner.translator.finish_eof();
        if !events.is_empty() {
            inner.push_events(events);
            let _ = self.seq_watch.send_replace(inner.next_seq);
        }
    }

    fn summary(&self) -> RunSummary {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .summary
            .clone()
    }

    fn is_expired(&self, now: Instant) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .finished_instant
            .is_some_and(|t| now.duration_since(t) >= FINISHED_RUN_TTL)
    }
}

#[derive(Default)]
struct SpecialistBucket {
    /// Ordered oldest-to-newest.
    order: Vec<String>,
    runs: HashMap<String, Arc<RunHandle>>,
}

impl SpecialistBucket {
    fn prune(&mut self, now: Instant) {
        let expired: Vec<String> = self
            .runs
            .iter()
            .filter(|(_, h)| h.is_expired(now))
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            self.runs.remove(&id);
            self.order.retain(|x| x != &id);
        }
    }

    fn active_run_id(&self) -> Option<String> {
        self.order.iter().rev().find_map(|id| {
            let h = self.runs.get(id)?;
            (!h.summary().status.is_terminal()).then(|| id.clone())
        })
    }
}

#[derive(Default)]
pub struct RunRegistry {
    buckets: Mutex<HashMap<(String, String), SpecialistBucket>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictKind {
    ActiveRunExists,
    DuplicateRunId,
}

pub struct RunReservation<'a> {
    registry: &'a RunRegistry,
    key: (String, String),
    run_id: String,
    handle: Arc<RunHandle>,
    committed: bool,
}

impl<'a> RunReservation<'a> {
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn commit(mut self, cancel_tx: oneshot::Sender<()>) -> (Arc<RunHandle>, RunSummary) {
        self.committed = true;
        let summary = {
            let mut inner = self
                .handle
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            inner.cancel_tx = Some(cancel_tx);
            let start = inner.translator.start_event();
            inner.push_event(&start);
            let _ = self.handle.seq_watch.send_replace(inner.next_seq);
            inner.summary.clone()
        };
        (Arc::clone(&self.handle), summary)
    }
}

impl Drop for RunReservation<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let mut buckets = self
                .registry
                .buckets
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(bucket) = buckets.get_mut(&self.key) {
                bucket.runs.remove(&self.run_id);
                bucket.order.retain(|x| x != &self.run_id);
            }
        }
    }
}

pub enum SubscribeOutcome {
    NotFound,
    InvalidAfter,
    Stream(Pin<Box<dyn Stream<Item = Result<Bytes, std::io::Error>> + Send>>),
}

pub enum CancelOutcome {
    NotFound,
    AlreadyTerminal,
    Cancelled,
}

impl RunRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reserve(
        &self,
        user_id: &str,
        specialist_id: &str,
        run_id: String,
        chat_id: String,
    ) -> Result<RunReservation<'_>, ConflictKind> {
        let key = (user_id.to_owned(), specialist_id.to_owned());
        let mut buckets = self
            .buckets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let bucket = buckets.entry(key.clone()).or_default();
        bucket.prune(Instant::now());
        if bucket.runs.contains_key(&run_id) {
            return Err(ConflictKind::DuplicateRunId);
        }
        if bucket.active_run_id().is_some() {
            return Err(ConflictKind::ActiveRunExists);
        }
        let translator = LiveTranslator::new(specialist_id, &run_id);
        let summary = RunSummary {
            run_id: run_id.clone(),
            specialist_id: specialist_id.to_owned(),
            chat_id,
            status: RunStatus::Running,
            created_at: now_ms(),
            finished_at: None,
            error: None,
            result: None,
        };
        let (seq_watch, _) = watch::channel(0u64);
        let handle = Arc::new(RunHandle {
            inner: Mutex::new(RunInner {
                summary,
                translator,
                events: VecDeque::new(),
                first_seq: 0,
                next_seq: 0,
                finished_instant: None,
                cancel_tx: None,
            }),
            seq_watch,
        });
        bucket.order.push(run_id.clone());
        bucket.runs.insert(run_id.clone(), Arc::clone(&handle));
        Ok(RunReservation {
            registry: self,
            key,
            run_id,
            handle,
            committed: false,
        })
    }

    pub fn list(&self, user_id: &str, specialist_id: &str) -> (Vec<RunSummary>, Option<String>) {
        let key = (user_id.to_owned(), specialist_id.to_owned());
        let mut buckets = self
            .buckets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(bucket) = buckets.get_mut(&key) else {
            return (Vec::new(), None);
        };
        bucket.prune(Instant::now());
        let active = bucket.active_run_id();
        let runs = bucket
            .order
            .iter()
            .rev()
            .take(LIST_RUNS_LIMIT)
            .filter_map(|id| bucket.runs.get(id).map(|h| h.summary()))
            .collect();
        (runs, active)
    }

    pub fn get(&self, user_id: &str, specialist_id: &str, run_id: &str) -> Option<RunSummary> {
        let key = (user_id.to_owned(), specialist_id.to_owned());
        let mut buckets = self
            .buckets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let bucket = buckets.get_mut(&key)?;
        bucket.prune(Instant::now());
        bucket.runs.get(run_id).map(|h| h.summary())
    }

    fn handle(&self, user_id: &str, specialist_id: &str, run_id: &str) -> Option<Arc<RunHandle>> {
        let key = (user_id.to_owned(), specialist_id.to_owned());
        let mut buckets = self
            .buckets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let bucket = buckets.get_mut(&key)?;
        bucket.prune(Instant::now());
        bucket.runs.get(run_id).cloned()
    }

    pub fn cancel(&self, user_id: &str, specialist_id: &str, run_id: &str) -> CancelOutcome {
        let Some(handle) = self.handle(user_id, specialist_id, run_id) else {
            return CancelOutcome::NotFound;
        };
        let cancel_tx = {
            let mut inner = handle
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if inner.summary.status.is_terminal() {
                return CancelOutcome::AlreadyTerminal;
            }
            inner.summary.status = RunStatus::Cancelled;
            inner.summary.finished_at = Some(now_ms());
            inner.summary.error = Some("Run cancelled".to_owned());
            inner.finished_instant = Some(Instant::now());
            let cancel_tx = inner.cancel_tx.take();
            let events = inner.translator.cancel();
            inner.push_events(events);
            let _ = handle.seq_watch.send_replace(inner.next_seq);
            cancel_tx
        };
        if let Some(tx) = cancel_tx {
            let _ = tx.send(());
        }
        CancelOutcome::Cancelled
    }

    pub fn subscribe(
        &self,
        user_id: &str,
        specialist_id: &str,
        run_id: &str,
        after: Option<&str>,
    ) -> SubscribeOutcome {
        let Some(handle) = self.handle(user_id, specialist_id, run_id) else {
            return SubscribeOutcome::NotFound;
        };
        let (cursor, watch_rx) = {
            let inner = handle
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let cursor = match after {
                None => inner.first_seq,
                Some(cursor_str) => {
                    let Some(seq) = parse_after(run_id, cursor_str) else {
                        return SubscribeOutcome::InvalidAfter;
                    };
                    if inner.events.is_empty() || seq < inner.first_seq || seq >= inner.next_seq {
                        return SubscribeOutcome::InvalidAfter;
                    }
                    seq + 1
                }
            };
            (cursor, handle.seq_watch.subscribe())
        };

        let stream = async_stream_sse(handle, cursor, watch_rx);
        SubscribeOutcome::Stream(Box::pin(stream))
    }
}

fn parse_after(run_id: &str, s: &str) -> Option<u64> {
    let rest = s.strip_prefix(run_id)?.strip_prefix(':')?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse::<u64>().ok()
}

fn async_stream_sse(
    handle: Arc<RunHandle>,
    cursor: u64,
    watch_rx: watch::Receiver<u64>,
) -> impl Stream<Item = Result<Bytes, std::io::Error>> + Send {
    let pending: VecDeque<Bytes> = VecDeque::new();
    let done = false;
    let next_ping = tokio::time::Instant::now() + PING_INTERVAL;

    struct SseStream {
        handle: Arc<RunHandle>,
        cursor: u64,
        watch_rx: watch::Receiver<u64>,
        pending: VecDeque<Bytes>,
        done: bool,
        next_ping: tokio::time::Instant,
        waiting: Option<Pin<Box<dyn std::future::Future<Output = WaitWake> + Send>>>,
    }

    enum WaitWake {
        Changed(watch::Receiver<u64>, bool),
        Ping(watch::Receiver<u64>),
    }

    impl Stream for SseStream {
        type Item = Result<Bytes, std::io::Error>;

        fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            loop {
                if let Some(chunk) = self.pending.pop_front() {
                    return Poll::Ready(Some(Ok(chunk)));
                }
                if self.done {
                    return Poll::Ready(None);
                }
                // Mark the current watch value as seen before inspecting `events` so any
                // `send_replace` arriving during or after the lock is guaranteed to wake `changed()`.
                let _ = self.watch_rx.borrow_and_update();
                let mut next_cursor = self.cursor;
                let (drained, is_done) = {
                    let inner = self
                        .handle
                        .inner
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let mut out = VecDeque::new();
                    for ev in &inner.events {
                        if ev.seq >= next_cursor {
                            out.push_back(Bytes::from(ev.frame.clone()));
                            next_cursor = ev.seq + 1;
                        }
                    }
                    let is_done =
                        inner.summary.status.is_terminal() && next_cursor >= inner.next_seq;
                    (out, is_done)
                };
                self.cursor = next_cursor;
                if !drained.is_empty() {
                    self.pending = drained;
                    self.done = is_done;
                    continue;
                }
                if is_done {
                    self.done = true;
                    return Poll::Ready(None);
                }
                if self.waiting.is_none() {
                    let mut rx = self.watch_rx.clone();
                    let ping_at = self.next_ping;
                    self.waiting = Some(Box::pin(async move {
                        tokio::select! {
                            res = rx.changed() => WaitWake::Changed(rx, res.is_ok()),
                            () = tokio::time::sleep_until(ping_at) => WaitWake::Ping(rx),
                        }
                    }));
                }
                if let Some(fut) = self.waiting.as_mut() {
                    match fut.as_mut().poll(cx) {
                        Poll::Pending => return Poll::Pending,
                        Poll::Ready(WaitWake::Changed(rx, ok)) => {
                            self.waiting = None;
                            self.watch_rx = rx;
                            if !ok {
                                self.done = true;
                            }
                        }
                        Poll::Ready(WaitWake::Ping(rx)) => {
                            self.waiting = None;
                            self.watch_rx = rx;
                            self.next_ping = tokio::time::Instant::now() + PING_INTERVAL;
                            return Poll::Ready(Some(Ok(Bytes::from_static(b": ping\n\n"))));
                        }
                    }
                }
            }
        }
    }

    SseStream {
        handle,
        cursor,
        watch_rx,
        pending,
        done,
        next_ping,
        waiting: None,
    }
}

/// Drive the NDJSON body from `chat_prepare_native` / `chat_native`, translating each line into
/// AG-UI events on `handle`. Dropping `body` on `cancel_rx` closes `FrontHost::tx` and aborts
/// the underlying native turn.
pub async fn drive_run(
    handle: Arc<RunHandle>,
    mut body: Body,
    mut cancel_rx: oneshot::Receiver<()>,
) {
    let mut buf: Vec<u8> = Vec::new();
    let mut cancelled = false;
    loop {
        let frame_res = tokio::select! {
            biased;
            _ = &mut cancel_rx => {
                cancelled = true;
                break;
            }
            frame = body.frame() => frame,
        };
        let Some(frame) = frame_res else {
            break;
        };
        let Ok(frame) = frame else {
            break;
        };
        let Ok(data) = frame.into_data() else {
            continue;
        };
        buf.extend_from_slice(&data);
        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = buf.drain(..=pos).collect();
            let line = match std::str::from_utf8(&line_bytes) {
                Ok(s) => s.trim(),
                Err(_) => continue,
            };
            if line.is_empty() {
                continue;
            }
            if let Ok(ev) = wtf16::parse(line) {
                if handle.push_ndjson(&ev) {
                    return;
                }
            }
        }
    }
    if cancelled {
        drop(body);
        return;
    }
    if !buf.is_empty() {
        if let Ok(s) = std::str::from_utf8(&buf) {
            let line = s.trim();
            if !line.is_empty() {
                if let Ok(ev) = wtf16::parse(line) {
                    if handle.push_ndjson(&ev) {
                        return;
                    }
                }
            }
        }
    }
    handle.finish_eof();
}
