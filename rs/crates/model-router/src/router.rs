//! The one-model-at-a-time scheduler.
//!
//! Every request takes a ticket. A request for the loaded model is admitted at once unless an
//! older request waits for a different model (then it queues behind it, so a busy model cannot
//! starve the others), or it was already queued when its model finished loading (that batch is
//! served together). The oldest request for another model starts a swap once nothing is in
//! flight. A swap runs in its own task, so a client that disconnects mid-swap cannot leave it half
//! done: drain, stop (verified), start, health. A failed swap fails every request that was queued
//! for that model when it failed, instead of each retrying the whole start.

use crate::backend::{remove_containers, round2, Backend, StartError, StopReport};
use crate::config::Config;
use crate::events::Events;
use crate::gpu_lock::{self, GpuLock};
use crate::procs::{self, Orphan, StuckGroup};
use nix::sys::signal::{killpg, Signal};
use nix::unistd::Pid;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{watch, Notify, OnceCell};
use tokio::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Model(usize),
    Unload,
}

#[derive(Debug, Clone)]
struct Failure {
    target: Target,
    /// Tickets below this were queued when the swap failed: they share its error.
    before: u64,
    error: String,
}

struct State {
    /// The running backend; taken by a swap task while it stops it.
    active: Option<Backend>,
    /// The model that is loaded and healthy.
    loaded: Option<usize>,
    /// The target of the swap in progress (`Some(None)`: an unload).
    swapping: Option<Option<usize>>,
    inflight: usize,
    waiters: BTreeMap<u64, Target>,
    next_ticket: u64,
    /// Tickets below this were queued when the loaded model became ready.
    batch_before: u64,
    last_used: Instant,
    failure: Option<Failure>,
    /// Containers a stop could not remove, and process groups that outlived SIGKILL: no backend
    /// starts until they are gone. A group is identified by its members' start times, so a
    /// reused pgid does not keep it stuck (noevia#2447).
    stuck: Vec<String>,
    stuck_groups: Vec<StuckGroup>,
    lock: Option<GpuLock>,
    shutting_down: bool,
    swaps: u64,
}

struct Inner {
    config: Config,
    state: Mutex<State>,
    notify: Notify,
    client: reqwest::Client,
    events: Events,
    shutdown: watch::Sender<bool>,
    /// Set once the backends a SIGKILLed predecessor left running have been dealt with.
    reaped: OnceCell<()>,
    /// The record's lock ([`procs::lock_state`]), held while this router lives.
    _state_lock: std::fs::File,
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[derive(Clone)]
pub struct Router {
    inner: Arc<Inner>,
}

/// Why a request could not be given a backend.
#[derive(Debug, Clone, PartialEq)]
pub enum AcquireError {
    Failed(String),
    ShuttingDown,
}

impl std::fmt::Display for AcquireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AcquireError::Failed(e) => f.write_str(e),
            AcquireError::ShuttingDown => f.write_str("router is shutting down"),
        }
    }
}

/// A request's hold on the loaded backend: while any lease lives, no swap or unload starts.
pub struct Lease {
    inner: Arc<Inner>,
    model: crate::config::Model,
}

impl Lease {
    pub fn model(&self) -> &crate::config::Model {
        &self.model
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut s = self.inner.state();
        s.inflight = s.inflight.saturating_sub(1);
        s.last_used = Instant::now();
        drop(s);
        self.inner.notify.notify_waiters();
    }
}

/// Removes a queued ticket when its request goes away (client disconnect included).
struct Ticket {
    inner: Arc<Inner>,
    id: u64,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let removed = self.inner.state().waiters.remove(&self.id).is_some();
        if removed {
            self.inner.notify.notify_waiters();
        }
    }
}

impl Router {
    pub fn new(config: Config) -> std::io::Result<Router> {
        std::fs::create_dir_all(&config.logdir)?;
        let state_lock = procs::lock_state(&config.logdir)?;
        let events = Events::open(&config.logdir)?;
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(config.upstream_read_timeout)
            .build()
            .map_err(std::io::Error::other)?;
        let (shutdown, _) = watch::channel(false);
        let state = State {
            active: None,
            loaded: None,
            swapping: None,
            inflight: 0,
            waiters: BTreeMap::new(),
            next_ticket: 0,
            batch_before: 0,
            last_used: Instant::now(),
            failure: None,
            stuck: Vec::new(),
            stuck_groups: Vec::new(),
            lock: None,
            shutting_down: false,
            swaps: 0,
        };
        Ok(Router {
            inner: Arc::new(Inner {
                config,
                state: Mutex::new(state),
                notify: Notify::new(),
                client,
                events,
                shutdown,
                reaped: OnceCell::new(),
                _state_lock: state_lock,
            }),
        })
    }

    pub fn config(&self) -> &Config {
        &self.inner.config
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.inner.client
    }

    pub fn loaded_name(&self) -> Option<String> {
        let s = self.inner.state();
        s.loaded
            .and_then(|i| self.inner.config.models.get(i))
            .map(|m| m.name.clone())
    }

    /// Wait until model `index` is loaded and healthy; the lease counts the caller as in flight.
    pub async fn acquire(&self, index: usize) -> Result<Lease, AcquireError> {
        let model = self
            .inner
            .config
            .models
            .get(index)
            .cloned()
            .ok_or_else(|| AcquireError::Failed("no such model".into()))?;
        self.wait_turn(Target::Model(index)).await.map(|_| Lease {
            inner: self.inner.clone(),
            model,
        })
    }

    /// Unload whatever is loaded once in-flight requests finish. Returns the unloaded model's name.
    pub async fn unload(&self) -> Result<Option<String>, AcquireError> {
        self.wait_turn(Target::Unload).await
    }

    async fn wait_turn(&self, target: Target) -> Result<Option<String>, AcquireError> {
        let inner = &self.inner;
        let id = {
            let mut s = inner.state();
            if s.shutting_down {
                return Err(AcquireError::ShuttingDown);
            }
            let id = s.next_ticket;
            s.next_ticket += 1;
            s.waiters.insert(id, target);
            id
        };
        let _ticket = Ticket {
            inner: inner.clone(),
            id,
        };
        let mut unloading: Option<Option<String>> = None;
        loop {
            let notified = inner.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut s = inner.state();
                if s.shutting_down {
                    return Err(AcquireError::ShuttingDown);
                }
                if let Some(f) = &s.failure {
                    if f.target == target && id < f.before {
                        return Err(AcquireError::Failed(f.error.clone()));
                    }
                }
                if s.swapping.is_none() {
                    if let Some(done) = unloading.take() {
                        return Ok(done);
                    }
                    // A backend that died while loaded is cleaned up by the next swap.
                    if s.loaded.is_some() {
                        if let Some(status) = s.active.as_mut().and_then(Backend::exited) {
                            let name = s
                                .loaded
                                .and_then(|i| inner.config.models.get(i))
                                .map(|m| m.name.clone());
                            s.loaded = None;
                            inner
                                .events
                                .emit("died", obj(json!({"model": name, "status": status})));
                        }
                    }
                    let loaded = s.loaded;
                    let wants_other = |t: &Target| match t {
                        Target::Model(i) => Some(*i) != loaded,
                        Target::Unload => {
                            loaded.is_some()
                                || s.active.is_some()
                                || !s.stuck.is_empty()
                                || !s.stuck_groups.is_empty()
                        }
                    };
                    let oldest_other = s
                        .waiters
                        .iter()
                        .find(|(_, t)| wants_other(t))
                        .map(|(k, _)| *k);
                    match target {
                        Target::Model(m) if loaded == Some(m) => {
                            if id < s.batch_before || oldest_other.is_none_or(|o| o > id) {
                                s.waiters.remove(&id);
                                s.inflight += 1;
                                return Ok(None);
                            }
                        }
                        Target::Unload if !wants_other(&target) => return Ok(None),
                        _ => {
                            // Requests the loaded model may still serve (its batch, or older
                            // than this one) go first; they are about to be admitted.
                            let admissible = loaded.is_some_and(|l| {
                                s.waiters.iter().any(|(k, t)| {
                                    *t == Target::Model(l) && (*k < s.batch_before || *k < id)
                                })
                            });
                            if s.inflight == 0 && oldest_other == Some(id) && !admissible {
                                let to = match target {
                                    Target::Model(m) => Some(m),
                                    Target::Unload => None,
                                };
                                if to.is_none() {
                                    let name = loaded
                                        .and_then(|i| inner.config.models.get(i))
                                        .map(|m| m.name.clone());
                                    unloading = Some(name);
                                }
                                s.swapping = Some(to);
                                drop(s);
                                let router = self.clone();
                                let reason = if to.is_some() { "request" } else { "unload" };
                                tokio::spawn(async move { router.swap(to, reason).await });
                            }
                        }
                    }
                }
            }
            notified.await;
        }
    }

    /// Stop the backends a previous router run recorded and left running (it was SIGKILLed:
    /// noevia#2444). Only a group whose leader still runs with the recorded start time is
    /// signalled; one whose leader is gone but which still has members is kept as stuck, never
    /// killed. Runs once; every later call waits for that run.
    pub async fn reap_orphans(&self) {
        self.inner
            .reaped
            .get_or_init(|| async {
                let stuck = self.reap_recorded().await;
                let mut s = self.inner.state();
                for g in stuck {
                    if !s.stuck_groups.iter().any(|x| x.pgid == g.pgid) {
                        s.stuck_groups.push(g);
                    }
                }
            })
            .await;
    }

    async fn reap_recorded(&self) -> Vec<StuckGroup> {
        let cfg = &self.inner.config;
        let owned = procs::load(&cfg.logdir);
        if owned.is_empty() {
            return Vec::new();
        }
        let mut stuck = Vec::new();
        let mut seen = Vec::new();
        for entry in owned {
            let outcome = match procs::classify(&entry) {
                Orphan::Ours => {
                    let grace = cfg
                        .resolve(&entry.model)
                        .map_or(Duration::from_secs(10), |m| m.stop_timeout);
                    match stop_orphan(StuckGroup::snapshot(entry.pgid), grace).await {
                        None => "stopped",
                        Some(g) => {
                            stuck.push(g);
                            "stuck"
                        }
                    }
                }
                Orphan::Unverified(g) => {
                    stuck.push(g);
                    "unverified"
                }
                Orphan::Gone => "gone",
            };
            if outcome == "stopped" || outcome == "gone" {
                procs::forget(&cfg.logdir, entry.pgid);
            }
            seen.push(json!({"model": entry.model, "pgid": entry.pgid, "outcome": outcome}));
        }
        self.inner
            .events
            .emit("reaped", obj(json!({"backends": seen})));
        stuck
    }

    /// Run one swap to `to` (`None`: unload). The caller has set `swapping`.
    async fn swap(&self, to: Option<usize>, reason: &str) {
        self.reap_orphans().await;
        let inner = &self.inner;
        let cfg = &inner.config;
        let t0 = Instant::now();
        let (prev, from) = {
            let mut s = inner.state();
            let from = s.loaded.or_else(|| {
                s.active
                    .as_ref()
                    .and_then(|b| cfg.names.get(&b.model.name).copied())
            });
            s.loaded = None;
            s.swaps += 1;
            (s.active.take(), from)
        };
        let name = |i: Option<usize>| i.and_then(|i| cfg.models.get(i)).map(|m| m.name.clone());
        let mut rec = obj(json!({"from": name(from), "to": name(to), "reason": reason}));
        let (mut stuck, mut groups) = {
            let mut s = inner.state();
            (
                std::mem::take(&mut s.stuck),
                std::mem::take(&mut s.stuck_groups),
            )
        };
        if let Some(prev) = prev {
            let report = prev.stop(&cfg.docker).await;
            put_stop(&mut rec, "stop", &report);
            stuck.extend(report.containers_left);
            groups.extend(report.group_left);
        }
        let outcome = self.start(to, &mut stuck, &mut groups, &mut rec, t0).await;
        rec.insert("total_s".into(), json!(round2(t0.elapsed())));
        let mut s = inner.state();
        s.stuck = stuck;
        s.stuck_groups = groups;
        match outcome {
            Ok(Some(backend)) => {
                s.active = Some(backend);
                s.loaded = to;
                s.batch_before = s.next_ticket;
                s.last_used = Instant::now();
                s.failure = None;
            }
            Ok(None) => {}
            Err(error) => {
                rec.insert("error".into(), json!(error));
                let target = match to {
                    Some(m) => Target::Model(m),
                    None => Target::Unload,
                };
                s.failure = Some(Failure {
                    target,
                    before: s.next_ticket,
                    error,
                });
            }
        }
        if s.active.is_none() && s.stuck.is_empty() && s.stuck_groups.is_empty() {
            s.lock = None; // nothing of ours can be on the GPU any more
        }
        rec.insert("stuck_containers".into(), json!(s.stuck));
        rec.insert("stuck_process_groups".into(), json!(pgids(&s.stuck_groups)));
        s.swapping = None;
        drop(s);
        inner.events.emit("swap", rec);
        inner.notify.notify_waiters();
    }

    /// The start half of a swap: refuse while containers are stuck, verify the target's own
    /// containers are absent, take the GPU lock, spawn and wait for health.
    async fn start(
        &self,
        to: Option<usize>,
        stuck: &mut Vec<String>,
        groups: &mut Vec<StuckGroup>,
        rec: &mut Map<String, Value>,
        t0: Instant,
    ) -> Result<Option<Backend>, String> {
        let inner = &self.inner;
        let cfg = &inner.config;
        retain_alive(groups, &cfg.logdir);
        if !groups.is_empty() {
            return Err(format!(
                "process groups {:?} outlived SIGKILL; refusing to start another backend",
                pgids(groups)
            ));
        }
        if !stuck.is_empty() {
            *stuck = remove_containers(&cfg.docker, stuck).await;
            if !stuck.is_empty() {
                return Err(format!("containers {stuck:?} are still present after the stop; refusing to start another backend"));
            }
        }
        let Some(model) = to.and_then(|i| cfg.models.get(i)) else {
            return Ok(None);
        };
        let left = remove_containers(&cfg.docker, &model.containers).await;
        if !left.is_empty() {
            *stuck = left;
            return Err(format!(
                "containers {stuck:?} are present and could not be removed; refusing to start {}",
                model.name
            ));
        }
        rec.insert("stopped_s".into(), json!(round2(t0.elapsed())));
        let cancelled = || *inner.shutdown.borrow();
        if cancelled() {
            return Err(StartError::Cancelled.to_string());
        }
        if let Some(path) = &cfg.gpu_lock {
            let have = inner.state().lock.is_some();
            if !have {
                let t = Instant::now();
                let lock = gpu_lock::acquire(path, cfg.gpu_lock_timeout).await?;
                rec.insert("gpu_lock_wait_s".into(), json!(round2(t.elapsed())));
                inner.state().lock = Some(lock);
            }
        }
        if cancelled() {
            return Err(StartError::Cancelled.to_string());
        }
        let t1 = Instant::now();
        let mut backend = Backend::spawn(model, &cfg.logdir).map_err(|e| e.to_string())?;
        let mut shutdown = inner.shutdown.subscribe();
        let ready = backend.wait_ready(&inner.client, &mut shutdown).await;
        rec.insert("ready_s".into(), json!(round2(t1.elapsed())));
        match ready {
            Ok(()) => Ok(Some(backend)),
            Err(e) => {
                let report = backend.stop(&cfg.docker).await;
                put_stop(rec, "failed_stop", &report);
                stuck.extend(report.containers_left);
                groups.extend(report.group_left);
                Err(match e {
                    StartError::Cancelled => e.to_string(),
                    _ => format!("{}: {e}", model.name),
                })
            }
        }
    }

    /// Idle unloads (per-model `ttl`) and cleanup of a backend that died while idle. Call about
    /// once a second.
    pub fn tick(&self) {
        let inner = &self.inner;
        let mut s = inner.state();
        if s.swapping.is_some() || s.shutting_down || s.inflight > 0 || !s.waiters.is_empty() {
            return;
        }
        let Some(i) = s.loaded else {
            // A backend found dead by a request that then went away: clean it up now.
            if s.active.is_some() {
                s.swapping = Some(None);
                drop(s);
                let router = self.clone();
                tokio::spawn(async move { router.swap(None, "died").await });
            }
            return;
        };
        let died = s.active.as_mut().and_then(Backend::exited);
        let ttl = inner.config.models.get(i).and_then(|m| m.ttl);
        let reason = if let Some(status) = died {
            let name = inner.config.models.get(i).map(|m| m.name.clone());
            inner
                .events
                .emit("died", obj(json!({"model": name, "status": status})));
            "died"
        } else if ttl.is_some_and(|t| s.last_used.elapsed() > t) {
            "ttl"
        } else {
            return;
        };
        s.swapping = Some(None);
        drop(s);
        let router = self.clone();
        tokio::spawn(async move { router.swap(None, reason).await });
    }

    /// Refuse new and queued requests and cancel a start in progress; in-flight requests go on.
    pub fn begin_shutdown(&self) {
        let inner = &self.inner;
        inner.state().shutting_down = true;
        inner.shutdown.send_replace(true);
        inner.notify.notify_waiters();
    }

    /// Refuse new requests, cancel a start in progress, wait for the running swap, then stop the
    /// loaded backend.
    pub async fn shutdown(&self) {
        let inner = &self.inner;
        self.begin_shutdown();
        loop {
            let notified = inner.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if inner.state().swapping.is_none() {
                break;
            }
            let _ = tokio::time::timeout(Duration::from_millis(500), notified).await;
        }
        let (active, mut stuck, mut groups) = {
            let mut s = inner.state();
            s.loaded = None;
            (
                s.active.take(),
                std::mem::take(&mut s.stuck),
                std::mem::take(&mut s.stuck_groups),
            )
        };
        let mut rec = Map::new();
        if let Some(b) = active {
            rec.insert("model".into(), json!(b.model.name));
            let report = b.stop(&inner.config.docker).await;
            put_stop(&mut rec, "stop", &report);
            stuck.extend(report.containers_left);
            groups.extend(report.group_left);
        }
        if !stuck.is_empty() {
            stuck = remove_containers(&inner.config.docker, &stuck).await;
        }
        retain_alive(&mut groups, &inner.config.logdir);
        rec.insert("stuck_containers".into(), json!(stuck));
        rec.insert("stuck_process_groups".into(), json!(pgids(&groups)));
        let mut s = inner.state();
        if stuck.is_empty() && groups.is_empty() {
            s.lock = None;
        }
        s.stuck = stuck;
        s.stuck_groups = groups;
        drop(s);
        inner.events.emit("shutdown", rec);
    }

    pub fn status(&self) -> Value {
        let inner = &self.inner;
        let cfg = &inner.config;
        let s = inner.state();
        let name = |i: Option<usize>| i.and_then(|i| cfg.models.get(i));
        let loaded = name(s.loaded);
        json!({
            "loaded": loaded.map(|m| &m.name),
            "engine": loaded.map(|m| &m.engine),
            "swapping": s.swapping.is_some(),
            "swapping_to": s.swapping.and_then(|t| name(t).map(|m| m.name.clone())),
            "inflight": s.inflight,
            "waiting": s.waiters.len(),
            "swaps": s.swaps,
            "stuck_containers": s.stuck,
            "stuck_process_groups": pgids(&s.stuck_groups),
            "gpu_lock": cfg.gpu_lock.as_ref().map(|p| json!({"path": p, "held": s.lock.is_some()})),
            "history": inner.events.recent(20),
            "models": cfg.models.iter().map(|m| json!({
                "id": m.name, "engine": m.engine, "aliases": m.aliases, "devices": m.devices,
                "ttl": m.ttl.map(|t| t.as_secs_f64()), "unlisted": m.unlisted,
            })).collect::<Vec<_>>(),
        })
    }
}

fn pgids(groups: &[StuckGroup]) -> Vec<i32> {
    groups.iter().map(|g| g.pgid).collect()
}

/// Drop the groups that are gone, and their records.
fn retain_alive(groups: &mut Vec<StuckGroup>, logdir: &std::path::Path) {
    groups.retain(|g| {
        let alive = g.alive();
        if !alive {
            procs::forget(logdir, g.pgid);
        }
        alive
    });
}

/// SIGTERM a verified orphan group, SIGKILL it after `grace`, and wait up to 10 s more. Returns
/// what is left of the group, if anything. `ours` is the group's members seen before the SIGTERM:
/// a signal is sent only while one of them still runs, which keeps the number ours; processes that
/// joined it later are kept as stuck instead, never signalled. When the members could not be
/// listed nothing is signalled and the group is kept as stuck (noevia-rs#859: fail closed).
async fn stop_orphan(ours: StuckGroup, grace: Duration) -> Option<StuckGroup> {
    if !ours.verified() {
        return Some(ours);
    }
    let pgid = ours.pgid;
    'signals: for (sig, wait) in [
        (Signal::SIGTERM, grace),
        (Signal::SIGKILL, Duration::from_secs(10)),
    ] {
        if !ours.alive() {
            break;
        }
        let _ = killpg(Pid::from_raw(pgid), sig);
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            if !ours.alive() {
                break 'signals;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    let left = StuckGroup::snapshot(pgid);
    left.alive().then_some(left)
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

fn put_stop(rec: &mut Map<String, Value>, prefix: &str, report: &StopReport) {
    for (k, v) in obj(report.to_json()) {
        rec.insert(format!("{prefix}_{k}"), v);
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]
    use super::*;
    use std::os::unix::process::CommandExt;

    /// A synthetic process in its own group (`sleep`), killed and reaped on drop.
    struct Stranger(std::process::Child);

    impl Stranger {
        fn spawn() -> Stranger {
            Stranger(
                std::process::Command::new("sleep")
                    .arg("30")
                    .process_group(0)
                    .spawn()
                    .unwrap(),
            )
        }
        fn pgid(&self) -> i32 {
            i32::try_from(self.0.id()).unwrap()
        }
    }

    impl Drop for Stranger {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn config(dir: &std::path::Path) -> Config {
        Config::parse(
            &format!(
                "[router]\nlogdir = \"{}\"\n[[models]]\nname = \"idle\"\ncmd = \"exec sleep 30\"\nproxy = \"http://127.0.0.1:9\"\nhealth = \"none\"\nstop_timeout = 2\n",
                dir.display()
            ),
            dir,
        )
        .unwrap()
    }

    fn router(dir: &std::path::Path) -> Router {
        Router::new(config(dir)).unwrap()
    }

    /// A stuck group recorded for `pgid` whose processes have all died since; the number now
    /// belongs to someone else.
    fn dead_group_with_pgid(pgid: i32) -> StuckGroup {
        let start = procs::stat(pgid).unwrap().1;
        // Its leader had this pid but started at another time.
        StuckGroup::with_members(
            pgid,
            vec![procs::Member {
                pid: pgid,
                start: start.saturating_sub(1),
            }],
        )
    }

    /// The live group `pgid`, as a stop that saw it outlive SIGKILL records it.
    fn live_group(pgid: i32) -> StuckGroup {
        StuckGroup::snapshot(pgid)
    }

    /// noevia#2447: a stuck group's pgid, reused by an unrelated process group, must not refuse
    /// starts.
    #[tokio::test(flavor = "multi_thread")]
    async fn reused_pgid_does_not_block_starts() {
        let dir = tempfile::tempdir().unwrap();
        let r = router(dir.path());
        let stranger = Stranger::spawn();
        r.inner
            .state()
            .stuck_groups
            .push(dead_group_with_pgid(stranger.pgid()));
        let lease = r.acquire(0).await;
        let ok = lease.is_ok();
        drop(lease);
        r.shutdown().await;
        assert!(
            ok,
            "a reused pgid refused the start: {:?}",
            r.status()["history"]
        );
        assert!(r.status()["stuck_process_groups"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    /// A group that really outlived SIGKILL still refuses starts until it is gone.
    #[tokio::test(flavor = "multi_thread")]
    async fn live_stuck_group_still_blocks_starts() {
        let dir = tempfile::tempdir().unwrap();
        let r = router(dir.path());
        let stuck = Stranger::spawn();
        r.inner.state().stuck_groups.push(live_group(stuck.pgid()));
        let err = match r.acquire(0).await {
            Ok(_) => panic!("started beside a live stuck group"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("outlived SIGKILL"), "{err}");
        drop(stuck);
        r.shutdown().await;
    }

    /// noevia-rs#859 R1: when the group's members cannot be listed, the stop of a recorded orphan
    /// signals nothing (no fallback to the bare pgid, which a stranger may have reused).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unverifiable_orphan_is_never_signalled() {
        let stranger = Stranger::spawn();
        let left = stop_orphan(
            StuckGroup::unreadable(stranger.pgid()),
            Duration::from_millis(200),
        )
        .await;
        assert!(
            procs::stat(stranger.pgid()).is_some(),
            "a group that could not be verified was signalled"
        );
        assert_eq!(left.map(|g| g.pgid), Some(stranger.pgid()), "kept as stuck");
    }

    /// noevia-rs#859 R2: a recorded backend of another boot, or of no recorded boot, is dropped and
    /// never signalled, even when a live process matches its pid, group and start time.
    #[tokio::test(flavor = "multi_thread")]
    async fn entries_of_another_boot_are_dropped_unsignalled() {
        let dir = tempfile::tempdir().unwrap();
        let other_boot = Stranger::spawn();
        let no_boot = Stranger::spawn();
        let start = |pgid: i32| procs::stat(pgid).unwrap().1;
        std::fs::write(
            dir.path().join("router-backends.json"),
            serde_json::to_vec(&json!([
                {"model": "idle", "pgid": other_boot.pgid(), "start": start(other_boot.pgid()),
                 "boot": "00000000-0000-0000-0000-000000000000"},
                {"model": "idle", "pgid": no_boot.pgid(), "start": start(no_boot.pgid())},
            ]))
            .unwrap(),
        )
        .unwrap();
        let r = router(dir.path());
        r.reap_orphans().await;
        assert!(
            procs::stat(other_boot.pgid()).is_some(),
            "an entry of another boot was signalled"
        );
        assert!(
            procs::stat(no_boot.pgid()).is_some(),
            "an entry without a boot was signalled"
        );
        assert!(procs::load(dir.path()).is_empty(), "both entries dropped");
        r.shutdown().await;
    }

    /// noevia-rs#859 R3: a second router on the same logdir refuses to start (it would reap the
    /// first one's live backend); the lock goes with the first router.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_router_on_the_same_logdir_refuses_to_start() {
        let dir = tempfile::tempdir().unwrap();
        let first = router(dir.path());
        let err = match Router::new(config(dir.path())) {
            Ok(_) => panic!("a second router started on a live router's logdir"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("another noevia-router"), "{err}");
        drop(first);
        // A spawn in another test may hold the lock file's descriptor for a moment (between its
        // fork and its exec).
        let t0 = std::time::Instant::now();
        while let Err(e) = Router::new(config(dir.path())) {
            assert!(
                t0.elapsed() < Duration::from_secs(5),
                "the lock outlived the first router: {e}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
