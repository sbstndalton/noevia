//! sbstndalton/noevia#2972: [`Admission`] over this process's own latch registry (`with_latch`): the
//! caller sees the same leases and refusals as over Node's latch, and Node is never called (the base
//! address answers nothing, there is no token and no Node session).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use engine_admission::latch::{Fault, GateLease, Holds, Leave, Registry, Session, Target, Wait};
use engine_admission::{authority, Admission, Ask, Authority, Gate, GateRefusal};
use model_stream::Cancel;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
struct Counted {
    held: Arc<AtomicUsize>,
    closed: AtomicBool,
    queue: AtomicBool,
    machine_asked: AtomicBool,
}

impl Counted {
    fn count(&self) -> Leave {
        self.held.fetch_add(1, Ordering::SeqCst);
        let held = Arc::clone(&self.held);
        Leave::new(move || {
            held.fetch_sub(1, Ordering::SeqCst);
        })
    }

    fn tuning() -> Fault {
        Fault {
            status: Some(503),
            message: Some("A model is being tuned.".into()),
            public: None,
            code: Some("inferenceMaintenance".into()),
        }
    }
}

impl Holds for Counted {
    fn enter(&self) -> Result<Leave, Fault> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(Self::tuning());
        }
        Ok(self.count())
    }

    fn enter_within<'a>(
        &'a self,
        _wait: Duration,
        _gone: &'a Cancel,
    ) -> Wait<'a, Result<Leave, Fault>> {
        Box::pin(async move { self.enter() })
    }

    fn gate<'a>(
        &'a self,
        _model: &'a str,
        max_wait: Duration,
        _gone: &'a Cancel,
    ) -> Option<Wait<'a, Result<GateLease, Fault>>> {
        Some(Box::pin(async move {
            if self.queue.load(Ordering::SeqCst) {
                // Still queued after the longest wait: the busy refusal, as the server's holds give it.
                tokio::time::sleep(max_wait).await;
                return Err(Fault::default());
            }
            Ok(GateLease {
                header: Some("abc123".into()),
                release: self.count(),
            })
        }))
    }

    fn budget<'a>(&'a self, _model: &'a str, _gone: &'a Cancel) -> Wait<'a, Result<(), Fault>> {
        Box::pin(async { Ok(()) })
    }

    fn machine_target(&self, _role: &str) -> Option<Target> {
        self.machine_asked.store(true, Ordering::SeqCst);
        None
    }

    fn machine_ready<'a>(&'a self, _target: &'a Target) -> Wait<'a, Result<(), Fault>> {
        Box::pin(async { Ok(()) })
    }

    fn begin_turn(&self, _machine: &str) -> Leave {
        Leave::none()
    }

    fn diary(&self) -> bool {
        true
    }

    fn throttled(&self, _user: &str) -> bool {
        false
    }

    fn foreground(&self) -> Leave {
        Leave::none()
    }
}

struct Rig {
    holds: Arc<Counted>,
    registry: Registry,
    authority: Authority,
    admission: Arc<Admission>,
}

fn rig(ttl: Duration) -> Rig {
    let holds = Arc::new(Counted::default());
    let registry = Registry::with_timing(
        Arc::clone(&holds) as Arc<dyn Holds>,
        ttl,
        Duration::from_millis(50),
        Duration::from_secs(3),
    );
    let authority = Authority::new();
    registry.set_session(Some(Session {
        epoch: authority.epoch().to_owned(),
        incarnation: authority::NATIVE_INCARNATION,
    }));
    // Nothing listens at the base address and there is no token: a call to Node could only fail.
    let admission = Arc::new(
        Admission::with_authority("http://127.0.0.1:9", None, authority.clone())
            .unwrap()
            .with_latch(registry.clone()),
    );
    Rig {
        holds,
        registry,
        authority,
        admission,
    }
}

fn held(rig: &Rig) -> usize {
    rig.holds.held.load(Ordering::SeqCst)
}

#[tokio::test]
async fn a_lease_is_granted_renewed_and_given_back_without_node() {
    let rig = rig(Duration::from_millis(90));
    let lease = rig
        .admission
        .enter(Ask::Engine { model: "m" }, &Cancel::new())
        .await
        .unwrap();
    assert_eq!(
        lease.headers(),
        &[("x-noevia-lease".to_owned(), "abc123".to_owned())]
    );
    assert_eq!((rig.registry.size(), held(&rig)), (1, 2));
    // Renewed in process: it outlives several TTLs.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(lease.covered());
    assert_eq!(rig.registry.size(), 1);
    // A Node start (or none at all) neither grants nor ends this process's own latch.
    rig.authority.node_session("boot", 1).unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(lease.covered());
    assert!(!lease.lost().is_cancelled());
    lease.release().await;
    assert_eq!(
        (rig.registry.size(), held(&rig), rig.authority.held()),
        (0, 0, 0)
    );
}

#[tokio::test]
async fn the_gates_refusal_is_the_callers_refusal() {
    let rig = rig(Duration::from_millis(90));
    rig.holds.closed.store(true, Ordering::SeqCst);
    match rig.admission.enter_gate(Gate::Chat).await.err().unwrap() {
        GateRefusal::Refused(r) => {
            assert_eq!(
                (r.status, r.message.as_str(), r.code.as_deref()),
                (503, "A model is being tuned.", Some("inferenceMaintenance"))
            );
            assert_eq!(r.retry_after.as_deref(), Some("3"));
        }
        GateRefusal::NoAnswer => panic!("a refusal was expected"),
    }
    let refused = rig
        .admission
        .enter(Ask::Engine { model: "m" }, &Cancel::new())
        .await
        .err()
        .unwrap();
    assert_eq!(
        (refused.status, refused.message.as_str()),
        (503, "A model is being tuned.")
    );
    rig.holds.closed.store(false, Ordering::SeqCst);
    let lease = rig.admission.enter_gate(Gate::Diary).await.unwrap();
    assert_eq!((rig.registry.size(), held(&rig)), (1, 1));
    drop(lease);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        (rig.registry.size(), held(&rig), rig.authority.held()),
        (0, 0, 0)
    );
}

#[tokio::test]
async fn a_machines_turn_is_still_nodes_to_latch() {
    let rig = rig(Duration::from_millis(90));
    let ask = Ask::Machine {
        role: "smart",
        machine: "m1",
        model: "m",
    };
    // Node is not there: the busy refusal, as before, and this process's registry was not asked.
    let refused = rig
        .admission
        .enter(ask, &Cancel::new())
        .await
        .err()
        .unwrap();
    assert_eq!(refused.status, 503);
    assert!(!rig.holds.machine_asked.load(Ordering::SeqCst));
    assert_eq!(rig.authority.held(), 0);
}

#[tokio::test]
async fn a_caller_that_leaves_while_queued_holds_nothing() {
    let rig = rig(Duration::from_millis(90));
    rig.holds.queue.store(true, Ordering::SeqCst);
    // Cancelled while waiting in the engine's queue.
    let cancel = Cancel::new();
    let asking = tokio::spawn({
        let (admission, cancel) = (Arc::clone(&rig.admission), cancel.clone());
        async move {
            admission
                .enter(Ask::Engine { model: "m" }, &cancel)
                .await
                .err()
                .map(|r| r.status)
        }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(held(&rig), 1, "the maintenance count, while queued");
    cancel.cancel();
    assert_eq!(asking.await.unwrap(), Some(499));
    // Dropped (its request future went away) while waiting.
    let asking = tokio::spawn({
        let admission = Arc::clone(&rig.admission);
        async move {
            let _ = admission
                .enter(Ask::Engine { model: "m" }, &Cancel::new())
                .await;
        }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    asking.abort();
    let _ = asking.await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        (rig.registry.size(), held(&rig), rig.authority.held()),
        (0, 0, 0)
    );
}

#[tokio::test(start_paused = true)]
async fn a_wait_for_the_queue_that_times_out_holds_nothing() {
    let rig = rig(Duration::from_millis(90));
    rig.holds.queue.store(true, Ordering::SeqCst);
    let asking = tokio::spawn({
        let admission = Arc::clone(&rig.admission);
        async move {
            admission
                .enter(Ask::Engine { model: "m" }, &Cancel::new())
                .await
                .err()
                .map(|r| r.status)
        }
    });
    tokio::time::sleep(engine_admission::latch::MAX_WAIT - Duration::from_secs(1)).await;
    assert_eq!(held(&rig), 1, "the maintenance count, while queued");
    assert!(!asking.is_finished());
    // The longest wait (`MAX_WAIT_MS`) passes: the busy refusal, and the count is given back.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(asking.await.unwrap(), Some(503));
    assert_eq!(
        (rig.registry.size(), held(&rig), rig.authority.held()),
        (0, 0, 0)
    );
    // The queue is free again: the next ask is latched.
    rig.holds.queue.store(false, Ordering::SeqCst);
    let lease = rig
        .admission
        .enter(Ask::Engine { model: "m" }, &Cancel::new())
        .await
        .unwrap();
    assert_eq!((rig.registry.size(), held(&rig)), (1, 2));
    drop(lease);
}

#[tokio::test]
async fn a_latch_that_ended_is_a_lost_lease() {
    let rig = rig(Duration::from_millis(90));
    let lease = rig
        .admission
        .enter(Ask::Engine { model: "m" }, &Cancel::new())
        .await
        .unwrap();
    // The registry's session ends (as a retired start's does): every latch ends, the holder is told.
    rig.registry.set_session(None);
    assert_eq!((rig.registry.size(), held(&rig)), (0, 0));
    tokio::time::timeout(Duration::from_secs(2), lease.lost().cancelled())
        .await
        .expect("the lease is lost within a TTL");
    assert!(!lease.covered());
    drop(lease);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(rig.authority.held(), 0);
}
