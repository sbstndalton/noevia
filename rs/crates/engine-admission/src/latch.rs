//! The inference admission latch registry, in this process (sbstndalton/noevia#2972): a port of core
//! `inference-admission-lease.cjs` (`createLatches`, `createAdmission` and the route's decisions in
//! `createAdmissionRoutes`). Node's registry is reached over loopback
//! (`PUT`/`DELETE /internal/inference-admission/lease/{id}`, `POST …/renew`); this one is asked in
//! process by [`crate::Admission`] when it is installed ([`install`]), so a lease needs no Node call.
//!
//! What it keeps of Node's, exactly (differential replay: `tests/latch_oracle.rs` over
//! `tests/fixtures/inference-admission-latch-node.v2.json`, recorded from Node's route):
//!
//! - the order of the refusals of a take: no session `503`, another epoch or incarnation `410`, a ticket
//!   already latched `409`, a ticket already given back `404`, then the ask's own answer;
//! - the asks and their words ([`Registry::put`]); which holds each takes, in which order, and the order
//!   they are given back in ([`Holds`] is what `createAdmission` was handed: the maintenance gate, the
//!   engine's queue or the budget, a machine's turn, the Diary exchange's throttle and pause);
//! - a caller that goes away while waiting holds nothing and is answered nothing; a ticket given back
//!   while its hold was being taken is released at once;
//! - a latch not renewed within the TTL ends by itself; a renewal of an ended latch is `404`; giving back
//!   is always `204`;
//! - a new session epoch (a restarted authority) or no session ends every latch at once;
//! - a gate latch covers one call ([`Registry::cover`]); an ended latch that covers a call still running
//!   keeps its count until that call settles, at most `settle` (#2495).
//!
//! Every table operation is synchronous under a std mutex that is never held across an await, and no
//! hold is given back while it is locked.

use model_stream::Cancel;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use tokio::time::Instant;

/// `TTL_MS`.
pub const TTL: Duration = crate::authority::TTL;
/// `SETTLE_MS` (#2495).
pub const SETTLE: Duration = Duration::from_millis(5000);
/// `MAX_WAIT_MS`.
pub const MAX_WAIT: Duration = crate::authority::MAX_WAIT;
/// How many given-back tickets are remembered.
const GIVEN: usize = 4096;
const BUSY: &str = "The model is busy. Try again shortly.";
/// `THROTTLED`.
pub const THROTTLED: &str = "Please wait before sending another message";
/// rust-chat-admission.cjs `GATE_ROUTES`.
const GATE_ROUTES: [&str; 2] = ["chat", "diary"];
/// The statuses a refusal keeps; anything else is the `503` busy.
const KEPT: [u16; 4] = [400, 409, 429, 503];

/// A hold, given back when it is dropped (so a cancelled take can strand nothing).
pub struct Leave(Option<Box<dyn FnOnce() + Send>>);

impl Leave {
    pub fn new(f: impl FnOnce() + Send + 'static) -> Leave {
        Leave(Some(Box::new(f)))
    }

    /// A hold of nothing.
    pub fn none() -> Leave {
        Leave(None)
    }
}

impl Drop for Leave {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

/// Why a hold was not given: what Node's thrown error carried.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fault {
    pub status: Option<u16>,
    /// `e.message`: shown only where Node showed it (the maintenance gate's own words).
    pub message: Option<String>,
    /// `e.publicMessage`.
    pub public: Option<String>,
    pub code: Option<String>,
}

impl Fault {
    /// `refusal(status, message, code)`.
    pub fn refusal(status: u16, message: &str, code: Option<&str>) -> Fault {
        Fault {
            status: Some(status),
            message: Some(message.to_owned()),
            public: Some(message.to_owned()),
            code: code.map(str::to_owned),
        }
    }
}

/// The engine queue's lease (`modelManager.acquireLease`).
pub struct GateLease {
    /// The `x-noevia-lease` value the model request carries, when the gate gave one.
    pub header: Option<String>,
    pub release: Leave,
}

/// `chatMachines.target(role)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub machine: String,
    pub model: String,
    /// Where that machine is (its name, address and port), for the holds that check its readiness
    /// themselves. The latch compares `machine` and `model` only.
    pub place: Option<crate::machines::Target>,
    /// When `place` is `None` because the registry row carried an integer port outside
    /// `0..=u32::MAX`, the 409 `machineUnreachable` fault `machine_ready` answers (matching Node's
    /// `native-machines-client` + `chatMachines.ready` 409 rather than 503).
    pub unready: Option<Fault>,
}

pub type Wait<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What `createAdmission` was handed: this process's holds. `gone` is cancelled when the asker left.
pub trait Holds: Send + Sync + 'static {
    /// `modelManager.enterInference()`: the maintenance gate's inference count, or its refusal.
    fn enter(&self) -> Result<Leave, Fault>;
    /// `modelManager.enterInferenceWithin(waitMs, signal)`: the same, waiting at most `wait` for a held gate.
    fn enter_within<'a>(
        &'a self,
        wait: Duration,
        gone: &'a Cancel,
    ) -> Wait<'a, Result<Leave, Fault>>;
    /// `modelManager.acquireLease(model, {signal, maxWaitMs})`. `None`: no gate is configured.
    fn gate<'a>(
        &'a self,
        model: &'a str,
        max_wait: Duration,
        gone: &'a Cancel,
    ) -> Option<Wait<'a, Result<GateLease, Fault>>>;
    /// `admitEngineModel(model, signal)`: the budget check, asked only without a gate.
    fn budget<'a>(&'a self, model: &'a str, gone: &'a Cancel) -> Wait<'a, Result<(), Fault>>;
    /// Whether these holds take a machine's turn themselves (sbstndalton/noevia#3247 slice F,
    /// `NOEVIA_RUST_ADMISSION_AUTHORITY`). False (the default): an ask that names a machine is never
    /// given to this registry by [`crate::Admission`]; Node's latch is asked, as before.
    fn machine_turns(&self) -> bool {
        false
    }
    /// `chatMachines?.target(role)`: the role's machine now (`None`: it runs here). `Err`: the
    /// registry could not be read, as Node's `target` throws it (`machinesUnavailable`).
    fn machine_target<'a>(&'a self, role: &'a str) -> Wait<'a, Result<Option<Target>, Fault>>;
    /// `chatMachines.ready(target)`: `Err` carries its `error` (as `public`) and `code`.
    fn machine_ready<'a>(&'a self, target: &'a Target) -> Wait<'a, Result<(), Fault>>;
    /// `chatMachines.beginTurn(machine)`: the turn counted on that machine until the hold is
    /// dropped. `Err`: it could not be counted, as Node's `beginTurn` throws it; nothing is counted.
    fn begin_turn<'a>(&'a self, machine: &'a str) -> Wait<'a, Result<Leave, Fault>>;
    /// Whether Diary exchanges are admitted here (`diaryExchange` was given).
    fn diary(&self) -> bool;
    /// `diaryExchange.rateLimited(user)`.
    fn throttled(&self, user: &str) -> bool;
    /// `diaryExchange.foreground()`: the backfill's pause.
    fn foreground(&self) -> Leave;
}

/// One taken ask: its holds in the order they are given back (first to last), the gate route it may
/// cover and the engine queue's header.
struct Held {
    release: Vec<Leave>,
    gate: Option<&'static str>,
    header: Option<String>,
}

fn give_back(release: Vec<Leave>) {
    for leave in release {
        drop(leave);
    }
}

/// `text(v)`: a string of 1 to 1024 UTF-16 units.
fn text(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 1024)
}

fn bad(message: &str) -> Fault {
    Fault::refusal(400, message, None)
}

async fn hold_engine(holds: &dyn Holds, model: &str, gone: &Cancel) -> Result<Held, Fault> {
    let leave = holds.enter().map_err(|mut e| {
        if e.public.is_none() {
            e.public = if e.status == Some(503) {
                e.message.clone()
            } else {
                Some(BUSY.to_owned())
            };
        }
        e
    })?;
    match holds.gate(model, MAX_WAIT, gone) {
        Some(wait) => {
            // A refusal: `leave` is dropped, the count given back.
            let gate = wait.await?;
            if gone.is_cancelled() {
                drop(leave);
                drop(gate.release);
                return Err(Fault::default());
            }
            Ok(Held {
                release: vec![gate.release, leave],
                gate: None,
                header: gate.header,
            })
        }
        None => {
            holds.budget(model, gone).await?;
            if gone.is_cancelled() {
                return Err(Fault::default());
            }
            Ok(Held {
                release: vec![leave],
                gate: None,
                header: None,
            })
        }
    }
}

async fn hold_machine(
    holds: &dyn Holds,
    role: &str,
    machine: &str,
    model: &str,
) -> Result<Held, Fault> {
    // The assignment moved since the front read it: say so rather than count a turn on the wrong machine.
    let target = holds
        .machine_target(role)
        .await?
        .filter(|t| t.machine == machine && t.model == model)
        .ok_or_else(|| Fault::refusal(409, BUSY, None))?;
    holds.machine_ready(&target).await.map_err(|e| Fault {
        status: Some(409),
        message: e.public.clone(),
        public: e.public,
        code: Some(
            e.code
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| "machineUnreachable".to_owned()),
        ),
    })?;
    // Counted last: every refusal above holds nothing.
    Ok(Held {
        release: vec![holds.begin_turn(machine).await?],
        gate: None,
        header: None,
    })
}

/// Chat port S8: the inference gate alone, as a chat turn (or the Diary local exchange) meets it.
async fn hold_gate(
    holds: &dyn Holds,
    route: &'static str,
    wait: Duration,
    gone: &Cancel,
) -> Result<Held, Fault> {
    let leave = holds.enter_within(wait, gone).await.map_err(|mut e| {
        e.status = Some(e.status.unwrap_or(503));
        e.public.clone_from(&e.message);
        e
    })?;
    // The front went away as the gate let it in (review P2-2): the count is given back before refusing.
    if gone.is_cancelled() {
        return Err(Fault::default());
    }
    Ok(Held {
        release: vec![leave],
        gate: Some(route),
        header: None,
    })
}

async fn hold_exchange(
    holds: &dyn Holds,
    user: &str,
    wait: Duration,
    gone: &Cancel,
) -> Result<Held, Fault> {
    let leave = holds.enter_within(wait, gone).await.map_err(|mut e| {
        e.status = Some(e.status.unwrap_or(503));
        e.public = e
            .public
            .take()
            .or_else(|| e.message.clone().filter(|m| !m.is_empty()))
            .or_else(|| Some(BUSY.to_owned()));
        e
    })?;
    if holds.throttled(user) {
        drop(leave);
        return Err(Fault::refusal(429, THROTTLED, None));
    }
    Ok(Held {
        release: vec![holds.foreground(), leave],
        gate: None,
        header: None,
    })
}

/// `createAdmission`'s dispatcher: what `ask` holds, or its refusal.
async fn admit(
    holds: &dyn Holds,
    ask: &Value,
    gate_wait: Duration,
    gone: &Cancel,
) -> Result<Held, Fault> {
    // Anything that is not an object names nothing: the model's refusal, as in Node.
    let empty = Map::new();
    let o = ask.as_object().unwrap_or(&empty);
    if let Some(gate) = o.get("gate") {
        let route = gate
            .as_str()
            .and_then(|g| GATE_ROUTES.iter().find(|r| **r == g))
            .filter(|_| o.len() == 1)
            .ok_or_else(|| bad("Unknown gate."))?;
        return hold_gate(holds, route, gate_wait, gone).await;
    }
    if let Some(exchange) = o.get("diaryExchange") {
        if !holds.diary() {
            return Err(bad("Diary exchanges are not admitted here."));
        }
        let user = text(exchange.get("user"))
            .filter(|_| {
                !["model", "role", "machine"]
                    .iter()
                    .any(|k| o.contains_key(*k))
            })
            .ok_or_else(|| bad("A user is required."))?;
        return hold_exchange(holds, user, crate::GATE_WAIT, gone).await;
    }
    let model = text(o.get("model")).ok_or_else(|| bad("A model is required."))?;
    if let Some(embedding) = o.get("embedding") {
        if embedding != &Value::Bool(true) || o.keys().any(|k| k != "embedding" && k != "model") {
            return Err(bad("Invalid embedding lease."));
        }
        if gone.is_cancelled() {
            return Err(Fault::default());
        }
        return Ok(Held {
            release: vec![holds.enter()?],
            gate: None,
            header: None,
        });
    }
    if !o.contains_key("role") && !o.contains_key("machine") {
        return hold_engine(holds, model, gone).await;
    }
    let machine = text(o.get("machine"))
        .filter(|_| o.get("role").and_then(Value::as_str) == Some("smart"))
        .ok_or_else(|| bad("Only the Smart role runs research."))?;
    hold_machine(holds, "smart", machine, model).await
}

/// The session a call must be of: the authority's epoch and the incarnation it issued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub epoch: String,
    pub incarnation: u64,
}

/// The `x-noevia-admission-epoch` and `x-noevia-admission-incarnation` a call carries.
#[derive(Debug, Clone, Copy, Default)]
pub struct Fence<'a> {
    pub epoch: Option<&'a str>,
    pub incarnation: Option<&'a str>,
}

/// An answer: Node's status, JSON body and the two bounded headers of a refusal.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub body: Option<Value>,
    /// `X-Noevia-Admission-Code`.
    pub code: Option<String>,
    /// `Retry-After`.
    pub retry_after: Option<&'static str>,
}

impl Answer {
    fn plain(status: u16, body: Value) -> Answer {
        Answer {
            status,
            body: Some(body),
            code: None,
            retry_after: None,
        }
    }

    fn busy(status: u16) -> Answer {
        Answer::plain(status, json!({ "error": BUSY }))
    }
}

#[derive(Default)]
struct Cell {
    release: Vec<Leave>,
    covering: bool,
    settled: bool,
    ended: bool,
}

struct Latch {
    cell: Arc<Mutex<Cell>>,
    gate: Option<&'static str>,
    epoch: String,
    seq: u64,
    deadline: Instant,
}

#[derive(Default)]
struct State {
    session: Option<Session>,
    latches: HashMap<String, Latch>,
    given: HashSet<String>,
    given_order: VecDeque<String>,
    seq: u64,
}

struct Inner {
    holds: Arc<dyn Holds>,
    state: Mutex<State>,
    ttl: Duration,
    settle: Duration,
    gate_wait: Duration,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    match m.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// The call a gate latch covers: [`Settle::settle`] once it has ended lets an ended latch give its count back.
pub struct Settle(Arc<Mutex<Cell>>);

impl Settle {
    pub fn settle(&self) {
        let release = {
            let mut cell = locked(&self.0);
            if cell.settled {
                return;
            }
            cell.settled = true;
            if cell.ended {
                std::mem::take(&mut cell.release)
            } else {
                Vec::new()
            }
        };
        give_back(release);
    }
}

/// The registry. Cheap to clone; every clone is the same table.
#[derive(Clone)]
pub struct Registry {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field("latches", &self.size())
            .finish_non_exhaustive()
    }
}

/// Whether `id` is a ticket's shape (`[0-9a-f]{32}`); anything else is the route's `404`.
pub fn ticket_shaped(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn code_shaped(code: &str) -> bool {
    (1..=128).contains(&code.len())
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

impl Registry {
    pub fn new(holds: Arc<dyn Holds>) -> Registry {
        Self::with_timing(holds, TTL, SETTLE, crate::GATE_WAIT)
    }

    /// `gate_wait` is clamped to core's `CHAT_GATE_WAIT_MS`, as `createAdmission` clamps it.
    pub fn with_timing(
        holds: Arc<dyn Holds>,
        ttl: Duration,
        settle: Duration,
        gate_wait: Duration,
    ) -> Registry {
        Registry {
            inner: Arc::new(Inner {
                holds,
                state: Mutex::new(State::default()),
                ttl,
                settle,
                gate_wait: gate_wait.min(crate::GATE_WAIT),
            }),
        }
    }

    pub fn ttl(&self) -> Duration {
        self.inner.ttl
    }

    /// How many latches are held.
    pub fn size(&self) -> usize {
        locked(&self.inner.state).latches.len()
    }

    /// Whether this registry's holds take a machine's turn ([`Holds::machine_turns`]), asked for
    /// every such ask.
    pub fn machine_turns(&self) -> bool {
        self.inner.holds.machine_turns()
    }

    /// The authority's session changed (`authority.onChange`): what an earlier epoch latched, or
    /// everything when there is no session any more, ends now.
    pub fn set_session(&self, next: Option<Session>) {
        let ended: Vec<Latch> = {
            let mut state = locked(&self.inner.state);
            if state.session == next {
                return;
            }
            state.session = next;
            let epoch = state.session.as_ref().map(|s| s.epoch.clone());
            let ids: Vec<String> = state
                .latches
                .iter()
                .filter(|(_, l)| epoch.as_deref() != Some(l.epoch.as_str()))
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter()
                .filter_map(|id| state.latches.remove(id))
                .collect()
        };
        // In the order they were latched, as Node's table ends them.
        let mut ended = ended;
        ended.sort_by_key(|l| l.seq);
        for latch in ended {
            eprintln!("[models] the front's inference lease belonged to an earlier session; it no longer holds the engine");
            self.finish(latch);
        }
    }

    /// `end()` once the latch is out of the table: gives its holds back, or, while the call it covers
    /// is still running, leaves them to that call's settle for at most `settle` (#2495).
    fn finish(&self, latch: Latch) {
        let release = {
            let mut cell = locked(&latch.cell);
            if cell.covering && !cell.settled {
                cell.ended = true;
                let (shared, settle) = (Arc::clone(&latch.cell), self.inner.settle);
                if let Ok(rt) = tokio::runtime::Handle::try_current() {
                    rt.spawn(async move {
                        tokio::time::sleep(settle).await;
                        let release = {
                            let mut c = locked(&shared);
                            if c.settled {
                                return;
                            }
                            c.settled = true;
                            std::mem::take(&mut c.release)
                        };
                        eprintln!("[models] a covered call did not settle after its front lease ended; its gate count is given back");
                        give_back(release);
                    });
                    return;
                }
                // No runtime to bound the wait on: fail towards giving the count back.
                cell.settled = true;
            }
            std::mem::take(&mut cell.release)
        };
        give_back(release);
    }

    fn end(&self, id: &str) -> bool {
        let latch = locked(&self.inner.state).latches.remove(id);
        latch.map(|l| self.finish(l)).is_some()
    }

    /// Null when the call is of the current session; else the refusal's status.
    fn fenced(state: &State, fence: Fence<'_>) -> Option<u16> {
        let Some(now) = state.session.as_ref() else {
            return Some(503);
        };
        (fence.epoch != Some(now.epoch.as_str())
            || fence.incarnation != Some(now.incarnation.to_string().as_str()))
        .then_some(410)
    }

    /// `PUT /internal/inference-admission/lease/{id}`: takes what `ask` holds for ticket `id`.
    /// `None`: the asker went away (`gone`) and is answered nothing. Dropping this future holds nothing.
    pub async fn put(
        &self,
        id: &str,
        fence: Fence<'_>,
        ask: &Value,
        gone: &Cancel,
    ) -> Option<Answer> {
        if !ticket_shaped(id) {
            return Some(Answer::plain(404, json!({ "error": "Not found" })));
        }
        let epoch = {
            let state = locked(&self.inner.state);
            if let Some(status) = Self::fenced(&state, fence) {
                return Some(Answer::busy(status));
            }
            if state.latches.contains_key(id) {
                return Some(Answer::busy(409));
            }
            if state.given.contains(id) {
                return Some(Answer::busy(404));
            }
            state.session.as_ref().map(|s| s.epoch.clone())?
        };
        let chat_gate = ask.get("gate").and_then(Value::as_str) == Some("chat");
        let held = match admit(&*self.inner.holds, ask, self.inner.gate_wait, gone).await {
            Ok(held) => held,
            Err(_) if gone.is_cancelled() => return None,
            Err(e) => {
                let status = e.status.filter(|s| KEPT.contains(s)).unwrap_or(503);
                let code = e.code.filter(|c| !c.is_empty());
                // Bounded metadata survives a front declining to buffer an oversized refusal body.
                let bounded = status == 503 || status == 409;
                let mut body = Map::new();
                body.insert(
                    "error".into(),
                    e.public.unwrap_or_else(|| BUSY.into()).into(),
                );
                if let Some(code) = code.as_ref() {
                    body.insert("code".into(), code.clone().into());
                }
                return Some(Answer {
                    status,
                    body: Some(Value::Object(body)),
                    code: code.filter(|c| bounded && code_shaped(c)),
                    retry_after: (status == 503 && chat_gate).then_some("3"),
                });
            }
        };
        // A wait the caller gave up on, a ticket given back meanwhile, or a session that changed: hold nothing.
        let mut state = locked(&self.inner.state);
        let stale = state.given.contains(id)
            || state.session.as_ref().map(|s| s.epoch.as_str()) != Some(epoch.as_str())
            || state.latches.contains_key(id);
        if gone.is_cancelled() || stale {
            drop(state);
            give_back(held.release);
            return (!gone.is_cancelled()).then(|| Answer::busy(503));
        }
        state.seq += 1;
        let seq = state.seq;
        state.latches.insert(
            id.to_owned(),
            Latch {
                cell: Arc::new(Mutex::new(Cell {
                    release: held.release,
                    ..Cell::default()
                })),
                gate: held.gate,
                epoch,
                seq,
                deadline: Instant::now() + self.inner.ttl,
            },
        );
        drop(state);
        self.watch(id.to_owned(), seq);
        let mut body = Map::new();
        body.insert("lease".into(), id.into());
        body.insert("ttlMs".into(), (self.inner.ttl.as_millis() as u64).into());
        if let Some(header) = held.header {
            body.insert("headers".into(), json!({ "x-noevia-lease": header }));
        }
        Some(Answer::plain(201, Value::Object(body)))
    }

    /// The latch's own end: not renewed within the TTL, it gives its holds back.
    fn watch(&self, id: String, seq: u64) {
        let me = self.clone();
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        rt.spawn(async move {
            loop {
                let deadline = match locked(&me.inner.state).latches.get(&id) {
                    Some(l) if l.seq == seq => l.deadline,
                    _ => return,
                };
                if Instant::now() < deadline {
                    tokio::time::sleep_until(deadline).await;
                    continue;
                }
                let latch = {
                    let mut state = locked(&me.inner.state);
                    match state.latches.get(&id) {
                        Some(l) if l.seq == seq && Instant::now() >= l.deadline => {
                            state.latches.remove(&id)
                        }
                        Some(l) if l.seq == seq => continue,
                        _ => return,
                    }
                };
                if let Some(latch) = latch {
                    eprintln!("[models] the front's inference lease was not renewed; it no longer holds the engine");
                    me.finish(latch);
                }
                return;
            }
        });
    }

    /// `POST …/lease/{id}/renew`: `200 {ttlMs}`; `404` when it has ended; `410` outside the session.
    pub fn renew(&self, id: &str, fence: Fence<'_>) -> Answer {
        if !ticket_shaped(id) {
            return Answer::plain(404, json!({ "error": "Not found" }));
        }
        let mut state = locked(&self.inner.state);
        if Self::fenced(&state, fence).is_some() {
            return Answer::busy(410);
        }
        let deadline = Instant::now() + self.inner.ttl;
        match state.latches.get_mut(id) {
            Some(latch) => {
                latch.deadline = deadline;
                Answer::plain(200, json!({ "ttlMs": self.inner.ttl.as_millis() as u64 }))
            }
            None => Answer::plain(404, json!({ "error": "Not found" })),
        }
    }

    /// `DELETE …/lease/{id}`: `204`, also when it has ended or is still being taken (it is then
    /// released the moment its hold is granted).
    pub fn give_back(&self, id: &str) -> Answer {
        let none = Answer {
            status: 204,
            body: None,
            code: None,
            retry_after: None,
        };
        if !ticket_shaped(id) {
            return Answer::plain(404, json!({ "error": "Not found" }));
        }
        {
            let mut state = locked(&self.inner.state);
            if state.given.insert(id.to_owned()) {
                state.given_order.push_back(id.to_owned());
                if state.given_order.len() > GIVEN {
                    if let Some(old) = state.given_order.pop_front() {
                        state.given.remove(&old);
                    }
                }
            }
        }
        self.end(id);
        none
    }

    /// Chat port S8: whether live gate latch `id` covers one call on `route`; each covers one call only.
    pub fn cover(&self, id: &str, route: &str) -> Option<Settle> {
        let state = locked(&self.inner.state);
        let latch = state.latches.get(id).filter(|l| l.gate == Some(route))?;
        let mut cell = locked(&latch.cell);
        if cell.covering {
            return None;
        }
        cell.covering = true;
        Some(Settle(Arc::clone(&latch.cell)))
    }
}

/// This process's registry, once [`install`]ed: every [`crate::Admission`] of the process's one
/// authority ([`crate::Admission::new`]) asks it instead of Node's.
pub fn installed() -> Option<&'static Registry> {
    NATIVE.get()
}

static NATIVE: OnceLock<Registry> = OnceLock::new();

/// Makes `holds` this process's latch (sbstndalton/noevia#2972), in a session of this process's one
/// authority. Once only: false when a registry was installed before.
pub fn install(holds: Arc<dyn Holds>) -> bool {
    let registry = Registry::new(holds);
    registry.set_session(Some(Session {
        epoch: crate::authority::global().epoch().to_owned(),
        incarnation: crate::authority::NATIVE_INCARNATION,
    }));
    NATIVE.set(registry).is_ok()
}
