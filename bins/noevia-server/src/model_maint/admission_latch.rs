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
//!   a gate the step is refused (502, the engine's own "not answering"): Node ran such a step with the
//!   budget check alone, this front does not run it at all, so nothing uses the engine unqueued;
//! - **the memory budget check before a load** (`prepareLoad` → `overBudget`): still Node's decision,
//!   asked of it for every engine step before the queue ([`super::node_lease::NodeLeases::load_refusal`],
//!   core model-load-refusal.cjs). Its refusal is the step's (409, Node's words and code); with no
//!   answer from Node the step is refused (503) and nothing is held: no load is ever unchecked.
//!
//! What it does not hold, because the decision is still in Node's memory (each is named in #2972's
//! follow-ups; the switch must not be set in production before they are settled):
//!
//! - the auto-tuner's owed re-read before a load (`prepareLoad` → `flushReload`);
//! - the long-document backfill's pause for a Diary exchange (`rag.foreground()`, advisory in Node too);
//! - a machine's turn (`chatMachines`): crates/engine-admission keeps asking Node's latch for it.
//!
//! Node does not see these counts: its own maintenance gate counts only what Node itself runs. Every
//! maintenance lease is granted by this front's authority, which is where the two meet.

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

pub struct NativeHolds {
    maint: Arc<Maint>,
}

impl NativeHolds {
    pub fn new(maint: Arc<Maint>) -> NativeHolds {
        NativeHolds { maint }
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
            d = self.maint.node.load_refusal(model) => d,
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
            self.fits(model, gone).await?;
            if gone.is_cancelled() {
                return Err(Fault::default());
            }
            let asked = tokio::select! {
                () = gone.cancelled() => return Err(Fault::default()),
                l = tokio::time::timeout(max_wait, gate.lease(model)) => l,
            };
            match asked {
                // Nothing at the engine address is a gate: nothing would queue this step behind the
                // model in use, so it does not run.
                Ok(Ok(None)) => Err(refusal(gate::LeaseRefusal::unavailable())),
                Ok(Ok(Some(held))) => Ok(GateLease {
                    header: held.header().1.to_str().ok().map(str::to_owned),
                    release: Leave::new(move || drop(held)),
                }),
                Ok(Err(refused)) => Err(refusal(refused)),
                // Still queued after the longest wait: the busy refusal.
                Err(_) => Err(Fault::default()),
            }
        }))
    }

    fn budget<'a>(&'a self, model: &'a str, gone: &'a Cancel) -> Wait<'a, Result<(), Fault>> {
        Box::pin(self.fits(model, gone))
    }

    fn machine_target(&self, _role: &str) -> Option<Target> {
        // Never asked: a machine's turn is latched by Node (crates/engine-admission `native_for`).
        None
    }

    fn machine_ready<'a>(&'a self, _target: &'a Target) -> Wait<'a, Result<(), Fault>> {
        Box::pin(async { Err(Fault::default()) })
    }

    fn begin_turn(&self, _machine: &str) -> Leave {
        Leave::none()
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
pub fn install(maint: &Arc<Maint>) {
    if !maint.admission_latch {
        return;
    }
    if engine_admission::latch::install(Arc::new(NativeHolds::new(Arc::clone(maint)))) {
        eprintln!("[models] inference admission leases are latched by this server (NOEVIA_RUST_ADMISSION_LATCH=rust)");
    }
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
    /// `budget` (status, body), every gate path is a plain 404. Counts the asks of each.
    async fn stub(budget: (u16, &'static str)) -> (u16, Arc<AtomicUsize>, Arc<AtomicUsize>) {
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
                } else {
                    if r.uri().path().contains("/gate/") {
                        queued.fetch_add(1, Ordering::SeqCst);
                    }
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

    #[tokio::test]
    async fn a_missing_gate_fails_closed() {
        // The budget allows the model, but nothing at the engine address is a gate.
        let (port, checks, queued) = stub((200, r#"{"refusal":null}"#)).await;
        let m = maint_at(Some("rust"), port);
        let holds = NativeHolds::new(Arc::clone(&m));
        let never = Cancel::new();
        assert_eq!(holds.budget("qa-model", &never).await, Ok(()));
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
            (2, 1)
        );
        let r = registry(&m);
        let got = r
            .put(&"a".repeat(32), fence(), &engine_ask(), &never)
            .await
            .unwrap();
        assert!(got.status >= 400, "{}", got.status);
        assert_eq!((r.size(), m.authority.inferences()), (0, 0));
    }
}
