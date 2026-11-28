//! The throughput sweep's guard run by the front (council p17-1, p14-3 CONTINUE 2): the async host
//! of crates/model-manager-proxy `sweep_guard` (a port of core `server/benchmark-sweep-guard.cjs`,
//! which is a state machine without I/O). [`SweepHost`] performs the guard's effects in Node's
//! order: tokio timers for the poll and the adopt waits, the model manager's progress read, the
//! maintenance hold and its release, the chat barrier and the log lines, and feeds the answers back.
//!
//! **Off by default.** Unless both `NOEVIA_RUST_MODEL_MANAGER=rust` and [`SWITCH`]`=rust` are set,
//! nothing here runs: the front relays `POST /api/model-manager/benchmark/sweep` to core
//! (model_manager_routes.rs, `Caps::sweep_guard: false`), [`start`] returns at once, and core keeps
//! its own guard and its start-up `adopt()`. With both, the crate's flow holds the gate through
//! [`front`] (`Host::sweep_hold`/`sweep_release`/`sweep_watch`) and [`start`] adopts. Two guards on
//! one gate would both hold it, so this pairs with a core that refuses the sweep start and skips its
//! adopt under the same switch (noevia-core rust-model-manager-proxy.cjs `frontOwnsSweep`; the
//! release assembler's sweep guard pairing refuses anything else).
//!
//! The I/O is behind [`SweepIo`], so the whole flow is tested here on a scripted fake with tokio's
//! paused clock; [`FrontSweepIo`] is the front's: core routes/models.cjs's `progress` (GET
//! `{MODEL_LOADER_URL}/api/v1/benchmark/progress`, `X-Model-Loader-Token` when set, 15 s) and the
//! front's maintenance hold (model_maint `Maint::acquire`).
//!
//! Kept from Node:
//! - Each progress call and each hold is its own task; an answer is fed to the guard when it comes.
//!   The guard only ever has one call of each kind out (a watch's poll, or adopt's probe/check), so
//!   answer order across kinds decides nothing.
//! - Node unrefs its timers: a pending timer here is a tokio task that never keeps the runtime up.
//! - `adopt()` that throws (`Number(job.total)`) is `false` to the caller, as core's
//!   `sweepGuard.adopt().catch(() => false)`.
//!
//! Named differences:
//! - **A lease lost after its watch finished** is not logged. Node's `abort` listener outlives
//!   `finish`, but here the hold has been released by then and [`SweepIo::on_lost`] would read the
//!   release itself as a loss; the watcher is stopped with the release.
//! - **A timer that fired while its clear ran** (the two raced on the state lock) does nothing: each
//!   timer carries a generation, and only the current one is fed to the guard. Node's single thread
//!   cannot race them; the guard's own `timer` flags would also drop it.
//! - **Two `adopt()` calls at once**: the second resolves `false` (the guard's named difference).
//! - **[`FrontSweepIo`] has no chat barrier** (`barrier: false`, Node's `barrier = null`): the front's
//!   maintenance authority closes chat while the hold is taken; a barrier over the restart's unknown
//!   window is a CONTINUE step with track R11/R6, and [`FrontSweepIo::options`] says so.
use crate::model_maint::{Hold, HoldError, Maint};
use crate::model_manager_routes::{fetch_reply, Settings};
use futures_util::future::BoxFuture;
use js_json::JValue;
use model_manager_proxy::sweep_guard::{
    acquire_failure, Answer, Call, Effect, Failure, Guard, HoldAnswer, Options, Refusal, Settled,
    Timer, WatchId,
};
use model_manager_proxy::{Fetch, SWEEP_PAUSE_REASON};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::task::AbortHandle;

/// The front switch that hands the sweep to this host (model_manager_routes.rs `Settings::sweep`,
/// read only with `NOEVIA_RUST_MODEL_MANAGER=rust`). Unset or anything but `rust`: core keeps the
/// sweep start, its guard and its adopt, as today.
pub const SWITCH: &str = "NOEVIA_RUST_SWEEP_GUARD";
/// routes/models.cjs `progress`: the model manager's benchmark progress.
pub const PROGRESS_PATH: &str = "/api/v1/benchmark/progress";
/// routes/models.cjs `progress`: `fetchJson(..., 15000)`.
pub const PROGRESS_TIMEOUT_MS: u64 = 15_000;
/// How often [`FrontSweepIo::on_lost`] looks at the hold (a lease has no abort signal here).
pub const LOST_POLL: Duration = Duration::from_secs(1);

/// What the guard needs from the world.
pub trait SweepIo: Send + Sync + 'static {
    /// A maintenance hold that was given.
    type Held: Send + 'static;
    /// A raised chat barrier (its lift).
    type Bar: Send + 'static;
    /// `progress()`: the model manager's answer as fetchJson gives it (`{ok, status, body}`), or
    /// [`Answer::Threw`].
    fn progress(&self) -> BoxFuture<'static, Answer>;
    /// `hold(SWEEP_PAUSE_REASON, { recovery })`.
    fn hold(&self, recovery: bool) -> BoxFuture<'static, Result<Self::Held, Refusal>>;
    /// `release.signal.aborted` now.
    fn lost(&self, held: &Self::Held) -> bool;
    /// Resolves when the hold's lease is lost (`None`: it cannot be).
    fn on_lost(&self, held: &Self::Held) -> Option<BoxFuture<'static, ()>>;
    /// `release()`.
    fn release(&self, held: Self::Held) -> BoxFuture<'static, ()>;
    /// `barrier(SWEEP_PAUSE_REASON)`.
    fn barrier(&self) -> Self::Bar;
    /// The barrier's lift.
    fn lift(&self, bar: Self::Bar);
    /// `log(message)`.
    fn log(&self, line: &str);
}

/// A hold [`SweepHost::acquire`] took, for [`SweepHost::watch`] or [`SweepHost::release`].
pub struct Ticket<H> {
    held: H,
}

impl<H> std::fmt::Debug for Ticket<H> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ticket")
    }
}

struct State<I: SweepIo> {
    guard: Guard,
    /// The hold of each live watch.
    holds: HashMap<WatchId, I::Held>,
    /// The hold `adopt` was granted, until the guard says whose it is.
    adopted: Option<I::Held>,
    bar: Option<I::Bar>,
    timers: HashMap<Timer, (u64, AbortHandle)>,
    timer_generation: u64,
    lost_watchers: HashMap<WatchId, AbortHandle>,
    settled: Option<oneshot::Sender<Settled>>,
}

struct Inner<I: SweepIo> {
    io: I,
    state: Mutex<State<I>>,
}

/// One process-wide guard and the tasks that serve it.
pub struct SweepHost<I: SweepIo> {
    inner: Arc<Inner<I>>,
}

impl<I: SweepIo> Clone for SweepHost<I> {
    fn clone(&self) -> Self {
        SweepHost {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<I: SweepIo> SweepHost<I> {
    pub fn new(io: I, options: Options) -> Self {
        SweepHost {
            inner: Arc::new(Inner {
                io,
                state: Mutex::new(State {
                    guard: Guard::new(options),
                    holds: HashMap::new(),
                    adopted: None,
                    bar: None,
                    timers: HashMap::new(),
                    timer_generation: 0,
                    lost_watchers: HashMap::new(),
                    settled: None,
                }),
            }),
        }
    }

    /// `acquire()`: the hold for a sweep the client asked to start, or the client's 409/503.
    pub async fn acquire(&self) -> Result<Ticket<I::Held>, Failure> {
        self.take().await.map_err(|e| acquire_failure(&e))
    }

    /// `hold(SWEEP_PAUSE_REASON, { recovery: false })` with its refusal as thrown, for a caller that
    /// maps the refusal itself (crates/model-manager-proxy's flow does: `Host::sweep_hold`).
    pub async fn take(&self) -> Result<Ticket<I::Held>, Box<Refusal>> {
        match self.inner.io.hold(false).await {
            Ok(held) => Ok(Ticket { held }),
            Err(refusal) => Err(Box::new(refusal)),
        }
    }

    /// The release `acquire` returned, called because the model manager refused the sweep.
    pub async fn release(&self, ticket: Ticket<I::Held>) {
        self.inner.io.release(ticket.held).await;
    }

    /// `watch(release, models)`: the hold is kept until the model manager reports the sweep over,
    /// or has not confirmed it running for longer than `models` can take (noevia#3246).
    pub fn watch(&self, ticket: Ticket<I::Held>, models: usize) -> WatchId {
        let mut st = self.inner.lock();
        let lost = self.inner.io.lost(&ticket.held);
        let (id, effects) = st.guard.watch(lost, models as f64);
        self.inner.watch_lost(&mut st, id, &ticket.held);
        st.holds.insert(id, ticket.held);
        self.inner.apply(&mut st, effects);
        id
    }

    /// The watch entry's `stop()`.
    pub fn stop(&self, id: WatchId) {
        let mut st = self.inner.lock();
        let effects = st.guard.stop(id);
        self.inner.apply(&mut st, effects);
    }

    /// `active()`: a sweep is watched.
    pub fn active(&self) -> bool {
        self.inner.lock().guard.active()
    }

    /// `adopt()` at start: `true` when a sweep that outlived the restart was taken back.
    pub async fn adopt(&self) -> bool {
        let (tx, rx) = oneshot::channel();
        {
            let mut st = self.inner.lock();
            if st.guard.adopting() {
                return false;
            }
            st.settled = Some(tx);
            let effects = st.guard.adopt();
            self.inner.apply(&mut st, effects);
        }
        matches!(rx.await, Ok(Settled::Resolved(true)))
    }

    /// `cancelAdopt()` (shutdown).
    pub fn cancel_adopt(&self) {
        let mut st = self.inner.lock();
        let effects = st.guard.cancel_adopt();
        self.inner.apply(&mut st, effects);
    }
}

impl<I: SweepIo> Inner<I> {
    fn lock(&self) -> MutexGuard<'_, State<I>> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn watch_lost(self: &Arc<Self>, st: &mut State<I>, id: WatchId, held: &I::Held) {
        let Some(lost) = self.io.on_lost(held) else {
            return;
        };
        let me = Arc::clone(self);
        let task = tokio::spawn(async move {
            lost.await;
            let mut st = me.lock();
            st.lost_watchers.remove(&id);
            let effects = st.guard.lease_lost(id);
            me.apply(&mut st, effects);
        });
        st.lost_watchers.insert(id, task.abort_handle());
    }

    fn clear_timer(st: &mut State<I>, timer: Timer) {
        if let Some((_, task)) = st.timers.remove(&timer) {
            task.abort();
        }
    }

    /// Performs `effects` in order. Called with the state locked; it never waits: every call out is
    /// a task that locks the state again for its answer.
    fn apply(self: &Arc<Self>, st: &mut State<I>, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Progress(call) => self.ask_progress(call),
                Effect::Hold => self.ask_hold(),
                Effect::Barrier => {
                    if st.bar.is_none() {
                        st.bar = Some(self.io.barrier());
                    }
                }
                Effect::Lift => {
                    if let Some(bar) = st.bar.take() {
                        self.io.lift(bar);
                    }
                }
                Effect::SetTimer(timer, ms) => self.set_timer(st, timer, ms),
                Effect::ClearTimer(timer) => Self::clear_timer(st, timer),
                Effect::Release(id) => {
                    if let Some(task) = st.lost_watchers.remove(&id) {
                        task.abort();
                    }
                    if let Some(held) = st.holds.remove(&id) {
                        tokio::spawn(self.io.release(held));
                    }
                }
                Effect::ReleaseAdopted => {
                    if let Some(held) = st.adopted.take() {
                        tokio::spawn(self.io.release(held));
                    }
                }
                Effect::Adopted(id) => {
                    if let Some(held) = st.adopted.take() {
                        self.watch_lost(st, id, &held);
                        st.holds.insert(id, held);
                    }
                }
                Effect::Log(line) => self.io.log(line),
                Effect::AdoptSettled(how) => {
                    if let Some(tx) = st.settled.take() {
                        let _ = tx.send(how);
                    }
                }
            }
        }
    }

    fn set_timer(self: &Arc<Self>, st: &mut State<I>, timer: Timer, ms: u64) {
        Self::clear_timer(st, timer);
        st.timer_generation += 1;
        let generation = st.timer_generation;
        let me = Arc::clone(self);
        let task = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            let mut st = me.lock();
            if st.timers.get(&timer).map(|(g, _)| *g) != Some(generation) {
                return;
            }
            st.timers.remove(&timer);
            let effects = st.guard.timer_fired(timer);
            me.apply(&mut st, effects);
        });
        st.timers.insert(timer, (generation, task.abort_handle()));
    }

    fn ask_progress(self: &Arc<Self>, call: Call) {
        let me = Arc::clone(self);
        let asked = self.io.progress();
        tokio::spawn(async move {
            let answer = asked.await;
            let mut st = me.lock();
            let effects = st.guard.progress_answered(call, &answer);
            me.apply(&mut st, effects);
        });
    }

    fn ask_hold(self: &Arc<Self>) {
        let me = Arc::clone(self);
        let asked = self.io.hold(true);
        tokio::spawn(async move {
            let answer = asked.await;
            let mut st = me.lock();
            let effects = match answer {
                Ok(held) => {
                    let lost = me.io.lost(&held);
                    // A grant the guard did not ask for comes back as ReleaseAdopted.
                    if let Some(earlier) = st.adopted.replace(held) {
                        tokio::spawn(me.io.release(earlier));
                    }
                    st.guard.hold_answered(HoldAnswer::Granted { lost })
                }
                Err(_) => st.guard.hold_answered(HoldAnswer::Refused),
            };
            me.apply(&mut st, effects);
        });
    }
}

/// `Maint::acquire`'s refusal as the error core's `holdMaintenance` throws (what `acquire` reads):
/// the busy front authority is model-maintenance-lease.cjs's 409 (`chatActive: false`), a gate
/// refusal carries `fromGate`, an authority that does not answer is its 503
/// `maintenanceAuthorityUnavailable`.
pub fn refusal_of(e: &HoldError) -> Refusal {
    match e {
        HoldError::Busy => Refusal {
            status: JValue::Num(409.0),
            code: JValue::from("maintenance_held"),
            chat_active: JValue::Bool(false),
            ..Refusal::default()
        },
        HoldError::Gate { status, .. } => Refusal {
            status: JValue::Num(f64::from(*status)),
            from_gate: JValue::Bool(true),
            ..Refusal::default()
        },
        HoldError::NeedsGate => Refusal {
            status: JValue::Num(409.0),
            ..Refusal::default()
        },
        HoldError::NodeUnavailable => Refusal {
            status: JValue::Num(503.0),
            code: JValue::from("maintenanceAuthorityUnavailable"),
            ..Refusal::default()
        },
    }
}

/// routes/models.cjs `progress`'s request (`loaderHeaders()`: JSON content type, the token only
/// when set and not empty; trailing slashes of the address dropped).
pub fn progress_request(loader_url: &str, token: Option<&str>) -> Fetch {
    let base = loader_url.trim_end_matches('/');
    let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
    if let Some(t) = token.filter(|t| !t.is_empty()) {
        headers.push(("X-Model-Loader-Token".to_string(), t.to_string()));
    }
    Fetch {
        url: format!("{base}{PROGRESS_PATH}"),
        method: "GET".to_string(),
        headers,
        body: None,
        timeout_ms: PROGRESS_TIMEOUT_MS,
    }
}

/// fetchJson's resolved value: `{ ok, status, body }`.
fn answer_of(reply: Option<model_manager_proxy::Reply>) -> Answer {
    match reply {
        Some(r) => Answer::Value(JValue::obj([
            ("ok", JValue::Bool(r.ok)),
            ("status", JValue::Num(f64::from(r.status))),
            ("body", r.body),
        ])),
        None => Answer::Threw,
    }
}

/// The front's I/O: the model manager over HTTP, the maintenance hold of model_maint.
pub struct FrontSweepIo {
    maint: Arc<Maint>,
    settings: Settings,
}

impl FrontSweepIo {
    pub fn new(maint: Arc<Maint>, settings: Settings) -> Self {
        FrontSweepIo { maint, settings }
    }

    /// The guard's options for the front: Node's defaults, no barrier (see the module documentation).
    pub fn options() -> Options {
        Options {
            barrier: false,
            ..Options::default()
        }
    }

    /// Whether `adopt()` runs at start: core's `env.MODEL_LOADER_URL` truthy.
    pub fn adopts(&self) -> bool {
        self.settings
            .loader_url
            .as_deref()
            .is_some_and(|u| !u.is_empty())
    }
}

impl SweepIo for FrontSweepIo {
    type Held = Hold;
    type Bar = ();

    fn progress(&self) -> BoxFuture<'static, Answer> {
        let url = self.settings.loader_url.clone().unwrap_or_default();
        let request = progress_request(&url, self.settings.loader_token.as_deref());
        Box::pin(async move { answer_of(fetch_reply(&request).await) })
    }

    fn hold(&self, _recovery: bool) -> BoxFuture<'static, Result<Hold, Refusal>> {
        // `recovery` is the front authority's recovery grant in core; the front's adopt takes a plain
        // hold for now (CONTINUE: decide with track R11/R6 before the switch is read).
        let maint = Arc::clone(&self.maint);
        Box::pin(async move {
            maint
                .acquire(SWEEP_PAUSE_REASON, Duration::MAX, false)
                .await
                .map_err(|e| refusal_of(&e))
        })
    }

    fn lost(&self, held: &Hold) -> bool {
        !held.excluded()
    }

    fn on_lost(&self, held: &Hold) -> Option<BoxFuture<'static, ()>> {
        let fence = held.write_fence();
        Some(Box::pin(async move {
            while fence() {
                tokio::time::sleep(LOST_POLL).await;
            }
        }))
    }

    fn release(&self, held: Hold) -> BoxFuture<'static, ()> {
        Box::pin(held.release())
    }

    fn barrier(&self) {}

    fn lift(&self, _bar: ()) {}

    fn log(&self, line: &str) {
        // core's `log: message => console.log(message)`.
        println!("{line}");
    }
}

/// One guard per maintenance authority (core keeps one per process, and a process has one
/// authority; tests that build several apps get one guard each, never another app's).
type Fronts = Vec<(Arc<Maint>, SweepHost<FrontSweepIo>)>;
static FRONTS: Mutex<Fronts> = Mutex::new(Vec::new());

fn fronts() -> MutexGuard<'static, Fronts> {
    FRONTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The guard that holds `maint`'s gate, made on first use from the model manager settings (which
/// do not change while the process runs).
fn front_of(maint: &Arc<Maint>, settings: &Settings) -> SweepHost<FrontSweepIo> {
    let mut all = fronts();
    if let Some((_, host)) = all.iter().find(|(m, _)| Arc::ptr_eq(m, maint)) {
        return host.clone();
    }
    let host = SweepHost::new(
        FrontSweepIo::new(Arc::clone(maint), settings.clone()),
        FrontSweepIo::options(),
    );
    all.push((Arc::clone(maint), host.clone()));
    host
}

/// The app's one guard. Only reached with both switches set.
pub fn front(app: &crate::App) -> SweepHost<FrontSweepIo> {
    front_of(&app.config.maint, &app.config.model_manager)
}

/// At start (main.rs): routes/models.cjs `sweepAdopted`, only when this front keeps the sweep
/// (both switches, a llama.cpp deployment: core's guard exists only with its manager's hold) and
/// `MODEL_LOADER_URL` is set. Unset switches: nothing at all happens.
pub fn start(app: &crate::App) {
    let settings = &app.config.model_manager;
    let llama = app.config.maint.kind == server_stats::Kind::LlamaCpp;
    if !(settings.sweep && llama) {
        return;
    }
    let guard = front(app);
    if !guard.inner.io.adopts() {
        return;
    }
    tokio::spawn(async move {
        let _ = guard.adopt().await;
    });
}

/// At shutdown (main.rs, after the stop signal): routes/models.cjs `cancelSweepAdopt`, so an adopt
/// still waiting for the loader's progress ends (`false`) and takes no hold while the front drains its
/// requests. Core exposes it but only its tests call it (its adopt dies with the process); the front
/// keeps running tasks through its drain, so it ends the wait itself. Only a guard that was made
/// (both switches, [`start`] or a sweep request) is touched; unset switches: nothing at all
/// happens. A watched sweep is left as Node leaves it: its hold goes with the process.
pub fn stop() {
    let made: Vec<SweepHost<FrontSweepIo>> = fronts().iter().map(|(_, h)| h.clone()).collect();
    for guard in made {
        guard.cancel_adopt();
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use model_manager_proxy::sweep_guard::{
        LOG_ADOPTED, LOG_AUTHORITY_DOWN, LOG_FINISHED_WHILE_PAUSED, LOG_LEASE_LOST,
    };
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU32, Ordering};
    use tokio::sync::Notify;

    /// What the fake saw, in order.
    #[derive(Debug, Clone, PartialEq)]
    enum Seen {
        Progress,
        Hold(bool),
        Release(u32),
        Barrier,
        Lift,
        Log(String),
    }

    #[derive(Default)]
    struct Script {
        progress: VecDeque<Answer>,
        holds: VecDeque<Result<(), Refusal>>,
        seen: Vec<Seen>,
    }

    struct FakeHeld {
        n: u32,
        lost: Arc<Notify>,
        lost_now: bool,
    }

    #[derive(Clone, Default)]
    struct Fake {
        script: Arc<Mutex<Script>>,
        next: Arc<AtomicU32>,
        lose: Arc<Notify>,
        lost_now: Arc<std::sync::atomic::AtomicBool>,
    }

    impl Fake {
        fn progress(&self, answers: impl IntoIterator<Item = Answer>) {
            self.script.lock().unwrap().progress.extend(answers);
        }
        fn holds(&self, answers: impl IntoIterator<Item = Result<(), Refusal>>) {
            self.script.lock().unwrap().holds.extend(answers);
        }
        fn seen(&self) -> Vec<Seen> {
            self.script.lock().unwrap().seen.clone()
        }
        fn see(&self, s: Seen) {
            self.script.lock().unwrap().seen.push(s);
        }
    }

    impl SweepIo for Fake {
        type Held = FakeHeld;
        type Bar = ();

        fn progress(&self) -> BoxFuture<'static, Answer> {
            self.see(Seen::Progress);
            // An empty script is an outage.
            let a = self.script.lock().unwrap().progress.pop_front();
            Box::pin(async move { a.unwrap_or(Answer::Threw) })
        }
        fn hold(&self, recovery: bool) -> BoxFuture<'static, Result<FakeHeld, Refusal>> {
            self.see(Seen::Hold(recovery));
            let a = self
                .script
                .lock()
                .unwrap()
                .holds
                .pop_front()
                .unwrap_or(Err(Refusal::default()));
            let n = self.next.fetch_add(1, Ordering::SeqCst) + 1;
            let lost = Arc::clone(&self.lose);
            let lost_now = self.lost_now.load(Ordering::SeqCst);
            Box::pin(async move { a.map(|()| FakeHeld { n, lost, lost_now }) })
        }
        fn lost(&self, held: &FakeHeld) -> bool {
            held.lost_now
        }
        fn on_lost(&self, held: &FakeHeld) -> Option<BoxFuture<'static, ()>> {
            let n = Arc::clone(&held.lost);
            Some(Box::pin(async move { n.notified().await }))
        }
        fn release(&self, held: FakeHeld) -> BoxFuture<'static, ()> {
            self.see(Seen::Release(held.n));
            Box::pin(async {})
        }
        fn barrier(&self) {
            self.see(Seen::Barrier);
        }
        fn lift(&self, _bar: ()) {
            self.see(Seen::Lift);
        }
        fn log(&self, line: &str) {
            self.see(Seen::Log(line.to_string()));
        }
    }

    fn job(active: bool, unit: &str) -> Answer {
        Answer::Value(JValue::obj([
            ("ok", JValue::Bool(true)),
            ("status", JValue::Num(200.0)),
            (
                "body",
                JValue::obj([(
                    "job",
                    JValue::obj([
                        ("active", JValue::Bool(active)),
                        ("unit", JValue::from(unit)),
                        ("total", JValue::Num(2.0)),
                    ]),
                )]),
            ),
        ]))
    }

    fn no_job() -> Answer {
        Answer::Value(JValue::obj([
            ("ok", JValue::Bool(true)),
            ("status", JValue::Num(200.0)),
            ("body", JValue::obj([("job", JValue::Null)])),
        ]))
    }

    /// Lets every ready task run (the paused clock does not move).
    async fn settle() {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    }

    /// Moves the paused clock after every ready task ran: a timer task spawned just before must
    /// have made its sleep first, or its deadline would count from the moved clock.
    async fn advance(ms: u64) {
        settle().await;
        tokio::time::advance(Duration::from_millis(ms)).await;
        settle().await;
    }

    fn host(fake: &Fake, barrier: bool) -> SweepHost<Fake> {
        SweepHost::new(
            fake.clone(),
            Options {
                barrier,
                ..Options::default()
            },
        )
    }

    #[tokio::test(start_paused = true)]
    async fn a_watched_sweep_is_released_only_on_a_terminal_answer() {
        let fake = Fake::default();
        fake.holds([Ok(())]);
        // Outage, no job, a running job, then over.
        fake.progress([
            Answer::Threw,
            no_job(),
            job(true, "models"),
            job(false, "models"),
        ]);
        let h = host(&fake, true);
        let t = h.acquire().await.expect("held");
        let id = h.watch(t, 1);
        assert!(h.active());
        for _ in 0..3 {
            advance(5000).await;
            assert!(h.active(), "{:?}", fake.seen());
        }
        advance(5000).await;
        assert!(!h.active());
        assert_eq!(
            fake.seen(),
            vec![
                Seen::Hold(false),
                Seen::Progress,
                Seen::Progress,
                Seen::Progress,
                Seen::Progress,
                Seen::Release(1),
            ]
        );
        // Nothing more is asked after the release.
        advance(60_000).await;
        assert_eq!(fake.seen().len(), 6);
        let _ = id;
    }

    #[tokio::test(start_paused = true)]
    async fn the_poll_waits_its_interval() {
        let fake = Fake::default();
        fake.holds([Ok(())]);
        let h = host(&fake, true);
        let t = h.acquire().await.expect("held");
        h.watch(t, 1);
        advance(4999).await;
        assert_eq!(fake.seen(), vec![Seen::Hold(false)]);
        advance(1).await;
        assert_eq!(fake.seen(), vec![Seen::Hold(false), Seen::Progress]);
    }

    #[tokio::test(start_paused = true)]
    async fn stop_releases_and_clears_the_poll() {
        let fake = Fake::default();
        fake.holds([Ok(())]);
        let h = host(&fake, true);
        let t = h.acquire().await.expect("held");
        let id = h.watch(t, 1);
        h.stop(id);
        settle().await;
        assert!(!h.active());
        advance(20_000).await;
        assert_eq!(fake.seen(), vec![Seen::Hold(false), Seen::Release(1)]);
        // A second stop is nothing.
        h.stop(id);
        settle().await;
        assert_eq!(fake.seen().len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_start_maps_as_acquire_does() {
        let fake = Fake::default();
        fake.holds([
            Err(refusal_of(&HoldError::NodeUnavailable)),
            Err(refusal_of(&HoldError::Busy)),
            Err(refusal_of(&HoldError::Gate {
                status: 409,
                message: String::new(),
            })),
        ]);
        let h = host(&fake, true);
        let f = h.acquire().await.expect_err("refused");
        assert_eq!((f.status, f.unavailable, f.waitable), (503, true, true));
        assert_eq!(f.code, Some("maintenanceAuthorityUnavailable"));
        let f = h.acquire().await.expect_err("refused");
        assert_eq!((f.status, f.unavailable, f.waitable), (409, false, false));
        let f = h.acquire().await.expect_err("refused");
        assert_eq!((f.status, f.waitable), (409, true));
        assert!(!h.active());
    }

    #[tokio::test(start_paused = true)]
    async fn release_gives_the_hold_back() {
        let fake = Fake::default();
        fake.holds([Ok(())]);
        let h = host(&fake, true);
        let t = h.acquire().await.expect("held");
        h.release(t).await;
        assert_eq!(fake.seen(), vec![Seen::Hold(false), Seen::Release(1)]);
        assert!(!h.active());
    }

    #[tokio::test(start_paused = true)]
    async fn a_lost_lease_is_logged_once_and_the_hold_kept() {
        let fake = Fake::default();
        fake.holds([Ok(())]);
        let h = host(&fake, true);
        let t = h.acquire().await.expect("held");
        h.watch(t, 1);
        settle().await;
        fake.lose.notify_waiters();
        settle().await;
        fake.lose.notify_waiters();
        settle().await;
        assert!(h.active());
        assert_eq!(
            fake.seen(),
            vec![Seen::Hold(false), Seen::Log(LOG_LEASE_LOST.into())]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_hold_lost_before_the_watch_is_logged_at_once() {
        let fake = Fake::default();
        fake.holds([Ok(())]);
        fake.lost_now.store(true, Ordering::SeqCst);
        let h = host(&fake, true);
        let t = h.acquire().await.expect("held");
        h.watch(t, 1);
        settle().await;
        fake.lose.notify_waiters();
        settle().await;
        assert_eq!(
            fake.seen(),
            vec![Seen::Hold(false), Seen::Log(LOG_LEASE_LOST.into())]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_loss_after_the_release_is_not_logged() {
        let fake = Fake::default();
        fake.holds([Ok(())]);
        let h = host(&fake, true);
        let t = h.acquire().await.expect("held");
        let id = h.watch(t, 1);
        h.stop(id);
        settle().await;
        fake.lose.notify_waiters();
        settle().await;
        assert_eq!(fake.seen(), vec![Seen::Hold(false), Seen::Release(1)]);
    }

    #[tokio::test(start_paused = true)]
    async fn adopt_with_nothing_running_lifts_and_says_false() {
        let fake = Fake::default();
        fake.progress([no_job()]);
        let h = host(&fake, true);
        assert!(!h.adopt().await);
        assert_eq!(fake.seen(), vec![Seen::Barrier, Seen::Progress, Seen::Lift]);
        assert!(!h.active());
    }

    #[tokio::test(start_paused = true)]
    async fn adopt_ignores_a_job_that_is_not_a_sweep() {
        let fake = Fake::default();
        fake.progress([job(true, "runs")]);
        let h = host(&fake, true);
        assert!(!h.adopt().await);
        assert_eq!(fake.seen(), vec![Seen::Barrier, Seen::Progress, Seen::Lift]);
    }

    #[tokio::test(start_paused = true)]
    async fn adopt_takes_a_running_sweep_back_and_watches_it() {
        let fake = Fake::default();
        // Probe: running. Then the watch: running, over.
        fake.progress([
            job(true, "models"),
            job(true, "models"),
            job(false, "models"),
        ]);
        fake.holds([Ok(())]);
        let h = host(&fake, true);
        let adopted = tokio::spawn({
            let h = h.clone();
            async move { h.adopt().await }
        });
        settle().await;
        assert!(adopted.await.expect("joined"));
        assert!(h.active());
        assert_eq!(
            fake.seen(),
            vec![
                Seen::Barrier,
                Seen::Progress,
                Seen::Hold(true),
                Seen::Lift,
                Seen::Log(LOG_ADOPTED.into()),
            ]
        );
        advance(5000).await;
        assert!(h.active());
        advance(5000).await;
        assert!(!h.active());
        assert_eq!(fake.seen().last(), Some(&Seen::Release(1)));
    }

    #[tokio::test(start_paused = true)]
    async fn adopt_waits_out_an_unknown_answer_doubling_its_wait() {
        let fake = Fake::default();
        // Two outages, then nothing running.
        fake.progress([Answer::Threw, Answer::Threw, no_job()]);
        let h = host(&fake, true);
        let adopted = tokio::spawn({
            let h = h.clone();
            async move { h.adopt().await }
        });
        settle().await;
        assert_eq!(fake.seen(), vec![Seen::Barrier, Seen::Progress]);
        // The waits are adoptRetryMs, then doubled.
        advance(1999).await;
        assert_eq!(fake.seen().len(), 2);
        advance(1).await;
        assert_eq!(fake.seen().len(), 3);
        advance(3999).await;
        assert_eq!(fake.seen().len(), 3);
        advance(1).await;
        assert!(!adopted.await.expect("joined"));
        assert_eq!(fake.seen().last(), Some(&Seen::Lift));
    }

    #[tokio::test(start_paused = true)]
    async fn adopt_with_a_refused_hold_checks_until_the_sweep_ends() {
        let fake = Fake::default();
        // Probe: running; hold refused; check: still running; hold refused; check: over.
        fake.progress([
            job(true, "models"),
            job(true, "models"),
            job(false, "models"),
        ]);
        fake.holds([Err(Refusal::default()), Err(Refusal::default())]);
        let h = host(&fake, false);
        let adopted = tokio::spawn({
            let h = h.clone();
            async move { h.adopt().await }
        });
        settle().await;
        // Without the barrier option a refusal raises none and logs nothing.
        assert_eq!(
            fake.seen(),
            vec![Seen::Progress, Seen::Hold(true), Seen::Progress,]
        );
        advance(2000).await;
        advance(4000).await;
        assert!(!adopted.await.expect("joined"));
        let seen = fake.seen();
        assert_eq!(
            seen.last(),
            Some(&Seen::Log(LOG_FINISHED_WHILE_PAUSED.into()))
        );
        assert!(!seen.contains(&Seen::Log(LOG_AUTHORITY_DOWN.into())));
        assert!(!h.active());
    }

    #[tokio::test(start_paused = true)]
    async fn adopt_with_a_barrier_logs_the_authority_down_once() {
        let fake = Fake::default();
        fake.progress([
            job(true, "models"),
            Answer::Threw,
            Answer::Threw,
            job(false, "models"),
        ]);
        fake.holds([
            Err(Refusal::default()),
            Err(Refusal::default()),
            Err(Refusal::default()),
        ]);
        let h = host(&fake, true);
        let adopted = tokio::spawn({
            let h = h.clone();
            async move { h.adopt().await }
        });
        settle().await;
        // The probe's answer lifts nothing (the barrier stays up while the hold is refused).
        for ms in [2000, 4000, 8000] {
            advance(ms).await;
        }
        assert!(!adopted.await.expect("joined"));
        let logs: Vec<_> = fake
            .seen()
            .into_iter()
            .filter(|s| matches!(s, Seen::Log(_)))
            .collect();
        assert_eq!(
            logs,
            vec![Seen::Log(LOG_FINISHED_WHILE_PAUSED.into())],
            "the barrier was already up, so no authority-down line"
        );
        let seen = fake.seen();
        assert_eq!(seen.iter().filter(|s| **s == Seen::Barrier).count(), 1);
        assert_eq!(seen.iter().filter(|s| **s == Seen::Lift).count(), 1);
    }

    fn maint() -> Arc<Maint> {
        let env = [
            ("MODEL_MANAGER_KIND", "llamacpp"),
            ("MODEL_MANAGER_BASE_URL", "http://127.0.0.1:9/v1"),
            ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9"),
            (
                "NOEVIA_PROJECT_STORE_TOKEN",
                "synthetic-store-token-0123456789abcdef",
            ),
        ];
        let get = |k: &str| {
            env.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_string())
        };
        let engine = Arc::new(server_stats::Engine::from_lookup(&get).expect("engine"));
        let sizing = Arc::new(crate::model_sizing::Sizing::from_lookup(
            engine.kind(),
            Arc::clone(&engine),
            &get,
        ));
        Arc::new(Maint::from_lookup(engine.kind(), &engine, sizing, &get).expect("maint"))
    }

    /// The guards made so far for `maint` (0 or 1).
    fn made_for(maint: &Arc<Maint>) -> usize {
        fronts()
            .iter()
            .filter(|(m, _)| Arc::ptr_eq(m, maint))
            .count()
    }

    #[tokio::test(start_paused = true)]
    async fn stop_makes_no_guard() {
        // Unset switches: no request and no start made this authority's guard, and shutdown makes
        // none (it only ends the adopt of guards that exist).
        let m = maint();
        stop();
        assert_eq!(made_for(&m), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn each_authority_has_its_own_guard_and_keeps_it() {
        // noevia#2830 item 5: a second app in one process (tests) never gets the first app's guard.
        let (a, b) = (maint(), maint());
        let settings = Settings::default();
        let first = front_of(&a, &settings);
        let again = front_of(&a, &settings);
        let other = front_of(&b, &settings);
        assert!(Arc::ptr_eq(&first.inner, &again.inner));
        assert!(!Arc::ptr_eq(&first.inner, &other.inner));
        assert_eq!((made_for(&a), made_for(&b)), (1, 1));
        // Shutdown ends every made guard's adopt for good (Node's cancelAdopt): a later adopt is
        // false at once and asks nothing.
        stop();
        assert!(!first.adopt().await);
        assert!(!other.adopt().await);
    }

    #[tokio::test(start_paused = true)]
    async fn cancel_adopt_ends_a_waiting_adopt_with_false() {
        let fake = Fake::default();
        fake.progress([Answer::Threw]);
        let h = host(&fake, true);
        let adopted = tokio::spawn({
            let h = h.clone();
            async move { h.adopt().await }
        });
        settle().await;
        // The probe threw; adopt now waits 2000 before the next.
        h.cancel_adopt();
        assert!(!adopted.await.expect("joined"));
        advance(60_000).await;
        // No probe after the cancel, and the barrier stays (Node's cancelAdopt).
        let seen = fake.seen();
        assert!(!seen.contains(&Seen::Lift));
        let probes = seen.iter().filter(|s| **s == Seen::Progress).count();
        assert_eq!(probes, 1);
        // Cancelled for good: a later adopt is false at once.
        assert!(!h.adopt().await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_second_adopt_while_one_runs_is_false() {
        let fake = Fake::default();
        let h = host(&fake, true);
        let first = tokio::spawn({
            let h = h.clone();
            async move { h.adopt().await }
        });
        settle().await;
        assert!(!h.adopt().await);
        fake.progress([no_job()]);
        advance(0).await;
        advance(2000).await;
        assert!(!first.await.expect("joined"));
    }

    #[tokio::test(start_paused = true)]
    async fn adopt_beside_a_live_watch_is_false() {
        let fake = Fake::default();
        // The probe sees a sweep; meanwhile the client starts one: the guard's watching wins.
        fake.progress([job(true, "models")]);
        fake.holds([Ok(()), Ok(())]);
        let h = host(&fake, true);
        let t = h.acquire().await.expect("held");
        h.watch(t, 1);
        assert!(!h.adopt().await);
        let seen = fake.seen();
        assert_eq!(
            seen,
            vec![Seen::Hold(false), Seen::Barrier, Seen::Progress, Seen::Lift]
        );
        assert!(h.active());
    }

    #[test]
    fn the_progress_request_is_cores() {
        let f = progress_request("http://mm:8080//", Some("t0k"));
        assert_eq!(f.url, "http://mm:8080/api/v1/benchmark/progress");
        assert_eq!(f.method, "GET");
        assert_eq!(f.timeout_ms, 15_000);
        assert_eq!(f.body, None);
        assert_eq!(
            f.headers,
            vec![
                ("Content-Type".to_string(), "application/json".to_string()),
                ("X-Model-Loader-Token".to_string(), "t0k".to_string()),
            ]
        );
        let f = progress_request("http://mm:8080", Some(""));
        assert_eq!(f.headers.len(), 1);
        let f = progress_request("http://mm:8080", None);
        assert_eq!(f.headers.len(), 1);
    }

    #[test]
    fn fetch_answers_are_fetch_json_values() {
        assert_eq!(answer_of(None), Answer::Threw);
        let Answer::Value(v) = answer_of(Some(model_manager_proxy::Reply {
            ok: true,
            status: 200,
            body: JValue::obj([("job", JValue::Null)]),
        })) else {
            unreachable!("a value");
        };
        assert!(v.get("ok").truthy());
        assert_eq!(v.get("status").as_num(), Some(200.0));
        assert!(v.get("body").is_object());
    }

    #[test]
    fn hold_refusals_read_as_core_throws_them() {
        let r = refusal_of(&HoldError::Busy);
        let f = acquire_failure(&r);
        assert_eq!((f.status, f.waitable, f.unavailable), (409, false, false));
        let f = acquire_failure(&refusal_of(&HoldError::NeedsGate));
        assert_eq!((f.status, f.waitable), (409, false));
        let f = acquire_failure(&refusal_of(&HoldError::Gate {
            status: 502,
            message: "x".into(),
        }));
        assert_eq!((f.status, f.waitable), (409, true));
        let f = acquire_failure(&refusal_of(&HoldError::NodeUnavailable));
        assert_eq!((f.status, f.unavailable), (503, true));
    }

    #[test]
    fn the_front_runs_without_a_barrier() {
        assert!(!FrontSweepIo::options().barrier);
        assert_eq!(FrontSweepIo::options().poll_ms, 5000);
    }
}
