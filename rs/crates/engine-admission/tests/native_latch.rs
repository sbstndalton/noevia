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
    /// These holds take a machine's turn themselves (noevia#3247 slice F).
    machines: AtomicBool,
    /// The machine registry cannot be read.
    unreadable: AtomicBool,
    /// The machine does not answer its readiness check until this is cleared.
    unready: AtomicBool,
    /// The readiness check never answers.
    stalled: AtomicBool,
    /// The turn cannot be counted.
    uncounted: AtomicBool,
    turns: Arc<AtomicUsize>,
}

impl Counted {
    fn count(&self) -> Leave {
        self.held.fetch_add(1, Ordering::SeqCst);
        let held = Arc::clone(&self.held);
        Leave::new(move || {
            held.fetch_sub(1, Ordering::SeqCst);
        })
    }

    /// What Node's native machines client throws when the front's registry gives no answer.
    fn unavailable() -> Fault {
        Fault {
            status: Some(503),
            message: Some("Inference machines are unavailable.".into()),
            public: None,
            code: Some("machinesUnavailable".into()),
        }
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

    fn machine_turns(&self) -> bool {
        self.machines.load(Ordering::SeqCst)
    }

    fn machine_target<'a>(&'a self, role: &'a str) -> Wait<'a, Result<Option<Target>, Fault>> {
        self.machine_asked.store(true, Ordering::SeqCst);
        Box::pin(async move {
            if self.unreadable.load(Ordering::SeqCst) {
                return Err(Self::unavailable());
            }
            Ok(
                (self.machines.load(Ordering::SeqCst) && role == "smart").then(|| Target {
                    machine: "m1".into(),
                    model: "m".into(),
                    place: None,
                    unready: None,
                }),
            )
        })
    }

    fn machine_ready<'a>(&'a self, _target: &'a Target) -> Wait<'a, Result<(), Fault>> {
        Box::pin(async move {
            if self.stalled.load(Ordering::SeqCst) {
                std::future::pending::<()>().await;
            }
            if self.unready.load(Ordering::SeqCst) {
                return Err(Fault {
                    status: None,
                    message: None,
                    public: Some("QA machine is unreachable.".into()),
                    code: Some("machineUnreachable".into()),
                });
            }
            Ok(())
        })
    }

    fn begin_turn<'a>(&'a self, _machine: &'a str) -> Wait<'a, Result<Leave, Fault>> {
        Box::pin(async move {
            if self.uncounted.load(Ordering::SeqCst) {
                return Err(Self::unavailable());
            }
            self.turns.fetch_add(1, Ordering::SeqCst);
            let turns = Arc::clone(&self.turns);
            Ok(Leave::new(move || {
                turns.fetch_sub(1, Ordering::SeqCst);
            }))
        })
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

const MACHINE: Ask<'static> = Ask::Machine {
    role: "smart",
    machine: "m1",
    model: "m",
};

fn turns(rig: &Rig) -> usize {
    rig.holds.turns.load(Ordering::SeqCst)
}

/// noevia#3247 slice F: holds that take a machine's turn themselves are asked in this process, with no
/// Node at all (nothing listens at the base address, there is no token and no Node session).
#[tokio::test]
async fn a_machines_turn_is_latched_here_when_the_holds_take_it() {
    let rig = rig(Duration::from_millis(90));
    rig.holds.machines.store(true, Ordering::SeqCst);
    let lease = rig.admission.enter(MACHINE, &Cancel::new()).await.unwrap();
    assert!(
        lease.headers().is_empty(),
        "a machine's turn has no queue lease"
    );
    assert_eq!((rig.registry.size(), turns(&rig), held(&rig)), (1, 1, 0));
    // A second holder counts its own turn; giving one back leaves the other's.
    let second = rig.admission.enter(MACHINE, &Cancel::new()).await.unwrap();
    assert_eq!((rig.registry.size(), turns(&rig)), (2, 2));
    lease.release().await;
    assert_eq!((rig.registry.size(), turns(&rig)), (1, 1));
    // The lease renews itself: well past one TTL it still holds its turn.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!((rig.registry.size(), turns(&rig)), (1, 1));
    assert!(second.covered());
    drop(second);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        (rig.registry.size(), turns(&rig), rig.authority.held()),
        (0, 0, 0)
    );
}

#[tokio::test]
async fn a_machines_turn_refused_here_holds_nothing_and_is_not_asked_of_node() {
    let rig = rig(Duration::from_millis(90));
    rig.holds.machines.store(true, Ordering::SeqCst);
    let ask = |machine: &'static str, model: &'static str| Ask::Machine {
        role: "smart",
        machine,
        model,
    };
    let refused = |r: Result<engine_admission::Lease, engine_admission::Refused>| r.err().unwrap();
    // The assignment moved since the caller read it: another machine, another model.
    for moved in [ask("other", "m"), ask("m1", "other")] {
        let r = refused(rig.admission.enter(moved, &Cancel::new()).await);
        assert_eq!((r.status, r.code.as_deref()), (409, None));
        assert_eq!(r.message, "The model is busy. Try again shortly.");
    }
    // Only the Smart role runs research.
    let r = refused(
        rig.admission
            .enter(
                Ask::Machine {
                    role: "fast",
                    machine: "m1",
                    model: "m",
                },
                &Cancel::new(),
            )
            .await,
    );
    assert_eq!(
        (r.status, r.message.as_str()),
        (400, "Only the Smart role runs research.")
    );
    // The machine is not ready: its words and code.
    rig.holds.unready.store(true, Ordering::SeqCst);
    let r = refused(rig.admission.enter(MACHINE, &Cancel::new()).await);
    assert_eq!(
        (r.status, r.message.as_str(), r.code.as_deref()),
        (
            409,
            "QA machine is unreachable.",
            Some("machineUnreachable")
        )
    );
    rig.holds.unready.store(false, Ordering::SeqCst);
    // The turn cannot be counted: the busy words, the registry's code.
    rig.holds.uncounted.store(true, Ordering::SeqCst);
    let r = refused(rig.admission.enter(MACHINE, &Cancel::new()).await);
    assert_eq!(
        (r.status, r.message.as_str(), r.code.as_deref()),
        (
            503,
            "The model is busy. Try again shortly.",
            Some("machinesUnavailable")
        )
    );
    rig.holds.uncounted.store(false, Ordering::SeqCst);
    // The registry cannot be read: the same.
    rig.holds.unreadable.store(true, Ordering::SeqCst);
    let r = refused(rig.admission.enter(MACHINE, &Cancel::new()).await);
    assert_eq!(
        (r.status, r.code.as_deref()),
        (503, Some("machinesUnavailable"))
    );
    assert_eq!(
        (rig.registry.size(), turns(&rig), rig.authority.held()),
        (0, 0, 0),
        "no refusal left anything held"
    );
}

#[tokio::test]
async fn a_caller_that_leaves_during_the_readiness_check_counts_no_turn() {
    let rig = rig(Duration::from_millis(90));
    rig.holds.machines.store(true, Ordering::SeqCst);
    rig.holds.stalled.store(true, Ordering::SeqCst);
    let cancel = Cancel::new();
    let asking = tokio::spawn({
        let (admission, cancel) = (Arc::clone(&rig.admission), cancel.clone());
        async move {
            admission
                .enter(MACHINE, &cancel)
                .await
                .err()
                .map(|r| r.status)
        }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    cancel.cancel();
    assert_eq!(asking.await.unwrap(), Some(499));
    let asking = tokio::spawn({
        let admission = Arc::clone(&rig.admission);
        async move {
            let _ = admission.enter(MACHINE, &Cancel::new()).await;
        }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    asking.abort();
    let _ = asking.await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        (rig.registry.size(), turns(&rig), rig.authority.held()),
        (0, 0, 0)
    );
}

#[tokio::test]
async fn a_machine_lease_whose_latch_ended_is_lost_and_its_turn_given_back() {
    let rig = rig(Duration::from_millis(90));
    rig.holds.machines.store(true, Ordering::SeqCst);
    let lease = rig.admission.enter(MACHINE, &Cancel::new()).await.unwrap();
    assert_eq!(turns(&rig), 1);
    rig.registry.set_session(None);
    assert_eq!((rig.registry.size(), turns(&rig)), (0, 0));
    tokio::time::timeout(Duration::from_secs(2), lease.lost().cancelled())
        .await
        .expect("the lease is lost within a TTL");
    drop(lease);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!((turns(&rig), rig.authority.held()), (0, 0));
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
