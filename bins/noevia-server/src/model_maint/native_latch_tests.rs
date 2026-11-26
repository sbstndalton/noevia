//! Slice F scenarios through the real path: `Maint::acquire` -> `Hold` -> release, with the switch off, on and
//! eligible, on and not eligible, and a Node that registers while a hold is latched here. The fake Node counts
//! every request it is sent: the latch in this process must send it none. Synthetic only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use super::super::{lease, node_lease::NodeLeases, HoldError, HoldRefusal, Maint};
use super::*;
use std::sync::Mutex as StdMutex;

const TOKEN: &str = "synthetic-store-token-0123456789abcdef";
const NODE_LEASE: &str = "0123456789abcdef0123456789abcdef";

type Seen = Arc<StdMutex<Vec<String>>>;

/// A Node that grants its latch and records every request as `METHOD path`.
async fn fake_node() -> (u16, Seen) {
    use axum::{
        body::Body,
        http::{Request, Response},
    };
    let seen: Seen = Arc::new(StdMutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let log = Arc::clone(&seen);
    let app = axum::Router::new().fallback(move |r: Request<Body>| {
        let log = Arc::clone(&log);
        async move {
            let (method, path) = (r.method().as_str().to_owned(), r.uri().path().to_owned());
            log.lock().unwrap().push(format!("{method} {path}"));
            let answer = |status: u16, body: String| {
                Response::builder()
                    .status(status)
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap()
            };
            match (method.as_str(), path.as_str()) {
                ("POST", PREFIX) => answer(
                    201,
                    json!({"lease": NODE_LEASE, "generation": 1, "ttlMs": 180_000, "renewMs": 10_000, "hardMs": 86_400_000})
                        .to_string(),
                ),
                ("POST", p) if p.ends_with("/renew") => answer(200, "{}".into()),
                ("POST" | "DELETE", p) if p.starts_with(PREFIX) => answer(204, String::new()),
                _ => answer(404, json!({"error": "Not found"}).to_string()),
            }
        }
    });
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (port, seen)
}

/// A port nothing listens on.
async fn dead_port() -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    port
}

fn lookup(port: u16, extra: &[(&str, &str)]) -> Result<Maint, String> {
    let mut env = vec![
        ("MODEL_MANAGER_KIND".to_owned(), "llamacpp".to_owned()),
        (
            "MODEL_MANAGER_BASE_URL".to_owned(),
            format!("http://127.0.0.1:{port}/v1"),
        ),
        (
            "NOEVIA_LEGACY_UPSTREAM".to_owned(),
            format!("http://127.0.0.1:{port}"),
        ),
        ("NOEVIA_PROJECT_STORE_TOKEN".to_owned(), TOKEN.to_owned()),
    ];
    for (k, v) in extra {
        env.push(((*k).to_owned(), (*v).to_owned()));
    }
    let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let engine = Arc::new(server_stats::Engine::from_lookup(&get).unwrap());
    let sizing = Arc::new(crate::model_sizing::Sizing::from_lookup(
        engine.kind(),
        Arc::clone(&engine),
        &get,
    ));
    Maint::from_lookup(engine.kind(), &engine, sizing, &get)
}

/// A front whose Node (if any) is at `port`. `no_node`: `None` is the switch off; `Some(f)` is the switch on
/// with `f` standing for "started without Node, with its own admission latch installed".
fn maint(port: u16, no_node: Option<bool>) -> (Arc<Maint>, Option<Latch>) {
    let mut m = lookup(port, &[]).unwrap();
    let mut latch = None;
    if let Some(no_node) = no_node {
        let native = over_authority(&m.authority, move || no_node);
        latch = Some(native.latch.clone());
        m.node = Arc::new(
            NodeLeases::new(Some(&format!("http://127.0.0.1:{port}")), Some(TOKEN))
                .unwrap()
                .with_native(native),
        );
    }
    (Arc::new(m), latch)
}

async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..400 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

fn lease_calls(seen: &Seen) -> Vec<String> {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|l| l.contains(PREFIX))
        .cloned()
        .collect()
}

const LONG: Duration = Duration::from_secs(600);

#[test]
fn the_switch_is_strict_and_off_by_default() {
    for off in [None, Some(""), Some("0")] {
        let extra: Vec<(&str, &str)> = off.map(|v| (SWITCH, v)).into_iter().collect();
        let m = lookup(9, &extra).unwrap();
        assert!(!format!("{:?}", m.node).contains("native: true"), "{off:?}");
        assert!(!m.node.latches_here());
    }
    let on = lookup(9, &[(SWITCH, "1")]).unwrap();
    assert!(format!("{:?}", on.node).contains("native: true"));
    // On, but this front was not started without Node: Node's latch is still the one asked.
    assert!(!on.node.latches_here());
    // On and started without Node, but its own admission latch is not installed (no test installs the
    // process's one): an inference would not be counted, so Node's latch is still the one asked.
    let alone = lookup(9, &[(SWITCH, "1"), (crate::config::FRONT_ONLY, "1")]).unwrap();
    assert!(!alone.node.latches_here());
    for bad in ["true", "on", "rust", "2", " 1", "1 ", "01", "secret-val"] {
        let err = lookup(9, &[(SWITCH, bad)]).unwrap_err();
        assert!(err.contains(SWITCH) && !err.contains("secret-val"), "{err}");
    }
}

#[tokio::test]
async fn off_the_hold_asks_nodes_latch_exactly_as_before() {
    let (port, seen) = fake_node().await;
    let (m, _) = maint(port, None);
    let hold = m.acquire("QA reload", LONG, false).await.unwrap();
    assert_eq!(lease_calls(&seen).len(), 1);
    assert!(lease_calls(&seen)[0] == format!("POST {PREFIX}"));
    hold.release().await;
    until("Node's latch given back", || {
        lease_calls(&seen).contains(&format!("DELETE {PREFIX}/{NODE_LEASE}"))
    })
    .await;
    // Without Node there is no hold: fails closed, as before.
    let (m, _) = maint(dead_port().await, None);
    let refused = m.acquire("QA reload", LONG, false).await.unwrap_err();
    assert!(matches!(refused, HoldError::NodeUnavailable), "{refused:?}");
    assert!(!m.authority.held() && !m.local_held());
}

#[tokio::test]
async fn on_and_not_eligible_the_hold_asks_nodes_latch_exactly_as_before() {
    let (port, seen) = fake_node().await;
    let (m, latch) = maint(port, Some(false));
    let hold = m.acquire("QA reload", LONG, false).await.unwrap();
    assert_eq!(lease_calls(&seen), vec![format!("POST {PREFIX}")]);
    assert_eq!(latch.as_ref().unwrap().size(), 0);
    hold.release().await;
    until("Node's latch given back", || {
        lease_calls(&seen).contains(&format!("DELETE {PREFIX}/{NODE_LEASE}"))
    })
    .await;
    let (m, _) = maint(dead_port().await, Some(false));
    let refused = m.acquire("QA reload", LONG, false).await.unwrap_err();
    assert!(matches!(refused, HoldError::NodeUnavailable), "{refused:?}");
}

#[tokio::test]
async fn on_and_eligible_the_hold_is_latched_here_and_node_is_sent_nothing() {
    let (port, seen) = fake_node().await;
    let (m, latch) = maint(port, Some(true));
    let latch = latch.unwrap();
    assert!(m.node.latches_here());
    let hold = m.acquire("QA reload", LONG, false).await.unwrap();
    assert_eq!(latch.size(), 1);
    assert!(m.authority.held() && m.local_held());
    assert!(hold.covers(Duration::ZERO));
    // The exclusion is the authority's, unchanged: no inference beside the hold, in the holder's words.
    assert_eq!(
        m.authority.enter_inference().err().as_deref(),
        Some("QA reload")
    );
    // One at a time.
    assert!(matches!(
        m.acquire("another", LONG, false).await.unwrap_err(),
        HoldError::Busy
    ));
    hold.release().await;
    until("the latch given back", || {
        latch.size() == 0 && !m.authority.held()
    })
    .await;
    assert!(!m.local_held() && !latch.recovery_owed() && !m.authority.recovery_pending());
    // And again, with a run's cap; an inference may run in between.
    drop(m.authority.enter_inference().unwrap());
    let hold = m
        .acquire_for_run("QA calibration", Duration::from_secs(2 * 3600))
        .await
        .unwrap();
    hold.release().await;
    until("the second latch given back", || latch.size() == 0).await;
    let over = m
        .acquire_for_run("QA calibration", Duration::from_secs(24 * 3600 + 1))
        .await
        .unwrap_err();
    assert!(matches!(over, HoldRefusal::OverLimit), "{over:?}");
    assert!(
        seen.lock().unwrap().is_empty(),
        "{:?}",
        seen.lock().unwrap()
    );
}

#[tokio::test]
async fn on_and_eligible_a_hold_needs_no_node_at_all() {
    let (m, latch) = maint(dead_port().await, Some(true));
    let hold = m.acquire("QA reload", LONG, false).await.unwrap();
    assert_eq!(latch.as_ref().unwrap().size(), 1);
    hold.release().await;
    until("the latch given back", || {
        latch.as_ref().unwrap().size() == 0 && !m.authority.held()
    })
    .await;
}

#[tokio::test]
async fn a_running_inference_refuses_the_hold_before_anything_is_latched() {
    let (port, seen) = fake_node().await;
    let (m, latch) = maint(port, Some(true));
    let running = m.authority.enter_inference().unwrap();
    let refused = m.acquire("QA reload", LONG, false).await.unwrap_err();
    assert!(matches!(refused, HoldError::Busy), "{refused:?}");
    assert_eq!(latch.as_ref().unwrap().size(), 0);
    assert!(!m.authority.held() && !m.local_held());
    drop(running);
    let hold = m.acquire("QA reload", LONG, false).await.unwrap();
    hold.release().await;
    assert!(seen.lock().unwrap().is_empty());
}

/// The hold keeps being renewed here (the authority's lease and the latch) past Core's 180 s TTL.
#[tokio::test]
async fn a_long_hold_is_renewed_here_past_the_ttl() {
    let (m, latch) = maint(dead_port().await, Some(true));
    let latch = latch.unwrap();
    let hold = m.acquire("QA reload", LONG, false).await.unwrap();
    tokio::time::pause();
    for _ in 0..80 {
        tokio::time::advance(Duration::from_secs(5)).await;
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    }
    assert!(m.authority.held(), "the authority's lease was not renewed");
    assert_eq!(latch.size(), 1, "the latch was not renewed");
    assert!(!latch.recovery_owed());
    tokio::time::resume();
    hold.release().await;
    until("the latch given back", || latch.size() == 0).await;
}

/// A Node start that registers while a hold is latched here: the authority fences the hold (it covers nothing
/// further), the new Node is told the front still holds, and from then on Node's latch is the one asked.
#[tokio::test]
async fn a_node_that_registers_fences_the_hold_and_takes_the_latch_back() {
    let (port, seen) = fake_node().await;
    let (m, latch) = maint(port, Some(true));
    let latch = latch.unwrap();
    let hold = m.acquire("QA reload", LONG, false).await.unwrap();
    assert!(hold.covers(Duration::ZERO) && seen.lock().unwrap().is_empty());
    let session = m.authority.node_session("synthetic-boot", 1).unwrap();
    assert!(session.front_held, "the new Node must keep chat closed");
    assert!(!hold.covers(Duration::ZERO), "a fenced hold covers nothing");
    assert!(m.authority.node_registered() && !m.node.latches_here());
    assert!(m.authority.enter_inference().is_err());
    // The latch taken here is given back here; Node is not asked about a latch it never granted.
    hold.release().await;
    until("the latch given back", || latch.size() == 0).await;
    assert!(!seen
        .lock()
        .unwrap()
        .iter()
        .any(|l| l.starts_with("DELETE") && !l.contains("/recovery/") && !l.contains(NODE_LEASE)));
    // A recovery is owed, so nothing new is admitted, and the repair's hold asks Node again.
    assert!(m.authority.recovery_pending());
    assert!(matches!(
        m.acquire("QA reload", LONG, false).await.unwrap_err(),
        HoldError::Busy
    ));
    let repair = m.acquire_recovery("QA repair", LONG).await.unwrap();
    assert!(
        lease_calls(&seen).contains(&format!("POST {PREFIX}")),
        "{:?}",
        lease_calls(&seen)
    );
    assert!(lease_calls(&seen)
        .iter()
        .any(|l| l.starts_with(&format!("POST {PREFIX}/recovery/"))));
    assert_eq!(latch.size(), 0);
    repair.release().await;
}

/// The production hold: Node's `holdLocal` for a process whose inferences the authority counts.
#[test]
fn the_production_hold_and_barrier_close_what_nodes_did() {
    let authority = lease::Authority::new();
    let native = over_authority(&authority, || true);
    let ask = |body: &str| native.latch.handle("POST", PREFIX, Some(body)).unwrap();
    let running = authority.enter_inference().unwrap();
    let busy = ask("{}");
    assert_eq!(
        (busy.status, busy.body.unwrap()),
        (409, json!({"error": BUSY, "chatActive": true}))
    );
    // A recovery is not kept waiting by an inference that is ending (lease.rs try_recovery).
    let repair = ask(r#"{"recovery":true}"#);
    assert_eq!(repair.status, 201);
    let held = ask("{}");
    assert_eq!(held.body.unwrap()["chatActive"], json!(false));
    drop(running);
    let id = repair.body.unwrap()["lease"].as_str().unwrap().to_owned();
    assert_eq!(
        native
            .latch
            .handle("DELETE", &format!("{PREFIX}/{id}"), None)
            .unwrap()
            .status,
        204
    );
    // A recovery required at the latch closes this front's inference admission, at the authority.
    assert!(!authority.recovery_pending());
    let t = "a".repeat(32);
    assert_eq!(
        native
            .latch
            .handle("POST", &format!("{PREFIX}/recovery/{t}"), None)
            .unwrap()
            .status,
        204
    );
    assert!(authority.recovery_pending() && authority.enter_inference().is_err());
    assert_eq!(ask("{}").status, 409);
    assert_eq!(ask(r#"{"recovery":true}"#).status, 201);
    // Eligibility ends for good once a Node start registers.
    assert!((native.eligible)());
    authority.node_session("synthetic-boot", 1).unwrap();
    assert!(!(native.eligible)());
}
