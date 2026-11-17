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
//!   ([`gate::Gate::lease`]), its refusal in the gate's words; without a gate nothing more.
//!
//! What it does not hold, because the decision is still in Node's memory (each is named in #2972's
//! follow-ups; the switch must not be set in production before they are settled):
//!
//! - the memory budget check before a load (`prepareLoad` → `overBudget`) and the auto-tuner's owed
//!   re-read (`flushReload`);
//! - the long-document backfill's pause for a Diary exchange (`rag.foreground()`, advisory in Node too);
//! - a machine's turn (`chatMachines`): crates/engine-admission keeps asking Node's latch for it.
//!
//! Node does not see these counts: its own maintenance gate counts only what Node itself runs. Every
//! maintenance lease is granted by this front's authority, which is where the two meet.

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
            let asked = tokio::select! {
                () = gone.cancelled() => return Err(Fault::default()),
                l = tokio::time::timeout(max_wait, gate.lease(model)) => l,
            };
            match asked {
                // Nothing at the engine address is a gate: the step runs without its lease.
                Ok(Ok(None)) => Ok(GateLease {
                    header: None,
                    release: Leave::none(),
                }),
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

    fn budget<'a>(&'a self, _model: &'a str, _gone: &'a Cancel) -> Wait<'a, Result<(), Fault>> {
        // Not decided here yet (module comment): the budget check is Node's.
        Box::pin(async { Ok(()) })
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

    fn maint(switch: Option<&str>) -> Arc<Maint> {
        let mut env = vec![
            ("MODEL_MANAGER_KIND", "llamacpp".to_owned()),
            ("MODEL_MANAGER_BASE_URL", "http://127.0.0.1:9/v1".to_owned()),
            ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".to_owned()),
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
}
