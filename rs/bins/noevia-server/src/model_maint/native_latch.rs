//! The maintenance latch, in this process (sbstndalton/noevia#3247 slice F): a port of core
//! `model-maintenance-lease.cjs` `createLeases` and of the decisions of `createLeaseRoutes`. Node's
//! latch is reached over loopback (`POST /internal/model-maintenance/lease`, `…/<id>/renew`,
//! `DELETE …/<id>`, `DELETE …/ticket/<t>`, `POST|DELETE …/recovery/<t>`); this one is asked in process
//! by [`super::node_lease::NodeLeases`] for the same calls, and its answer is read by the same code
//! that reads Node's. Nothing listens: it adds no route and has no network surface.
//!
//! It runs only with `NOEVIA_RUST_MAINT_AUTHORITY=1` ([`SWITCH`], strict, off by default) and only
//! where no Node can be running an inference ([`production`]): the web supervisor started this front
//! without Node (`NOEVIA_FRONT_ONLY=1`), this front latches its own inference admission
//! (`NOEVIA_RUST_ADMISSION_LATCH=rust`, so the maintenance authority counts every inference), and no
//! Node start has registered with the maintenance authority in this process's life. In every other
//! case Node's latch is asked exactly as before, and no answer is still "no lease, no work".
//!
//! What it keeps of Node's, exactly (differential replay: `tests/maintenance_latch_native.rs` over
//! `tests/fixtures/maintenance-latch-node.v1.json`, recorded from Node's route by
//! `tools/gen-maintenance-latch-oracle.cjs`):
//!
//! - the answers: `201 {lease, ttlMs, renewMs, hardMs, generation}`, `409 {error, chatActive}` while
//!   busy, `410 {error, code: "ticketCancelled"}` for a ticket already given back, `503` when the hold
//!   could not be taken or the table is saturated, `400` for an ask that is not one, `404` for anything
//!   that is not a latch, `200 {}` for a renewal, `204` for a release (also of nothing);
//! - the timing: a latch not renewed within the TTL ends by itself, and however often it is renewed it
//!   ends at its hard cap, which is what was asked for clamped to [`HARD`, `MAX`];
//! - the fencing: a fresh random id and a generation that only grows per grant; one ticket is one
//!   latch (a repeated ask returns the grant taken under it); a ticket given back is remembered and
//!   refused for the life of the process, and at capacity new asks are refused rather than an old
//!   cancellation forgotten;
//! - the recovery obligations: a latch that ends by itself (not released) owes a recovery under its
//!   ticket; an obligation is lifted only by a repair that names a current recovery latch, with its
//!   generation, whose incident set (the obligations present when it was taken) contains that ticket.
//!
//! Not kept, because it cannot happen here: Node awaits its hold, so a `DELETE …/ticket/<t>` can land
//! while the hold is being taken (the grant is then given back, 410). This hold is synchronous and the
//! whole take is one step under the table's mutex, so there is no such window.
//!
//! Latches end on time, not only when the table is next asked (noevia#3288): [`Latch::spawn_reaper`]
//! (started by [`production`]) sweeps at the earliest deadline, so a latch that was not renewed ends,
//! owes its recovery and closes admission at its TTL even while nothing else calls in.
//!
//! An id this table granted names itself (noevia#3288): its second half is a keyed hash of its first
//! half under a key only this table has, so [`Latch::issued`] knows every id it ever granted, for the
//! life of the process, with no table of ended ids to fill up and forget.
//!
//! Every table operation is synchronous under a std mutex that is never held across an await, and no
//! hold is given back while it is locked. The hold and the barrier are called while it is locked (the
//! check and the take are one step, as on Node's one thread): they must not call back into the latch.

use super::lease;
use engine_admission::latch::Leave;
use serde_json::{json, Map, Value};
use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use tokio::time::Instant;

/// Strict: unset, empty or `0` is off; `1` is on; anything else refuses the start (the value is
/// never repeated). Off, nothing in this module runs.
pub const SWITCH: &str = "NOEVIA_RUST_MAINT_AUTHORITY";
/// The path Node's latch answers on, and the one this latch is asked with.
pub const PREFIX: &str = "/internal/model-maintenance/lease";
/// `BODY_LIMIT`.
pub const BODY_LIMIT: usize = 4096;
/// `TICKET_TOMBSTONES`.
pub const TICKET_TOMBSTONES: usize = 1024;
/// How long the reaper sleeps when no latch is held before it looks again (it is woken by a grant).
const REAP_IDLE: Duration = Duration::from_secs(60);
/// inference-maintenance.cjs `busy()`.
pub const BUSY: &str =
    "Inference is busy. Wait for requests to finish before changing native presets.";
const CANCELLED: &str = "That maintenance hold was given back before it was granted.";
const NOT_TAKEN: &str = "The maintenance hold could not be taken.";
const BAD_ASK: &str = "maxMs must be a whole number of milliseconds.";
const BAD_PROOF: &str = "A current repair lease and generation are required.";
const NOT_COVERED: &str = "That repair no longer covers this incident.";
/// `Number.MAX_SAFE_INTEGER`.
const SAFE: i64 = 9_007_199_254_740_991;

/// Why the hold was not given (what Node's `holdLocal` threw).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldFault {
    /// 409. `chat_active`: only inference requests of this process are running (they end on their own).
    Busy { chat_active: bool },
    /// Anything else: 503.
    Failed,
}

/// `hold({recovery})`: this process's own admission, held until the [`Leave`] is dropped.
pub type Hold = Arc<dyn Fn(bool) -> Result<Leave, HoldFault> + Send + Sync>;
/// `barrier()`: closes admission while a recovery is owed, until the [`Leave`] is dropped.
pub type Barrier = Arc<dyn Fn() -> Leave + Send + Sync>;

/// The limits, sealed at construction: no ask can raise one.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub ttl: Duration,
    pub hard: Duration,
    pub max: Duration,
    pub tombstones: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            ttl: lease::TTL,
            hard: lease::HARD,
            max: lease::MAX,
            tombstones: TICKET_TOMBSTONES,
        }
    }
}

/// One answer, as Node's route gives it: the status and the JSON body (`None`: no body).
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub body: Option<Value>,
}

impl Answer {
    fn of(status: u16, body: Value) -> Answer {
        Answer {
            status,
            body: Some(body),
        }
    }

    fn empty(status: u16) -> Answer {
        Answer { status, body: None }
    }

    fn not_found() -> Answer {
        Answer::of(404, json!({ "error": "Not found" }))
    }
}

struct Entry {
    release: Leave,
    until: Instant,
    hard_at: Instant,
    cap_ms: u64,
    ticket: Option<String>,
    recovery: bool,
    generation: u64,
    /// The obligations present when this latch was taken: what a repair under it may complete.
    incidents: HashSet<String>,
    seq: u64,
}

#[derive(Default)]
struct State {
    leases: HashMap<String, Entry>,
    tombstones: HashSet<String>,
    saturated: bool,
    unbar: Option<Leave>,
    recovery_keys: HashSet<String>,
    completed: HashSet<String>,
    overflow: bool,
    generation: u64,
    seq: u64,
}

struct Inner {
    state: Mutex<State>,
    hold: Hold,
    barrier: Option<Barrier>,
    limits: Limits,
    /// The key of this table's id tags ([`Latch::issued`]): random per table, never shown.
    tag_key: RandomState,
    /// Wakes the reaper at a grant, whose deadline may be sooner than the one it sleeps to.
    wake: Arc<tokio::sync::Notify>,
}

enum Refused {
    Busy { chat_active: bool },
    Cancelled,
    Unavailable,
}

/// The latch table. Cheap to clone; every clone is the same table.
#[derive(Clone)]
pub struct Latch {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Latch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Latch")
            .field("size", &self.size())
            .finish_non_exhaustive()
    }
}

fn is_hex32(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn random_hex() -> String {
    use rand_core::RngCore;
    let mut b = [0u8; 16];
    rand_core::OsRng.fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The tag of an id's first half under `key`: 16 lowercase hex digits.
fn tag(key: &RandomState, head: &str) -> String {
    format!("{:016x}", key.hash_one(head))
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// `String.prototype.trim()` leaves nothing: only JavaScript white space and line terminators.
fn blank(text: &str) -> bool {
    text.chars().all(|c| {
        matches!(
            c,
            '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
                ..='\u{200a}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202f}'
                    | '\u{205f}'
                    | '\u{3000}'
                    | '\u{feff}'
        )
    })
}

/// `Number.isSafeInteger(v)`.
fn safe_integer(v: &Value) -> Option<i64> {
    v.as_i64()
        .filter(|n| (-SAFE..=SAFE).contains(n))
        .or_else(|| {
            v.as_f64()
                .filter(|f| f.fract() == 0.0 && f.abs() <= SAFE as f64)
                .map(|f| f as i64)
        })
}

/// What an acquire asks: `readAsk(req)`.
#[derive(Debug, Default, PartialEq, Eq)]
struct Ask {
    max_ms: Option<i64>,
    ticket: Option<String>,
    recovery: bool,
}

fn object_of(body: Option<&str>) -> Option<Option<Map<String, Value>>> {
    let text = body.unwrap_or("");
    if text.len() > BODY_LIMIT {
        return None;
    }
    if blank(text) {
        return Some(None);
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(o)) => Some(Some(o)),
        _ => None,
    }
}

/// `None`: not an ask (a 400 that holds nothing).
fn read_ask(body: Option<&str>) -> Option<Ask> {
    let Some(o) = object_of(body)? else {
        return Some(Ask::default());
    };
    if o.keys()
        .any(|k| k != "maxMs" && k != "ticket" && k != "recovery")
    {
        return None;
    }
    let recovery = match o.get("recovery") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return None,
    };
    let ticket = match o.get("ticket") {
        None => None,
        Some(Value::String(t)) if is_hex32(t) => Some(t.clone()),
        Some(_) => return None,
    };
    let max_ms = match o.get("maxMs") {
        None => None,
        Some(v) => Some(safe_integer(v)?),
    };
    Some(Ask {
        max_ms,
        ticket,
        recovery,
    })
}

/// `readAsk(req, true)`: the repair's proof `{lease, generation}` and nothing else.
fn read_proof(body: Option<&str>) -> Option<(String, u64)> {
    let o = object_of(body)??;
    if o.keys().any(|k| k != "lease" && k != "generation") {
        return None;
    }
    let lease = o
        .get("lease")
        .and_then(Value::as_str)
        .filter(|l| is_hex32(l))?;
    let generation = o
        .get("generation")
        .and_then(safe_integer)
        .filter(|g| *g > 0)
        .and_then(|g| u64::try_from(g).ok())?;
    Some((lease.to_owned(), generation))
}

impl Latch {
    pub fn new(hold: Hold, barrier: Option<Barrier>) -> Latch {
        Latch::with(hold, barrier, Limits::default())
    }

    pub fn with(hold: Hold, barrier: Option<Barrier>, limits: Limits) -> Latch {
        Latch {
            inner: Arc::new(Inner {
                state: Mutex::new(State::default()),
                hold,
                barrier,
                limits,
                tag_key: RandomState::new(),
                wake: Arc::new(tokio::sync::Notify::new()),
            }),
        }
    }

    /// A fresh id that names this table: 16 random hex digits, then their tag (still 32 hex, as
    /// Node's ids are, so every caller reads it the same).
    fn fresh_id(&self) -> String {
        let head = random_hex()[..16].to_owned();
        let tail = tag(&self.inner.tag_key, &head);
        head + &tail
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        match self.inner.state.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        }
    }

    /// `capFor(requested, hardMs, maxMs)`, in milliseconds.
    fn cap_ms(&self, requested: Option<i64>) -> u64 {
        let hard = i128::from(millis(self.inner.limits.hard));
        let max = i128::from(millis(self.inner.limits.max));
        let cap = match requested {
            None => hard,
            Some(r) => i128::from(r).max(hard).min(hard.max(max)),
        };
        u64::try_from(cap).unwrap_or(u64::MAX)
    }

    fn renew_ms(&self) -> u64 {
        millis(lease::RENEW).min((millis(self.inner.limits.ttl) / 3).max(1))
    }

    fn grant_of(&self, id: &str, entry: &Entry) -> Value {
        json!({
            "lease": id,
            "ttlMs": millis(self.inner.limits.ttl),
            "renewMs": self.renew_ms(),
            "hardMs": entry.cap_ms,
            "generation": entry.generation,
        })
    }

    /// `arm(id)`: the latch ends at the TTL from now, or at its hard cap if that is sooner.
    fn arm(&self, entry: &mut Entry, now: Instant) {
        let left = self
            .inner
            .limits
            .ttl
            .min(entry.hard_at.saturating_duration_since(now));
        entry.until = now + left;
    }

    fn require_recovery(&self, state: &mut State, ticket: &str) {
        if state.completed.contains(ticket) {
            return;
        }
        if !state.recovery_keys.contains(ticket)
            && state.recovery_keys.len() >= self.inner.limits.tombstones
        {
            state.overflow = true;
            state.saturated = true;
        } else {
            state.recovery_keys.insert(ticket.to_owned());
        }
        self.bar(state);
    }

    fn bar(&self, state: &mut State) {
        if state.unbar.is_none() {
            if let Some(barrier) = self.inner.barrier.as_ref() {
                state.unbar = Some(barrier());
            }
        }
    }

    /// `end(id, why)`. `why`: it ended by itself, which owes a recovery under its ticket.
    fn end(&self, state: &mut State, id: &str, why: Option<&str>, out: &mut Vec<Leave>) -> bool {
        let Some(entry) = state.leases.remove(id) else {
            return false;
        };
        if let Some(why) = why {
            let key = entry.ticket.clone().unwrap_or_else(|| id.to_owned());
            self.require_recovery(state, &key);
            eprintln!(
                "[models] the front's maintenance lease {why}; chat and tuning may run again"
            );
        }
        out.push(entry.release);
        true
    }

    /// Node's timers: every latch whose time has come ends, the earliest first.
    fn sweep(&self, state: &mut State, now: Instant, out: &mut Vec<Leave>) {
        let mut gone: Vec<(Instant, u64, String, bool)> = state
            .leases
            .iter()
            .filter(|(_, e)| now >= e.until)
            .map(|(id, e)| (e.until, e.seq, id.clone(), e.until >= e.hard_at))
            .collect();
        gone.sort();
        for (_, _, id, hard) in gone {
            let why = if hard {
                "passed its limit"
            } else {
                "was not renewed"
            };
            self.end(state, &id, Some(why), out);
        }
    }

    fn acquire(&self, state: &mut State, now: Instant, ask: &Ask) -> Result<Value, Refused> {
        let ticket = ask.ticket.as_deref();
        if ticket.is_some_and(|t| state.tombstones.contains(t)) {
            return Err(Refused::Cancelled);
        }
        if let Some(t) = ticket {
            // One ticket is one latch: a repeated ask returns the grant taken under it.
            if let Some((id, entry)) = state
                .leases
                .iter()
                .find(|(_, e)| e.ticket.as_deref() == Some(t))
            {
                return Ok(self.grant_of(id, entry));
            }
        }
        if state.saturated {
            return Err(Refused::Unavailable);
        }
        let cap_ms = self.cap_ms(ask.max_ms);
        let release = (self.inner.hold)(ask.recovery).map_err(|f| match f {
            HoldFault::Busy { chat_active } => Refused::Busy { chat_active },
            HoldFault::Failed => Refused::Unavailable,
        })?;
        let id = self.fresh_id();
        state.generation += 1;
        state.seq += 1;
        let hard_at = now
            .checked_add(Duration::from_millis(cap_ms))
            .unwrap_or(now + self.inner.limits.max);
        let mut entry = Entry {
            release,
            until: now,
            hard_at,
            cap_ms,
            ticket: ask.ticket.clone(),
            recovery: ask.recovery,
            generation: state.generation,
            incidents: state.recovery_keys.clone(),
            seq: state.seq,
        };
        self.arm(&mut entry, now);
        let grant = self.grant_of(&id, &entry);
        state.leases.insert(id, entry);
        // Its deadline may be sooner than the one the reaper sleeps to.
        self.inner.wake.notify_one();
        Ok(grant)
    }

    fn renew(&self, state: &mut State, now: Instant, id: &str) -> bool {
        let Some(entry) = state.leases.get_mut(id) else {
            return false;
        };
        if entry.hard_at <= now {
            return false;
        }
        self.arm(entry, now);
        true
    }

    /// `releaseTicket(ticket)`: ends the latch asked for under it and remembers the ticket, so an
    /// ask that names it later is refused.
    fn release_ticket(&self, state: &mut State, ticket: &str, out: &mut Vec<Leave>) {
        if state.tombstones.contains(ticket)
            || state.tombstones.len() < self.inner.limits.tombstones
        {
            state.tombstones.insert(ticket.to_owned());
        } else {
            state.saturated = true;
        }
        let held = state
            .leases
            .iter()
            .find(|(_, e)| e.ticket.as_deref() == Some(ticket))
            .map(|(id, _)| id.clone());
        if let Some(id) = held {
            self.end(state, &id, None, out);
        }
    }

    /// `completeRecovery(ticket, proof)`.
    fn complete_recovery(
        &self,
        state: &mut State,
        now: Instant,
        ticket: &str,
        proof: &(String, u64),
        out: &mut Vec<Leave>,
    ) -> bool {
        // A retry for an incident already completed is harmless.
        if state.completed.contains(ticket) {
            return true;
        }
        let incidents = match state.leases.get(&proof.0) {
            Some(e)
                if e.recovery
                    && e.generation == proof.1
                    && e.hard_at > now
                    && e.until > now
                    && e.incidents.contains(ticket) =>
            {
                e.incidents.clone()
            }
            _ => return false,
        };
        let merged = state.completed.union(&incidents).count();
        if state.overflow || merged > self.inner.limits.tombstones {
            state.overflow = true;
            state.saturated = true;
            self.bar(state);
            return false;
        }
        // Only the obligations present when this exact repair took its latch.
        for key in incidents {
            state.recovery_keys.remove(&key);
            state.completed.insert(key);
        }
        if state.completed.len() >= self.inner.limits.tombstones {
            state.saturated = true;
        }
        if state.recovery_keys.is_empty() {
            if let Some(lift) = state.unbar.take() {
                out.push(lift);
            }
        }
        true
    }

    /// One call, as Node's route answers it once the caller is trusted. `target` is the path (a
    /// query is ignored); `body` is the request's text. `None`: not this route's path.
    pub fn handle(&self, method: &str, target: &str, body: Option<&str>) -> Option<Answer> {
        let target = target.split('?').next().unwrap_or("");
        let rest = target.strip_prefix(PREFIX)?;
        if !rest.is_empty() && !rest.starts_with('/') {
            return None;
        }
        let now = Instant::now();
        let mut out = Vec::new();
        let answer = {
            let mut state = self.lock();
            self.sweep(&mut state, now, &mut out);
            self.route(&mut state, now, method, rest, body, &mut out)
        };
        // No hold is given back while the table is locked.
        drop(out);
        Some(answer)
    }

    fn route(
        &self,
        state: &mut State,
        now: Instant,
        method: &str,
        rest: &str,
        body: Option<&str>,
        out: &mut Vec<Leave>,
    ) -> Answer {
        if let Some(ticket) = rest.strip_prefix("/recovery/") {
            if !is_hex32(ticket) {
                return Answer::not_found();
            }
            return match method {
                "POST" => {
                    self.require_recovery(state, ticket);
                    Answer::empty(204)
                }
                "DELETE" => {
                    let Some(proof) = read_proof(body) else {
                        return Answer::of(400, json!({ "error": BAD_PROOF }));
                    };
                    if self.complete_recovery(state, now, ticket, &proof, out) {
                        Answer::empty(204)
                    } else {
                        Answer::of(409, json!({ "error": NOT_COVERED }))
                    }
                }
                _ => Answer::not_found(),
            };
        }
        if rest.is_empty() {
            if method != "POST" {
                return Answer::not_found();
            }
            let Some(ask) = read_ask(body) else {
                return Answer::of(400, json!({ "error": BAD_ASK }));
            };
            return match self.acquire(state, now, &ask) {
                Ok(grant) => Answer::of(201, grant),
                Err(Refused::Busy { chat_active }) => {
                    Answer::of(409, json!({ "error": BUSY, "chatActive": chat_active }))
                }
                Err(Refused::Cancelled) => Answer::of(
                    410,
                    json!({ "error": CANCELLED, "code": "ticketCancelled" }),
                ),
                Err(Refused::Unavailable) => Answer::of(503, json!({ "error": NOT_TAKEN })),
            };
        }
        if let Some(ticket) = rest.strip_prefix("/ticket/").filter(|t| is_hex32(t)) {
            if method != "DELETE" {
                return Answer::not_found();
            }
            self.release_ticket(state, ticket, out);
            return Answer::empty(204);
        }
        let Some(path) = rest.strip_prefix('/') else {
            return Answer::not_found();
        };
        let (id, renew) = match path.strip_suffix("/renew") {
            Some(id) => (id, true),
            None => (path, false),
        };
        if !is_hex32(id) {
            return Answer::not_found();
        }
        match (method, renew) {
            ("POST", true) => {
                if self.renew(state, now, id) {
                    Answer::of(200, json!({}))
                } else {
                    Answer::not_found()
                }
            }
            ("DELETE", false) => {
                self.end(state, id, None, out);
                Answer::empty(204)
            }
            _ => Answer::not_found(),
        }
    }

    /// Whether `id` names a latch this table granted (held now, or ended at any time since): calls
    /// about it are answered here, never by Node. Read from the id itself, so it is never forgotten.
    pub fn issued(&self, id: &str) -> bool {
        is_hex32(id) && {
            let (head, tail) = id.split_at(16);
            tag(&self.inner.tag_key, head) == tail
        }
    }

    /// Ends every latch whose time has come, as the next call would, and says when the next one
    /// is due (`None`: none is held). Holds are given back after the table is unlocked.
    pub fn reap(&self) -> Option<Instant> {
        let now = Instant::now();
        let mut out = Vec::new();
        let next = {
            let mut state = self.lock();
            self.sweep(&mut state, now, &mut out);
            state.leases.values().map(|e| e.until).min()
        };
        drop(out);
        next
    }

    /// Ends latches on time (noevia#3288): a task that sleeps to the earliest deadline and reaps,
    /// woken early by a grant. It keeps no table alive: it stops once every clone is dropped. Needs
    /// a tokio runtime; without one nothing is started and latches end at the next call, as before.
    pub fn spawn_reaper(&self) -> bool {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return false;
        };
        let (weak, wake): (Weak<Inner>, _) =
            (Arc::downgrade(&self.inner), Arc::clone(&self.inner.wake));
        runtime.spawn(async move {
            loop {
                let next = match weak.upgrade() {
                    Some(inner) => Latch { inner }.reap(),
                    None => return,
                };
                let until = next.unwrap_or_else(|| Instant::now() + REAP_IDLE);
                tokio::select! {
                    () = tokio::time::sleep_until(until) => {}
                    () = wake.notified() => {}
                }
            }
        });
        true
    }

    /// Whether `ticket` was asked for and latched (or given back) here: its give-back is this
    /// table's to answer.
    pub fn latched_under(&self, ticket: &str) -> bool {
        let state = self.lock();
        state.tombstones.contains(ticket)
            || state
                .leases
                .values()
                .any(|e| e.ticket.as_deref() == Some(ticket))
    }

    /// An empty table with the same hold and barrier and other limits (tests: short limits).
    #[doc(hidden)]
    #[must_use]
    pub fn with_limits(&self, limits: Limits) -> Latch {
        Latch::with(
            Arc::clone(&self.inner.hold),
            self.inner.barrier.clone(),
            limits,
        )
    }

    /// How many latches are held (expired ones ended first).
    pub fn size(&self) -> usize {
        let now = Instant::now();
        let mut out = Vec::new();
        let n = {
            let mut state = self.lock();
            self.sweep(&mut state, now, &mut out);
            state.leases.len()
        };
        drop(out);
        n
    }

    /// Whether a recovery is owed here.
    pub fn recovery_owed(&self) -> bool {
        !self.lock().recovery_keys.is_empty()
    }
}

/// The latch [`super::node_lease::NodeLeases`] asks instead of Node, and when it may.
#[derive(Clone)]
pub struct Native {
    pub latch: Latch,
    /// Whether no Node can be running an inference now. Looked at for every new ask.
    pub eligible: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl std::fmt::Debug for Native {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Native")
            .field("latch", &self.latch)
            .field("eligible", &(self.eligible)())
            .finish()
    }
}

/// This front's own admission as the latch holds it (inference-maintenance.cjs `holdLocal` and
/// `barrier`, for a process whose every inference is counted by the maintenance authority).
struct FrontGate {
    authority: lease::Authority,
    held: AtomicBool,
    barriers: AtomicUsize,
}

impl FrontGate {
    /// `holdLocal(message, {recovery})`: 409 while a latch is held, while a recovery is owed (unless
    /// this is the recovery), or while an inference this front admitted runs, also for a recovery
    /// (noevia#3288): the recovery's settle unloads models, so it waits until what runs has ended.
    /// Nothing new is admitted meanwhile (the authority's recovery flag closes admission), so what
    /// runs drains, and every caller of a recovery retries a busy refusal.
    ///
    /// Every check and the take are one step (noevia#3287): all are made under the authority's own
    /// lock, where an inference is counted ([`lease::Authority::if_no_inference`]), so none is
    /// counted, and no other hold is taken, between a check and the take. What keeps inferences out
    /// afterwards is the authority's lease, as before.
    fn hold(self: &Arc<Self>, recovery: bool) -> Result<Leave, HoldFault> {
        let busy = HoldFault::Busy { chat_active: false };
        let decided = self.authority.if_no_inference(|| {
            if self.held.load(Ordering::Acquire)
                || (self.barriers.load(Ordering::Acquire) > 0 && !recovery)
            {
                return Err(busy);
            }
            self.held
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .map_err(|_| busy)
        });
        match decided {
            Some(Ok(_)) => {}
            Some(Err(fault)) => return Err(fault),
            // A refusal that holds anyway comes first, as before: a running inference is named only
            // when it is the one reason.
            None if self.held.load(Ordering::Acquire)
                || (self.barriers.load(Ordering::Acquire) > 0 && !recovery) =>
            {
                return Err(busy)
            }
            None => return Err(HoldFault::Busy { chat_active: true }),
        }
        let me = Arc::clone(self);
        Ok(Leave::new(move || me.held.store(false, Ordering::Release)))
    }

    /// `barrier(message, {recovery: true})`: admission stays closed until the recovery is proven. The
    /// authority's own recovery flag is what closes this front's inference admission
    /// ([`lease::Authority::enter_inference`]); it is cleared only by a completed recovery.
    fn barrier(self: &Arc<Self>) -> Leave {
        self.barriers.fetch_add(1, Ordering::AcqRel);
        self.authority.require_recovery();
        let me = Arc::clone(self);
        Leave::new(move || {
            me.barriers.fetch_sub(1, Ordering::AcqRel);
        })
    }
}

/// The latch over `authority`'s own counts, eligible only when `no_node()` says no Node can be
/// running an inference and no Node start has ever registered with `authority`.
pub fn over_authority(
    authority: &lease::Authority,
    no_node: impl Fn() -> bool + Send + Sync + 'static,
) -> Native {
    let gate = Arc::new(FrontGate {
        authority: authority.clone(),
        held: AtomicBool::new(false),
        barriers: AtomicUsize::new(0),
    });
    let (holder, barrier) = (Arc::clone(&gate), gate);
    let latch = Latch::new(
        Arc::new(move |recovery| holder.hold(recovery)),
        Some(Arc::new(move || barrier.barrier())),
    );
    let authority = authority.clone();
    Native {
        latch,
        eligible: Arc::new(move || no_node() && !authority.node_registered()),
    }
}

/// The production wiring. `front_only`: the web supervisor started this front without Node
/// (`NOEVIA_FRONT_ONLY=1`). The front's own admission latch must be installed too: without it an
/// inference is not counted by the authority, and Node's latch stays the one that is asked.
pub fn production(authority: &lease::Authority, front_only: bool) -> Native {
    if front_only {
        eprintln!("[models] {SWITCH}=1: maintenance holds are latched by this server while it runs without Node and latches its own inference admission");
    } else {
        eprintln!("[models] {SWITCH}=1 changes nothing beside Node: this server was not started without Node, so maintenance holds keep asking Node's latch");
    }
    let native = over_authority(authority, move || {
        front_only && engine_admission::latch::installed().is_some()
    });
    if !native.latch.spawn_reaper() {
        eprintln!("[models] {SWITCH}=1: no runtime to end maintenance latches on time; each ends at the next call about latches");
    }
    native
}

#[cfg(test)]
#[path = "native_latch_tests.rs"]
mod tests;
