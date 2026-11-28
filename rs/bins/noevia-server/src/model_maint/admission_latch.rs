//! This front's own inference admission latch (sbstndalton/noevia#2972), with
//! `NOEVIA_RUST_ADMISSION_LATCH=rust` only: what a lease holds when it is latched in this process
//! (crates/engine-admission `latch`, the port of core `inference-admission-lease.cjs`) instead of by
//! Node's `/internal/inference-admission/lease`. Without the switch nothing here runs.
//!
//! What a lease holds here, and what stood behind the same hold in Node:
//!
//! - **the maintenance gate's inference count** (`modelManager.enterInference`, `enterInferenceWithin`):
//!   one [`lease::Inference`] of the maintenance lease authority, refused while a maintenance lease is
//!   held, a recovery is owed or a job of this front holds the engine, in the holder's words (503,
//!   `inferenceMaintenance`); while it is counted no maintenance lease is granted, to this front or to
//!   Node ([`lease::Authority::enter_inference`], [`super::Maint::acquire`]);
//! - **the engine's one-model queue** (`modelManager.acquireLease`): the inference gate's lease
//!   ([`gate::Gate::lease`]), its refusal in the gate's words. Where nothing at the engine address is
//!   a gate (a router without one answers its lease path 404, as the live engine stack does) the step
//!   runs as in Node: with the budget check below and no queue lease, the router's own queue deciding
//!   (inference-gate-client.cjs `acquire` → null). Any other answer from the lease path refuses it;
//! - **the memory budget check before a load** (`prepareLoad` → `overBudget`): still Node's decision,
//!   asked of it for every engine step before the queue ([`super::node_lease::NodeLeases::load_refusal`],
//!   core model-load-refusal.cjs). Its refusal is the step's (409, Node's words and code); with no
//!   answer from Node the step is refused (503) and nothing is held: no load is ever unchecked. It is
//!   asked a second time once the queue's lease is held (Node asks once, before the queue): what
//!   changed while the step waited refuses it, and the lease is given back.
//!
//! One budget check covers every engine request of a lease, because a lease is of one model: the
//! check is for the model the lease is asked for, the grant must name that same model (anything else
//! is refused and given back, [`NativeHolds::gate`]), and the gate runs no request for another model
//! under a lease (`lease_model_mismatch`, crates/inference-admission `Scheduler`; pinned from this
//! side by bins/noevia-inference-gate tests/gate.rs). So no load of another model can
//! happen under a lease whose model was checked. Nor can the same model be loaded again under it: a
//! forced preset reload or a forced unload of its model ends the lease, and a lease whose model is
//! being reloaded or unloaded or no longer holds the slot is ended when it is next used
//! (`lease_unknown`), so the turn asks again (chat_native `with_lease_renewal`, as Node's gate client
//! `fetch`) and its next load is checked again. A fresh listing showing a once-resident leased
//! model non-resident (e.g. a router-side crash before lazy reload) also ends its lease
//! (noevia#3027); only a crash and lazy reload that completes strictly between two router listings
//! without an intervening non-resident listing can keep the lease, and that reload is of the same
//! model and preset the lease was checked for, so the budget figure holds. Without a gate there is
//! no queue lease to end: each
//! engine step is checked on its own, as in Node.
//!
//! - **the auto-tuner's owed re-read before a load** (`prepareLoad` → `flushReload`, noevia#2991):
//!   asked of this front's own runner before the budget check, as Node's `prepareLoad` asks it
//!   (core rust-autotune-runner.cjs `createFrontAutotune.flushReload` → this front's
//!   `/v1/autotune/flush`). Its refusal is the step's (503, the runner's words); a re-read that does
//!   not finish within Node's own wait refuses it too. Where the front runs no runner (the
//!   autoengine, or no llama.cpp presets) nothing can be owed, as that route answers. Where Node
//!   runs the auto-tuner (`AUTOTUNE_RUNNER_IMPL=node`) the owed re-read is in Node's memory, so the
//!   latch is not installed and Node keeps latching ([`install`]).
//!
//! What it does not hold, because the decision is still in Node's memory (each is named in #2972's
//! follow-ups, noevia#2991):
//!
//! - the long-document backfill's pause for a Diary exchange (`rag.foreground()`, advisory in Node too);
//! - a machine's turn (`chatMachines`), unless `NOEVIA_RUST_ADMISSION_AUTHORITY=1` (noevia#3247 slice
//!   F, [`super::machine_turns`]): crates/engine-admission then gives it to this latch, which reads
//!   the role's machine from this front's registry, checks its readiness and counts the turn in the
//!   machine service. Without that switch, or before the machine side is bound, it keeps asking
//!   Node's latch for it and these holds refuse it if they are asked anyway.
//!
//! Node does not see these counts: its own maintenance gate counts only what Node itself runs. Every
//! maintenance lease is granted by this front's authority, which is where the two meet.

use super::machine_turns::{self, Machines};
use super::node_lease::LoadDecision;
use super::{gate, lease, Maint};
use engine_admission::latch::{Fault, GateLease, Holds, Leave, Target, Wait};
use engine_admission::MAINTENANCE_MESSAGE;
use model_stream::Cancel;
use std::sync::Arc;
use std::time::Duration;

/// chat-admission.cjs `refusalBody`'s code, which `enterInferenceWithin` gives its refusal.
const MAINTENANCE_CODE: &str = "inferenceMaintenance";
/// How often a wait for the gate looks at the local flag, which wakes nobody.
const TICK: Duration = Duration::from_millis(100);
/// model-load-refusal.cjs: its own words when the budget could not be asked.
const LOAD_UNCHECKED: &str = "The load could not be checked against the inference memory budget.";
/// A grant that does not name the model it was asked for.
const LEASE_OF_ANOTHER_MODEL: &str = "The local model's turn was granted for another model.";
const LEASE_MODEL_MISMATCH: &str = "lease_model_mismatch";
/// core rust-autotune-runner.cjs `NOT_REREAD`: the runner did not answer the re-read.
const NOT_REREAD: &str =
    "The model server has not re-read the restored settings yet. Try again shortly.";
/// core rust-autotune-runner.cjs: how long Node waits for the front's re-read.
const REREAD_WAIT: Duration = Duration::from_millis(125_000);

/// The auto-tuner's owed re-read before `model` loads (`flushReload(model)`): `Err` with the words
/// for people when it was not done.
pub type Reread = Arc<dyn Fn(String) -> RereadAnswer + Send + Sync>;
/// What a [`Reread`] answers.
pub type RereadAnswer =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>>;

pub struct NativeHolds {
    maint: Arc<Maint>,
    /// `None`: no runner in this front, so nothing can be owed (`/v1/autotune/flush` answers
    /// `flushed` then too).
    reread: Option<Reread>,
    /// The machine side given to these holds themselves (tests); the one bound to the maintenance
    /// configuration ([`machine_turns::bind`]) otherwise.
    machines: Option<Arc<dyn Machines>>,
}

impl NativeHolds {
    pub fn new(maint: Arc<Maint>) -> NativeHolds {
        NativeHolds {
            maint,
            reread: None,
            machines: None,
        }
    }

    /// With this machine side (used only while `NOEVIA_RUST_ADMISSION_AUTHORITY=1`).
    #[must_use]
    pub fn with_machines(mut self, machines: Arc<dyn Machines>) -> NativeHolds {
        self.machines = Some(machines);
        self
    }

    /// What takes a machine's turn here: nothing unless the switch is on and a side is bound.
    fn machine_side(&self) -> Option<&Arc<dyn Machines>> {
        if !self.maint.admission_authority {
            return None;
        }
        self.machines
            .as_ref()
            .or_else(|| self.maint.machine_side.get())
    }

    /// With this front's runner's owed re-read, asked before every budget check that comes before
    /// the queue.
    pub fn with_reread(mut self, reread: Reread) -> NativeHolds {
        self.reread = Some(reread);
        self
    }

    /// `frontAutotune.flushReload(model)`, the first thing `prepareLoad` does.
    async fn reread(&self, model: &str, gone: &Cancel) -> Result<(), Fault> {
        let Some(reread) = self.reread.as_ref() else {
            return Ok(());
        };
        let done = tokio::select! {
            () = gone.cancelled() => return Err(Fault::default()),
            d = tokio::time::timeout(REREAD_WAIT, reread(model.to_owned())) => d,
        };
        match done {
            Ok(Ok(())) => Ok(()),
            Ok(Err(words)) if !words.is_empty() => Err(Fault::refusal(503, &words, None)),
            Ok(Err(_)) | Err(_) => Err(Fault::refusal(503, NOT_REREAD, None)),
        }
    }

    /// `prepareLoad(model)`: the owed re-read, then the budget check.
    async fn prepare(&self, model: &str, gone: &Cancel) -> Result<(), Fault> {
        self.reread(model, gone).await?;
        if gone.is_cancelled() {
            return Err(Fault::default());
        }
        self.fits(model, gone).await
    }

    fn closed(reason: &str) -> Fault {
        let words = if reason.is_empty() {
            MAINTENANCE_MESSAGE
        } else {
            reason
        };
        Fault {
            status: Some(503),
            message: Some(words.to_owned()),
            public: None,
            code: None,
        }
    }

    /// `maintenance.enter()`.
    fn count(&self) -> Result<lease::Inference, Fault> {
        if self.maint.local_held() || self.maint.maintenance_held() {
            return Err(Self::closed(
                &self.maint.authority.reason().unwrap_or_default(),
            ));
        }
        let counted = self
            .maint
            .authority
            .enter_inference()
            .map_err(|reason| Self::closed(&reason))?;
        // A job of this front took the local flag between the check and the count: it reads the count
        // after setting the flag (Maint::acquire), so one of the two always sees the other.
        if self.maint.local_held() {
            drop(counted);
            return Err(Self::closed(""));
        }
        Ok(counted)
    }

    /// `prepareLoad(model)`'s budget check, which is Node's: its 409 as `prepareLoad` threw it, and
    /// with no decision a refusal too.
    async fn fits(&self, model: &str, gone: &Cancel) -> Result<(), Fault> {
        let decided = tokio::select! {
            () = gone.cancelled() => return Err(Fault::default()),
            d = self.maint.load_decision(model, None) => d,
        };
        match decided {
            LoadDecision::Proceed => Ok(()),
            LoadDecision::Refused(body) => match body.get("error").and_then(|e| e.as_str()) {
                Some(words) => Err(Fault::refusal(
                    409,
                    words,
                    body.get("code").and_then(|c| c.as_str()),
                )),
                None => Err(Fault::refusal(503, LOAD_UNCHECKED, None)),
            },
            LoadDecision::Unavailable => Err(Fault::refusal(503, LOAD_UNCHECKED, None)),
        }
    }
}

impl Holds for NativeHolds {
    fn enter(&self) -> Result<Leave, Fault> {
        let counted = self.count()?;
        Ok(Leave::new(move || drop(counted)))
    }

    fn enter_within<'a>(
        &'a self,
        wait: Duration,
        gone: &'a Cancel,
    ) -> Wait<'a, Result<Leave, Fault>> {
        Box::pin(async move {
            let deadline = tokio::time::Instant::now() + wait;
            loop {
                let changed = self.maint.authority.changed();
                tokio::pin!(changed);
                changed.as_mut().enable();
                match self.count() {
                    Ok(counted) => return Ok(Leave::new(move || drop(counted))),
                    Err(mut fault) => {
                        let now = tokio::time::Instant::now();
                        if now >= deadline || gone.is_cancelled() {
                            fault.code = Some(MAINTENANCE_CODE.to_owned());
                            return Err(fault);
                        }
                        tokio::select! {
                            () = &mut changed => {}
                            () = gone.cancelled() => {}
                            () = tokio::time::sleep_until(deadline.min(now + TICK)) => {}
                        }
                    }
                }
            }
        })
    }

    fn gate<'a>(
        &'a self,
        model: &'a str,
        max_wait: Duration,
        gone: &'a Cancel,
    ) -> Option<Wait<'a, Result<GateLease, Fault>>> {
        let gate = self.maint.gate.as_ref()?;
        Some(Box::pin(async move {
            // `acquireLease`: `prepareLoad` first, then the gate's queue.
            self.prepare(model, gone).await?;
            if gone.is_cancelled() {
                return Err(Fault::default());
            }
            let asked = tokio::select! {
                () = gone.cancelled() => return Err(Fault::default()),
                l = tokio::time::timeout(max_wait, gate.lease(model)) => l,
            };
            let held = match asked {
                // Nothing at the engine address is a gate (404 without a gate refusal): as in Node,
                // the step runs on the budget check above, the router's own queue deciding.
                Ok(Ok(None)) => {
                    return Ok(GateLease {
                        header: None,
                        release: Leave::none(),
                    })
                }
                Ok(Ok(Some(held))) => held,
                Ok(Err(refused)) => return Err(refusal(refused)),
                // Still queued after the longest wait: the busy refusal.
                Err(_) => return Err(Fault::default()),
            };
            // A lease is of one model, the one that was checked: a grant naming another, or none,
            // is not used.
            if held.model() != Some(model) {
                held.release().await;
                return Err(Fault::refusal(
                    409,
                    LEASE_OF_ANOTHER_MODEL,
                    Some(LEASE_MODEL_MISMATCH),
                ));
            }
            // Stricter than Node, on purpose: the budget is asked again now that the lease is held,
            // so an approval that went stale in the queue (the budget changed, the model was set
            // aside) loads nothing.
            if let Err(fault) = self.fits(model, gone).await {
                held.release().await;
                return Err(fault);
            }
            Ok(GateLease {
                header: held.header().1.to_str().ok().map(str::to_owned),
                release: Leave::new(move || drop(held)),
            })
        }))
    }

    fn budget<'a>(&'a self, model: &'a str, gone: &'a Cancel) -> Wait<'a, Result<(), Fault>> {
        // No gate: each engine step is `prepareLoad`'s on its own, as in Node.
        Box::pin(self.prepare(model, gone))
    }

    fn machine_turns(&self) -> bool {
        self.machine_side().is_some()
    }

    // Each of the three refuses when no machine side takes the turn (the switch is off or nothing
    // is bound): crates/engine-admission `native_for` never asks then, and if anything did, it
    // would be given nothing.
    fn machine_target<'a>(&'a self, role: &'a str) -> Wait<'a, Result<Option<Target>, Fault>> {
        Box::pin(async move {
            match self.machine_side() {
                Some(side) => side.target(role).await,
                None => Err(machine_turns::unavailable()),
            }
        })
    }

    fn machine_ready<'a>(&'a self, target: &'a Target) -> Wait<'a, Result<(), Fault>> {
        Box::pin(async move {
            match (
                self.machine_side(),
                target.place.as_ref(),
                target.unready.as_ref(),
            ) {
                (Some(side), Some(place), _) => side.ready(place).await,
                (Some(_), None, Some(fault)) => Err(fault.clone()),
                _ => Err(machine_turns::unavailable()),
            }
        })
    }

    fn begin_turn<'a>(&'a self, machine: &'a str) -> Wait<'a, Result<Leave, Fault>> {
        Box::pin(async move {
            match self.machine_side() {
                Some(side) => side.begin(machine).await,
                None => Err(machine_turns::unavailable()),
            }
        })
    }

    fn diary(&self) -> bool {
        true
    }

    fn throttled(&self, _user: &str) -> bool {
        // Chat port S6: the front counts the shared `llm:` budget before it asks (chat_edge.rs).
        false
    }

    fn foreground(&self) -> Leave {
        Leave::none()
    }
}

/// The gate's refusal as `acquireLease` threw it: its status, words and code.
fn refusal(refused: gate::LeaseRefusal) -> Fault {
    Fault {
        status: Some(refused.status),
        message: Some(refused.message.clone()),
        public: Some(refused.message),
        code: Some(refused.code),
    }
}

/// Installs this front's latch when the switch is set. Call once at boot.
///
/// `autotune`: this front's auto-tune runner, whose owed re-read every load waits for.
/// `node_runs_autotune` (`AUTOTUNE_RUNNER_IMPL=node`): the owed re-read is then in Node's memory,
/// which this front cannot ask, so the latch is not installed and every lease stays Node's (fails
/// safe: the switch then changes nothing). Returns whether the latch is installed.
pub fn install(
    maint: &Arc<Maint>,
    autotune: Option<&Arc<crate::autotune_runner::Native>>,
    node_runs_autotune: bool,
) -> bool {
    if !maint.admission_latch {
        return false;
    }
    if node_runs_autotune {
        eprintln!("[models] NOEVIA_RUST_ADMISSION_LATCH=rust ignored: AUTOTUNE_RUNNER_IMPL=node keeps the auto-tuner (and its owed re-read) in Node, so inference admission leases stay Node's");
        return false;
    }
    let mut holds = NativeHolds::new(Arc::clone(maint));
    if let Some(native) = autotune {
        let native = Arc::clone(native);
        holds = holds.with_reread(Arc::new(move |model: String| {
            let native = Arc::clone(&native);
            Box::pin(async move {
                native
                    .runner
                    .flush_reload_public(Some(&model))
                    .await
                    .map_err(|e| e.public_message.unwrap_or_default())
            })
        }));
    }
    if engine_admission::latch::install(Arc::new(holds)) {
        eprintln!("[models] inference admission leases are latched by this server (NOEVIA_RUST_ADMISSION_LATCH=rust)");
        return true;
    }
    false
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use engine_admission::latch::{Fence, Registry, Session};
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn maint(switch: Option<&str>) -> Arc<Maint> {
        maint_at(switch, 9)
    }

    /// `port`: where both Node and the engine are looked for.
    fn maint_at(switch: Option<&str>, port: u16) -> Arc<Maint> {
        let mut env = vec![
            ("MODEL_MANAGER_KIND", "llamacpp".to_owned()),
            (
                "MODEL_MANAGER_BASE_URL",
                format!("http://127.0.0.1:{port}/v1"),
            ),
            ("NOEVIA_LEGACY_UPSTREAM", format!("http://127.0.0.1:{port}")),
            (
                "NOEVIA_PROJECT_STORE_TOKEN",
                "synthetic-store-token-0123456789abcdef".to_owned(),
            ),
        ];
        if let Some(v) = switch {
            env.push((crate::config::ADMISSION_LATCH, v.to_owned()));
        }
        let get = |k: &str| env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone());
        let engine = Arc::new(server_stats::Engine::from_lookup(&get).unwrap());
        let sizing = Arc::new(crate::model_sizing::Sizing::from_lookup(
            engine.kind(),
            Arc::clone(&engine),
            &get,
        ));
        Arc::new(Maint::from_lookup(engine.kind(), &engine, sizing, &get).unwrap())
    }

    fn registry(maint: &Arc<Maint>) -> Registry {
        let registry = Registry::new(Arc::new(NativeHolds::new(Arc::clone(maint))));
        registry.set_session(Some(Session {
            epoch: "e".repeat(32),
            incarnation: 0,
        }));
        registry
    }

    fn fence() -> Fence<'static> {
        Fence {
            epoch: Some("eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"),
            incarnation: Some("0"),
        }
    }

    #[test]
    fn the_switch_is_off_unless_it_says_rust() {
        assert!(!maint(None).admission_latch);
        assert!(!maint(Some("1")).admission_latch);
        assert!(maint(Some("rust")).admission_latch);
    }

    #[tokio::test]
    async fn a_latched_inference_and_a_maintenance_lease_exclude_each_other() {
        let m = maint(Some("rust"));
        let r = registry(&m);
        let (a, b) = ("a".repeat(32), "b".repeat(32));
        let never = Cancel::new();
        // A chat turn's gate lease is counted: no maintenance lease is granted beside it.
        let got = r.put(&a, fence(), &json!({"gate": "chat"}), &never).await;
        assert_eq!(got.unwrap().status, 201);
        assert_eq!(m.authority.inferences(), 1);
        assert_eq!(
            m.authority
                .try_acquire(lease::Origin::Front, None, "A model is being tuned.")
                .err(),
            Some(lease::Refusal::Busy)
        );
        // Given back, the lease is granted; then a turn is refused in the holder's words.
        assert_eq!(r.give_back(&a).status, 204);
        assert_eq!(m.authority.inferences(), 0);
        let held = m
            .authority
            .try_acquire(lease::Origin::Front, None, "A model is being tuned.")
            .unwrap();
        let got = r
            .put(
                &b,
                fence(),
                &json!({"model": "e", "embedding": true}),
                &never,
            )
            .await
            .unwrap();
        assert_eq!(got.status, 503);
        tokio::time::pause();
        let c = "c".repeat(32);
        let got = r
            .put(&c, fence(), &json!({"gate": "chat"}), &never)
            .await
            .unwrap();
        assert_eq!(
            (got.status, got.retry_after, got.code.as_deref()),
            (503, Some("3"), Some(MAINTENANCE_CODE))
        );
        assert_eq!(
            got.body.unwrap(),
            json!({"error": "A model is being tuned.", "code": MAINTENANCE_CODE})
        );
        // A gate held only for a moment is waited for (at most 3 s).
        let d = "d".repeat(32);
        let (r2, never2) = (r.clone(), never.clone());
        let d2 = d.clone();
        let asking = tokio::spawn(async move {
            r2.put(&d2, fence(), &json!({"gate": "diary"}), &never2)
                .await
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(m.authority.release(&held.id, Some(held.generation)));
        assert_eq!(asking.await.unwrap().unwrap().status, 201);
        assert_eq!(m.authority.inferences(), 1);
        assert_eq!(r.give_back(&d).status, 204);
        assert_eq!(m.authority.inferences(), 0);
    }

    /// Node and an engine address with no gate, on one port: Node answers the budget check with
    /// `budget` (status, body), every gate path 404 as the sandbox's stub router does
    /// (agents/sandbox qa-sandbox.sh: `{"error":"no gate here"}`). Counts the asks of each.
    async fn stub(budget: (u16, &'static str)) -> (u16, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        stub_gate(budget, 404).await
    }

    /// [`stub`] whose gate paths answer `gate_status` (with the same body, which is no gate's).
    async fn stub_gate(
        budget: (u16, &'static str),
        gate_status: u16,
    ) -> (u16, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        use axum::{
            body::Body,
            http::{Request, Response},
        };
        let (checks, queued) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (a, b) = (Arc::clone(&checks), Arc::clone(&queued));
        let app = axum::Router::new().fallback(move |r: Request<Body>| {
            let (checks, queued) = (Arc::clone(&a), Arc::clone(&b));
            async move {
                if r.uri().path() == "/internal/model-maintenance/load-refusal" {
                    checks.fetch_add(1, Ordering::SeqCst);
                    Response::builder()
                        .status(budget.0)
                        .body(Body::from(budget.1))
                        .unwrap()
                } else if r.uri().path().contains("/gate/") {
                    queued.fetch_add(1, Ordering::SeqCst);
                    Response::builder()
                        .status(gate_status)
                        .header("content-type", "application/json")
                        .body(Body::from(r#"{"error":"no gate here"}"#))
                        .unwrap()
                } else {
                    Response::builder().status(404).body(Body::empty()).unwrap()
                }
            }
        });
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (port, checks, queued)
    }

    const OVER: &str = r#"{"refusal":{"error":"QA model is above the inference memory budget.","code":"overBudget"}}"#;

    fn engine_ask() -> serde_json::Value {
        json!({"model": "qa-model"})
    }

    #[tokio::test]
    async fn a_model_above_nodes_budget_is_refused_before_the_queue() {
        let (port, checks, queued) = stub((200, OVER)).await;
        let m = maint_at(Some("rust"), port);
        let holds = NativeHolds::new(Arc::clone(&m));
        let never = Cancel::new();
        let over = Fault::refusal(
            409,
            "QA model is above the inference memory budget.",
            Some("overBudget"),
        );
        let asked = holds
            .gate("qa-model", Duration::from_secs(5), &never)
            .unwrap()
            .await;
        assert_eq!(asked.err(), Some(over.clone()));
        assert_eq!(holds.budget("qa-model", &never).await.err(), Some(over));
        assert_eq!(
            (checks.load(Ordering::SeqCst), queued.load(Ordering::SeqCst)),
            (2, 0),
            "Node was asked each time and the gate never"
        );
        // Through the registry: Node's refusal, and nothing stays held.
        let r = registry(&m);
        let got = r
            .put(&"a".repeat(32), fence(), &engine_ask(), &never)
            .await
            .unwrap();
        assert_eq!((got.status, got.code.as_deref()), (409, Some("overBudget")));
        assert_eq!((r.size(), m.authority.inferences()), (0, 0));
    }

    #[tokio::test]
    async fn without_nodes_budget_decision_nothing_is_admitted() {
        let never = Cancel::new();
        let unchecked = Some(Fault::refusal(503, LOAD_UNCHECKED, None));
        // Node is not there; Node cannot decide (503); Node answers something else.
        let (down, _, _) = stub((503, r#"{"error":"unchecked"}"#)).await;
        let (odd, _, queued) = stub((200, r#"{"refusal":"no"}"#)).await;
        for port in [9, down, odd] {
            let m = maint_at(Some("rust"), port);
            let holds = NativeHolds::new(Arc::clone(&m));
            let asked = holds
                .gate("qa-model", Duration::from_secs(5), &never)
                .unwrap()
                .await;
            assert_eq!(asked.err(), unchecked, "{port}");
            assert_eq!(
                holds.budget("qa-model", &never).await.err(),
                unchecked,
                "{port}"
            );
            let r = registry(&m);
            let got = r
                .put(&"a".repeat(32), fence(), &engine_ask(), &never)
                .await
                .unwrap();
            assert!(got.status >= 400, "{port}: {}", got.status);
            assert_eq!((r.size(), m.authority.inferences()), (0, 0), "{port}");
        }
        assert_eq!(queued.load(Ordering::SeqCst), 0);
    }

    /// The sandbox's stub-engine chat turn with the switch on (gate-b FINDINGS on rs#609 @ff8d3d3d):
    /// the engine address is a router without a gate, as the live engine stack is. Two turns, each a
    /// chat lease then the engine step's own lease, are admitted on Node's budget check alone, hold
    /// no queue lease and give everything back, as Node's latch does (`acquire` → null).
    #[tokio::test]
    async fn a_router_without_a_gate_runs_the_turn_on_the_budget_check() {
        let (port, checks, queued) = stub(FITS).await;
        let m = maint_at(Some("rust"), port);
        let holds = NativeHolds::new(Arc::clone(&m));
        let never = Cancel::new();
        let got = holds
            .gate("qa-model", Duration::from_secs(5), &never)
            .unwrap()
            .await
            .unwrap();
        assert_eq!(got.header, None);
        drop(got.release);
        assert_eq!(
            (checks.load(Ordering::SeqCst), queued.load(Ordering::SeqCst)),
            (1, 1),
            "the budget asked once, before the queue that is not there"
        );
        let r = registry(&m);
        for turn in ["a", "b"] {
            let (chat, step) = (turn.repeat(32), format!("{turn}1").repeat(16));
            let got = r
                .put(&chat, fence(), &json!({"gate": "chat"}), &never)
                .await
                .unwrap();
            assert_eq!(got.status, 201, "{turn}: chat");
            let got = r.put(&step, fence(), &engine_ask(), &never).await.unwrap();
            assert_eq!((got.status, got.code), (201, None), "{turn}: engine step");
            assert_eq!(
                got.body.unwrap().get("headers"),
                None,
                "{turn}: no queue lease"
            );
            assert_eq!((r.size(), m.authority.inferences()), (2, 2), "{turn}");
            assert_eq!(r.give_back(&step).status, 204);
            assert_eq!(r.give_back(&chat).status, 204);
            assert_eq!((r.size(), m.authority.inferences()), (0, 0), "{turn}");
        }
        assert_eq!(
            (checks.load(Ordering::SeqCst), queued.load(Ordering::SeqCst)),
            (3, 3),
            "every engine step was checked against the budget"
        );
    }

    #[tokio::test]
    async fn a_lease_path_that_answers_neither_a_grant_nor_404_fails_closed() {
        // The budget allows the model, but the lease path answers 503 with no gate refusal.
        let (port, checks, queued) = stub_gate(FITS, 503).await;
        let m = maint_at(Some("rust"), port);
        let holds = NativeHolds::new(Arc::clone(&m));
        let never = Cancel::new();
        let asked = holds
            .gate("qa-model", Duration::from_secs(5), &never)
            .unwrap()
            .await;
        let fault = asked.err().unwrap();
        assert_eq!(
            (fault.status, fault.code.as_deref()),
            (Some(502), Some("engine_unavailable"))
        );
        assert_eq!(
            (checks.load(Ordering::SeqCst), queued.load(Ordering::SeqCst)),
            (1, 1)
        );
        let r = registry(&m);
        let got = r
            .put(&"a".repeat(32), fence(), &engine_ask(), &never)
            .await
            .unwrap();
        assert!(got.status >= 400, "{}", got.status);
        assert_eq!((r.size(), m.authority.inferences()), (0, 0));
    }

    /// What the stub gate does with a lease request.
    #[derive(Clone, Copy)]
    enum Grant {
        /// Grants at once, naming this model (or none).
        Of(Option<&'static str>),
        /// Leaves the request waiting in its queue for good.
        Never,
    }

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";
    const FITS: (u16, &str) = (200, r#"{"refusal":null}"#);

    struct Seen {
        checks: AtomicUsize,
        queued: AtomicUsize,
        released: AtomicUsize,
    }

    impl Seen {
        fn all(&self) -> (usize, usize, usize) {
            (
                self.checks.load(Ordering::SeqCst),
                self.queued.load(Ordering::SeqCst),
                self.released.load(Ordering::SeqCst),
            )
        }
    }

    /// Node and a gate on one port. Node answers the budget checks with `budget` in turn (the last
    /// one from then on); the gate answers a lease request as `grant` says and counts the releases.
    async fn gated(budget: &'static [(u16, &'static str)], grant: Grant) -> (u16, Arc<Seen>) {
        use axum::{
            body::Body,
            http::{Method, Request, Response},
        };
        let seen = Arc::new(Seen {
            checks: AtomicUsize::new(0),
            queued: AtomicUsize::new(0),
            released: AtomicUsize::new(0),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::clone(&seen);
        let app = axum::Router::new().fallback(move |r: Request<Body>| {
            let seen = Arc::clone(&shared);
            async move {
                let path = r.uri().path().to_owned();
                if path == "/internal/model-maintenance/load-refusal" {
                    let n = seen.checks.fetch_add(1, Ordering::SeqCst);
                    let (status, body) = budget.get(n).or(budget.last()).copied().unwrap();
                    return Response::builder()
                        .status(status)
                        .body(Body::from(body))
                        .unwrap();
                }
                if path == "/gate/v1/leases" && r.method() == Method::POST {
                    seen.queued.fetch_add(1, Ordering::SeqCst);
                    let named = match grant {
                        Grant::Of(named) => named,
                        Grant::Never => std::future::pending().await,
                    };
                    let data = match named {
                        Some(model) => json!({ "lease": TOKEN, "model": model }),
                        None => json!({ "lease": TOKEN }),
                    };
                    return Response::builder()
                        .status(200)
                        .header("content-type", "text/event-stream")
                        .body(Body::from(format!("event: granted\ndata: {data}\n\n")))
                        .unwrap();
                }
                if path == format!("/gate/v1/leases/{TOKEN}") && r.method() == Method::DELETE {
                    seen.released.fetch_add(1, Ordering::SeqCst);
                    return Response::builder().status(204).body(Body::empty()).unwrap();
                }
                Response::builder().status(404).body(Body::empty()).unwrap()
            }
        });
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (port, seen)
    }

    /// Waits (at most 5 s) for `check`.
    async fn soon(mut check: impl FnMut() -> bool) -> bool {
        for _ in 0..500 {
            if check() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        check()
    }

    #[tokio::test]
    async fn a_granted_lease_holds_the_checked_model_and_is_given_back() {
        let (port, seen) = gated(&[FITS], Grant::Of(Some("qa-model"))).await;
        let m = maint_at(Some("rust"), port);
        let r = registry(&m);
        let never = Cancel::new();
        let a = "a".repeat(32);
        let got = r.put(&a, fence(), &engine_ask(), &never).await.unwrap();
        assert_eq!(got.status, 201);
        assert_eq!(
            got.body.unwrap().get("headers"),
            Some(&json!({ "x-noevia-lease": TOKEN }))
        );
        // Asked before the queue and again under the lease.
        assert_eq!(seen.all(), (2, 1, 0));
        assert_eq!((r.size(), m.authority.inferences()), (1, 1));
        assert_eq!(r.give_back(&a).status, 204);
        assert_eq!((r.size(), m.authority.inferences()), (0, 0));
        assert!(soon(|| seen.all() == (2, 1, 1)).await, "{:?}", seen.all());
    }

    #[tokio::test]
    async fn a_budget_that_changed_in_the_queue_refuses_and_gives_the_lease_back() {
        // Node lets the model in before the queue and refuses it once the lease is granted.
        const FLIPS: &[(u16, &str)] = &[FITS, (200, OVER)];
        let over = Fault::refusal(
            409,
            "QA model is above the inference memory budget.",
            Some("overBudget"),
        );
        let never = Cancel::new();
        let (port, seen) = gated(FLIPS, Grant::Of(Some("qa-model"))).await;
        let m = maint_at(Some("rust"), port);
        let holds = NativeHolds::new(Arc::clone(&m));
        let asked = holds
            .gate("qa-model", Duration::from_secs(5), &never)
            .unwrap()
            .await;
        assert_eq!(asked.err(), Some(over));
        assert_eq!(
            seen.all(),
            (2, 1, 1),
            "asked twice, granted once, given back"
        );

        // No answer under the lease refuses as well.
        const GOES: &[(u16, &str)] = &[FITS, (503, r#"{"error":"unchecked"}"#)];
        let (port, seen) = gated(GOES, Grant::Of(Some("qa-model"))).await;
        let holds = NativeHolds::new(maint_at(Some("rust"), port));
        let asked = holds
            .gate("qa-model", Duration::from_secs(5), &never)
            .unwrap()
            .await;
        assert_eq!(asked.err(), Some(Fault::refusal(503, LOAD_UNCHECKED, None)));
        assert_eq!(seen.all(), (2, 1, 1));

        // Through the registry: Node's refusal, nothing latched, the count and the lease given back.
        let (port, seen) = gated(FLIPS, Grant::Of(Some("qa-model"))).await;
        let m = maint_at(Some("rust"), port);
        let r = registry(&m);
        let got = r
            .put(&"a".repeat(32), fence(), &engine_ask(), &never)
            .await
            .unwrap();
        assert_eq!((got.status, got.code.as_deref()), (409, Some("overBudget")));
        assert_eq!((r.size(), m.authority.inferences()), (0, 0));
        assert_eq!(seen.all(), (2, 1, 1));
    }

    #[tokio::test]
    async fn a_lease_granted_for_another_model_is_refused_and_given_back() {
        let never = Cancel::new();
        for named in [Some("other-model"), None] {
            let (port, seen) = gated(&[FITS], Grant::Of(named)).await;
            let m = maint_at(Some("rust"), port);
            let holds = NativeHolds::new(Arc::clone(&m));
            let asked = holds
                .gate("qa-model", Duration::from_secs(5), &never)
                .unwrap()
                .await;
            assert_eq!(
                asked.err(),
                Some(Fault::refusal(
                    409,
                    LEASE_OF_ANOTHER_MODEL,
                    Some(LEASE_MODEL_MISMATCH)
                )),
                "{named:?}"
            );
            assert_eq!(seen.all(), (1, 1, 1), "{named:?}");
            let r = registry(&m);
            let got = r
                .put(&"a".repeat(32), fence(), &engine_ask(), &never)
                .await
                .unwrap();
            assert_eq!(
                (got.status, got.code.as_deref()),
                (409, Some(LEASE_MODEL_MISMATCH)),
                "{named:?}"
            );
            assert_eq!((r.size(), m.authority.inferences()), (0, 0), "{named:?}");
            assert_eq!(seen.all(), (2, 2, 2), "{named:?}");
        }
    }

    /// The wait in [`NativeHolds::gate`] itself, with the registry's own longest wait: without it the
    /// request's own limit (15 minutes) would end this as the engine not answering (502).
    #[tokio::test]
    async fn a_lease_never_granted_ends_at_the_longest_wait_as_busy_and_holds_nothing() {
        let (port, seen) = gated(&[FITS], Grant::Never).await;
        let m = maint_at(Some("rust"), port);
        let r = registry(&m);
        let asking = {
            let r = r.clone();
            tokio::spawn(async move {
                let never = Cancel::new();
                let started = tokio::time::Instant::now();
                let got = r.put(&"a".repeat(32), fence(), &engine_ask(), &never).await;
                (got, started.elapsed())
            })
        };
        // Queued at the gate, and counted meanwhile.
        assert!(soon(|| seen.all() == (1, 1, 0)).await, "{:?}", seen.all());
        assert_eq!(m.authority.inferences(), 1);
        tokio::time::pause();
        let (got, waited) = asking.await.unwrap();
        let got = got.unwrap();
        assert_eq!((got.status, got.code.as_deref()), (503, None));
        assert_eq!(
            got.body.unwrap(),
            json!({"error": "The model is busy. Try again shortly."})
        );
        let longest = engine_admission::latch::MAX_WAIT;
        assert!(
            waited >= longest - Duration::from_secs(6)
                && waited < longest + Duration::from_secs(60),
            "{waited:?}"
        );
        assert_eq!((r.size(), m.authority.inferences()), (0, 0));
        assert_eq!(
            seen.all(),
            (1, 1, 0),
            "never granted, so nothing to give back"
        );
    }

    /// A re-read that counts its asks and answers `answer`.
    fn reread_of(answer: Result<(), &'static str>) -> (Reread, Arc<AtomicUsize>) {
        let asks = Arc::new(AtomicUsize::new(0));
        let a = Arc::clone(&asks);
        let reread: Reread = Arc::new(move |model: String| {
            assert_eq!(model, "qa-model");
            a.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move { answer.map_err(str::to_owned) })
        });
        (reread, asks)
    }

    #[tokio::test]
    async fn an_owed_reread_that_is_not_done_refuses_before_the_budget_and_the_queue() {
        let (port, checks, queued) = stub(FITS).await;
        let m = maint_at(Some("rust"), port);
        let never = Cancel::new();
        let (reread, asks) = reread_of(Err("QA the restored settings were not re-read."));
        let holds = NativeHolds::new(Arc::clone(&m)).with_reread(reread);
        let refused = Fault::refusal(503, "QA the restored settings were not re-read.", None);
        let asked = holds
            .gate("qa-model", Duration::from_secs(5), &never)
            .unwrap()
            .await;
        assert_eq!(asked.err(), Some(refused.clone()));
        assert_eq!(holds.budget("qa-model", &never).await.err(), Some(refused));
        assert_eq!(
            (
                asks.load(Ordering::SeqCst),
                checks.load(Ordering::SeqCst),
                queued.load(Ordering::SeqCst)
            ),
            (2, 0, 0),
            "nothing is checked or queued after a re-read that was not done"
        );
        // Without the runner's words: Node's own sentence.
        let (reread, _) = reread_of(Err(""));
        let holds = NativeHolds::new(Arc::clone(&m)).with_reread(reread);
        assert_eq!(
            holds.budget("qa-model", &never).await.err(),
            Some(Fault::refusal(503, NOT_REREAD, None))
        );
        assert_eq!(m.authority.inferences(), 0);
    }

    #[tokio::test]
    async fn the_owed_reread_comes_before_every_budget_check_before_the_queue() {
        let (port, checks, queued) = stub(FITS).await;
        let m = maint_at(Some("rust"), port);
        let never = Cancel::new();
        let (reread, asks) = reread_of(Ok(()));
        let holds = NativeHolds::new(Arc::clone(&m)).with_reread(reread);
        // No gate at the engine address: the step runs on the re-read and the budget check.
        let held = holds
            .gate("qa-model", Duration::from_secs(5), &never)
            .unwrap()
            .await
            .unwrap();
        assert!(held.header.is_none());
        assert!(holds.budget("qa-model", &never).await.is_ok());
        assert_eq!(
            (
                asks.load(Ordering::SeqCst),
                checks.load(Ordering::SeqCst),
                queued.load(Ordering::SeqCst)
            ),
            (2, 2, 1)
        );
    }

    #[tokio::test]
    async fn a_reread_still_running_when_the_turn_goes_holds_nothing() {
        let (port, checks, _) = stub(FITS).await;
        let m = maint_at(Some("rust"), port);
        let gone = Cancel::new();
        let reread: Reread = Arc::new(|_| Box::pin(std::future::pending()));
        let holds = NativeHolds::new(Arc::clone(&m)).with_reread(reread);
        let asking = holds.budget("qa-model", &gone);
        gone.cancel();
        assert_eq!(asking.await.err(), Some(Fault::default()));
        assert_eq!(checks.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_latch_is_not_installed_while_node_runs_the_auto_tuner() {
        assert!(!install(&maint(Some("rust")), None, true));
        assert!(!install(&maint(None), None, false));
    }
}
