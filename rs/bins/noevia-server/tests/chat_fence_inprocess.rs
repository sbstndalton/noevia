//! Chat executor slice 2: the front's own turn-fence calls (`Owner::mint`, `Owner::revoke_in_process`), the
//! Node-absent notifier and acknowledgement, and the revoke path of `App` under `NOEVIA_RUST_APPROVAL_REVOKE`.
//!
//! Security-critical (the turn fence and revoke ordering), so these keep PARITY with the Node-called routes:
//! the same script run through `POST /v1/turn-fence/*` and through the in-process calls must leave the same
//! fence state. Synthetic qa-* ids only; Node is a closed port or a stand-in.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use noevia_server::node_presence::NodePresence;
use noevia_server::project_store::TOKEN_HEADER;
use noevia_server::turn_fence_routes::{self as routes, Notifier, Owner, WINDOW};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

const TOKEN: &str = "synthetic-turn-fence-store-secret-0000";
const NODE_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TURN_1: &str = "11111111111111111111111111111111";
const TURN_2: &str = "22222222222222222222222222222222";
const TURN_3: &str = "33333333333333333333333333333333";
const WALL: i64 = 1_800_000_000_000;
const USER: &str = "qa-user";

fn router(o: Arc<Owner>) -> Router {
    routes::router(o, |h| {
        h.get(TOKEN_HEADER).map(|v| v.as_bytes()) == Some(TOKEN.as_bytes())
    })
}

async fn post(r: &Router, op: &str, body: Value) -> (StatusCode, Value) {
    let res = r
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/v1/turn-fence/{op}"))
                .header(TOKEN_HEADER, TOKEN)
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let s = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (s, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn route_start(r: &Router, chat: &str, turn: &str) -> String {
    let (s, v) = post(
        r,
        "start",
        json!({"user": USER, "chat": chat, "turn": turn, "node": NODE_A}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    v["token"].as_str().unwrap().to_owned()
}

async fn route_open(r: &Router, chat: &str, token: &str, approved_at: Option<i64>) -> bool {
    let mut body = json!({"user": USER, "chat": chat, "token": token, "node": NODE_A});
    if let Some(at) = approved_at {
        body["approvedAt"] = json!(at);
    }
    let (s, v) = post(r, "check", body).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    v["open"].as_bool().unwrap()
}

type Closed = Arc<Mutex<Vec<(String, Option<String>)>>>;

fn acking(seen: Closed) -> Notifier {
    Notifier::custom(move |user, chat| {
        seen.lock().unwrap().push((user, chat));
        Box::pin(async { true })
    })
}

fn stalled() -> Notifier {
    Notifier::custom(|_, _| Box::pin(std::future::pending()))
}

fn owner(n: Notifier) -> Arc<Owner> {
    Arc::new(Owner::without_startup_gate(n, Arc::new(|| WALL)))
}

/// A port nothing listens on.
async fn dead_authority() -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap().to_string();
    drop(l);
    a
}

// ---- parity: the front's own start/revoke leave the state Node's calls would -------------------------------

/// The same script through the routes (Node's calls) and through `mint` / `revoke_in_process` (the front's own)
/// must give the same token relations and the same open/closed answers for every token afterwards.
#[tokio::test]
async fn mint_and_revoke_in_process_match_the_routes() {
    let via_routes = owner(acking(Arc::default()));
    let rr = router(Arc::clone(&via_routes));
    let own = owner(acking(Arc::default()));
    let ro = router(Arc::clone(&own)); // only to ask `check` of the in-process owner

    // chat A: turn 1, a retry of turn 1, then turn 2 supersedes; chat B: turn 1.
    let r_a1 = route_start(&rr, "qa-a", TURN_1).await;
    let r_a1_retry = route_start(&rr, "qa-a", TURN_1).await;
    let r_a2 = route_start(&rr, "qa-a", TURN_2).await;
    let r_b1 = route_start(&rr, "qa-b", TURN_1).await;
    let m_a1 = own.mint(USER, "qa-a", TURN_1).await.unwrap();
    let m_a1_retry = own.mint(USER, "qa-a", TURN_1).await.unwrap();
    let m_a2 = own.mint(USER, "qa-a", TURN_2).await.unwrap();
    let m_b1 = own.mint(USER, "qa-b", TURN_1).await.unwrap();
    // The same relations between the tokens...
    assert_eq!(r_a1 == r_a1_retry, m_a1 == m_a1_retry);
    assert!(m_a1 == m_a1_retry, "same turn again: same token");
    assert!(m_a1 != m_a2 && m_a1 != m_b1 && m_a2 != m_b1);
    assert!(r_a1 != r_a2 && r_a1 != r_b1);
    // ...32 lowercase hex like core's...
    for t in [&m_a1, &m_a2, &m_b1] {
        assert!(noevia_server::turn_fence::is_token(t), "{t}");
    }
    // ...and the same answers: only the newest of a chat is open.
    for (label, rr_ans, ro_ans) in [
        (
            "superseded a1",
            route_open(&rr, "qa-a", &r_a1, None).await,
            route_open(&ro, "qa-a", &m_a1, None).await,
        ),
        (
            "newest a2",
            route_open(&rr, "qa-a", &r_a2, None).await,
            route_open(&ro, "qa-a", &m_a2, None).await,
        ),
        (
            "b1",
            route_open(&rr, "qa-b", &r_b1, None).await,
            route_open(&ro, "qa-b", &m_b1, None).await,
        ),
    ] {
        assert_eq!(rr_ans, ro_ans, "{label}");
    }
    assert!(!route_open(&ro, "qa-a", &m_a1, None).await);
    assert!(route_open(&ro, "qa-a", &m_a2, None).await);
    // A token of another chat or account is never open for this one.
    assert!(!route_open(&ro, "qa-b", &m_a2, None).await);
    assert_eq!(via_routes.size(), own.size());

    // Held approvals answered before a revoke lapse; one answered after it stands. Per chat, then account-wide.
    let before = WALL - 1_000;
    for (r, tok_a, tok_b) in [(&rr, &r_a2, &r_b1), (&ro, &m_a2, &m_b1)] {
        assert!(route_open(r, "qa-a", tok_a, Some(before)).await);
        assert!(route_open(r, "qa-b", tok_b, Some(before)).await);
    }
    let (s, v) = post(
        &rr,
        "revoke",
        json!({"user": USER, "chat": "qa-a", "node": NODE_A}),
    )
    .await;
    assert_eq!((s, &v["revoked"]), (StatusCode::OK, &json!(true)));
    assert!(own.revoke_in_process(USER, Some("qa-a")).await);
    for (r, tok_a, tok_b) in [(&rr, &r_a2, &r_b1), (&ro, &m_a2, &m_b1)] {
        assert!(
            !route_open(r, "qa-a", tok_a, Some(before)).await,
            "revoked chat: held lapses"
        );
        assert!(
            route_open(r, "qa-b", tok_b, Some(before)).await,
            "other chat untouched"
        );
        assert!(
            route_open(r, "qa-a", tok_a, None).await,
            "the turn itself is still the newest: only held approvals lapse"
        );
    }
    let (s, _) = post(
        &rr,
        "revoke",
        json!({"user": USER, "chat": null, "node": NODE_A}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(own.revoke_in_process(USER, None).await);
    for (r, tok_b) in [(&rr, &r_b1), (&ro, &m_b1)] {
        assert!(
            !route_open(r, "qa-b", tok_b, Some(before)).await,
            "account-wide revoke lapses every chat's held approvals"
        );
    }
    // Another account is never touched.
    let (_, v) = post(
        &ro,
        "check",
        json!({"user": "qa-other", "chat": "qa-b", "token": m_b1, "node": NODE_A}),
    )
    .await;
    assert_eq!(v["open"], json!(false), "no cross-tenant token");
}

#[tokio::test]
async fn the_front_s_own_calls_refuse_what_the_routes_refuse() {
    let o = owner(acking(Arc::default()));
    let long = "c".repeat(401);
    let upper = "A".repeat(32);
    let ok_long = "c".repeat(400);
    let cases: Vec<(&str, &str, &str)> = vec![
        ("", "qa-chat", TURN_1),
        ("qa-\nuser", "qa-chat", TURN_1),
        (USER, "", TURN_1),
        (USER, "qa/chat", TURN_1),
        (USER, "///", TURN_1),
        (USER, "qa-ch\u{e9}t", TURN_1),
        (USER, &long, TURN_1),
        (USER, "qa-chat", "1234"),
        (USER, "qa-chat", &upper),
    ];
    for (u, c, t) in cases {
        assert!(o.mint(u, c, t).await.is_none(), "{u:?} {c:?} {t:?}");
    }
    assert_eq!(o.size(), 0, "nothing minted for a refused request");
    assert!(o.mint(USER, &ok_long, TURN_1).await.is_some());
    assert!(!o.revoke_in_process("", None).await);
    assert!(!o.revoke_in_process(USER, Some("")).await);
    assert!(!o.revoke_in_process(USER, Some("qa/chat")).await);
}

#[tokio::test]
async fn an_in_process_mint_never_wipes_the_turns_as_a_node_change_does() {
    let o = owner(acking(Arc::default()));
    let r = router(Arc::clone(&o));
    let node_token = route_start(&r, "qa-n", TURN_1).await;
    let own = o.mint(USER, "qa-own", TURN_1).await.unwrap();
    // Node's turn is still the newest: the front's own start is not a Node process change.
    assert!(route_open(&r, "qa-n", &node_token, None).await);
    assert!(route_open(&r, "qa-own", &own, None).await);
}

// ---- ack-or-wait ------------------------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_superseding_mint_waits_for_node_s_ack_or_the_window() {
    // An open answer is on record for the chat (a check was answered open).
    let o = owner(stalled());
    let r = router(Arc::clone(&o));
    let t1 = route_start(&r, "qa-a", TURN_1).await;
    assert!(route_open(&r, "qa-a", &t1, None).await);
    let began = tokio::time::Instant::now();
    let t2 = o.mint(USER, "qa-a", TURN_2).await.unwrap();
    assert!(
        began.elapsed() >= WINDOW - Duration::from_millis(1),
        "a stalled Node: the window is waited out, {:?}",
        began.elapsed()
    );
    assert!(began.elapsed() <= routes::ROUTE_TIMEOUT);
    assert!(route_open(&r, "qa-a", &t2, None).await);
    assert!(!route_open(&r, "qa-a", &t1, None).await);

    // A Node that acknowledges ends the wait at once, and is told which chat closed.
    let seen = Arc::new(Mutex::new(Vec::new()));
    let o = owner(acking(Arc::clone(&seen)));
    let r = router(Arc::clone(&o));
    let t1 = route_start(&r, "qa-a", TURN_1).await;
    assert!(route_open(&r, "qa-a", &t1, None).await);
    let began = tokio::time::Instant::now();
    assert!(o.mint(USER, "qa-a", TURN_3).await.is_some());
    assert!(began.elapsed() < Duration::from_millis(100));
    assert_eq!(
        *seen.lock().unwrap(),
        vec![(USER.to_owned(), Some("qa-a".to_owned()))]
    );
}

#[tokio::test(start_paused = true)]
async fn a_revoke_in_process_is_confirmed_only_after_the_ack_or_the_window() {
    let o = owner(stalled());
    let r = router(Arc::clone(&o));
    let t = route_start(&r, "qa-a", TURN_1).await;
    assert!(route_open(&r, "qa-a", &t, None).await);
    let began = tokio::time::Instant::now();
    assert!(o.revoke_in_process(USER, Some("qa-a")).await);
    assert!(
        began.elapsed() >= WINDOW - Duration::from_millis(1),
        "Node trust may still stand for the window: {:?}",
        began.elapsed()
    );
    // The revoke itself was recorded before the wait began.
    assert!(!route_open(&r, "qa-a", &t, Some(WALL - 1)).await);
}

// ---- fence ownership word and the restart floor -------------------------------------------------------------

async fn headers_of(r: &Router, op: &str, body: Value) -> (StatusCode, Option<String>) {
    let res = r
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/v1/turn-fence/{op}"))
                .header(TOKEN_HEADER, TOKEN)
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let word = res
        .headers()
        .get(routes::OWNER_HEADER)
        .map(|v| v.to_str().unwrap().to_owned());
    (res.status(), word)
}

/// Core drops its revoke copy only when it has heard this word. A front that does not own the fences (the
/// switch is off here) must never say it: core-on + front-off keeps core's copy.
#[tokio::test]
async fn only_an_owning_front_says_so_on_every_answer() {
    for owning in [false, true] {
        let o = Owner::without_startup_gate(acking(Arc::default()), Arc::new(|| WALL));
        let o = Arc::new(if owning { o.owning_fences() } else { o });
        let r = router(o);
        let want = owning.then(|| "1".to_owned());
        let (s, w) = headers_of(
            &r,
            "start",
            json!({"user": USER, "chat": "qa-a", "turn": TURN_1, "node": NODE_A}),
        )
        .await;
        assert_eq!(
            (s, w),
            (StatusCode::OK, want.clone()),
            "start owning={owning}"
        );
        let (s, w) = headers_of(
            &r,
            "check",
            json!({"user": USER, "chat": "qa-a", "token": TURN_1, "node": NODE_A}),
        )
        .await;
        assert_eq!(
            (s, w),
            (StatusCode::OK, want.clone()),
            "check owning={owning}"
        );
        let (s, w) = headers_of(
            &r,
            "revoke",
            json!({"user": USER, "chat": null, "node": NODE_A}),
        )
        .await;
        assert_eq!(
            (s, w),
            (StatusCode::OK, want.clone()),
            "revoke owning={owning}"
        );
        // A refused request is still the owner's answer (core reads the latest word it hears).
        let (s, w) = headers_of(&r, "check", json!({"nope": 1})).await;
        assert_eq!(
            (s, w),
            (StatusCode::BAD_REQUEST, want),
            "bad owning={owning}"
        );
    }
}

/// A restart loses every revoke record: the floor starts at the front's start time, so a held approval answered
/// before this process started lapses, and one answered after it stands. Without ownership (switch off) nothing
/// changes: no floor.
#[tokio::test]
async fn after_a_restart_the_revoke_floor_starts_at_the_front_s_start_time() {
    use std::sync::atomic::AtomicI64;
    for owning in [false, true] {
        let clock = Arc::new(AtomicI64::new(WALL));
        let wall = Arc::clone(&clock);
        let o = Owner::without_startup_gate(
            acking(Arc::default()),
            Arc::new(move || wall.load(Ordering::SeqCst)),
        );
        let o = Arc::new(if owning { o.owning_fences() } else { o });
        let r = router(Arc::clone(&o));
        let t = o.mint(USER, "qa-a", TURN_1).await.unwrap();
        clock.store(WALL + 5_000, Ordering::SeqCst);
        // Answered before the front started (the revoke that should have lapsed it could be lost with the restart).
        assert_eq!(
            route_open(&r, "qa-a", &t, Some(WALL - 1_000)).await,
            !owning,
            "owning={owning}: a pre-start answer lapses only under the floor"
        );
        assert!(!route_open(&r, "qa-a", &t, Some(WALL)).await == owning);
        // Answered after the start: stands.
        assert!(route_open(&r, "qa-a", &t, Some(WALL + 1_000)).await);
        // The turn itself (no held time) is unaffected.
        assert!(route_open(&r, "qa-a", &t, None).await);
    }
}

// ---- Node absent -------------------------------------------------------------------------------------------

/// An empty process table (sbstndalton/noevia#3274): the build host's processes are not the container's.
fn no_procs() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("qa-chat-fence-procs-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_notifier_counts_a_provably_absent_node_as_acknowledged() {
    let inner_calls = Arc::new(AtomicUsize::new(0));
    let counted = {
        let c = Arc::clone(&inner_calls);
        Notifier::custom(move |_, _| {
            c.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { false })
        })
    };
    // Node gone for the whole settle time: acknowledged without asking.
    let gone = Arc::new(NodePresence::with_settle(
        &dead_authority().await,
        Duration::from_millis(100),
        &no_procs(),
    ));
    let owner_gone = owner(counted.clone().with_node_absent(Arc::clone(&gone)));
    let r = router(Arc::clone(&owner_gone));
    let t = route_start(&r, "qa-a", TURN_1).await;
    assert!(route_open(&r, "qa-a", &t, None).await);
    // Before the settle time nothing is proven: the inner notifier is asked (and, never acking, the window is
    // waited out).
    let began = std::time::Instant::now();
    assert!(owner_gone.mint(USER, "qa-a", TURN_2).await.is_some());
    assert!(began.elapsed() >= Duration::from_millis(1_900));
    assert_eq!(inner_calls.load(Ordering::SeqCst), 1);
    // After it: no wait, the inner notifier is not asked again.
    tokio::time::sleep(Duration::from_millis(150)).await;
    let t = route_start(&r, "qa-a", TURN_3).await;
    assert!(route_open(&r, "qa-a", &t, None).await);
    let began = std::time::Instant::now();
    assert!(owner_gone.revoke_in_process(USER, Some("qa-a")).await);
    assert!(began.elapsed() < Duration::from_millis(500));
    assert_eq!(inner_calls.load(Ordering::SeqCst), 1);

    // A Node that is listening is never treated as absent, however long it takes to answer.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let present = Arc::new(NodePresence::with_settle(
        &listener.local_addr().unwrap().to_string(),
        Duration::ZERO,
        &no_procs(),
    ));
    inner_calls.store(0, Ordering::SeqCst);
    let owner_present = owner(counted.with_node_absent(present));
    let r = router(Arc::clone(&owner_present));
    let t = route_start(&r, "qa-a", TURN_1).await;
    assert!(route_open(&r, "qa-a", &t, None).await);
    let began = std::time::Instant::now();
    assert!(owner_present.revoke_in_process(USER, Some("qa-a")).await);
    assert!(began.elapsed() >= Duration::from_millis(1_900));
    assert_eq!(inner_calls.load(Ordering::SeqCst), 1);
}

mod app_revoke {
    //! `App::revoke_approvals` / `revoke_project_approvals` with Node's address closed.
    use super::*;
    use noevia_server::{config::Config, App};
    use std::collections::HashMap;

    async fn app(authority: &str, extra: &[(&str, &str)]) -> Arc<App> {
        let dir = std::env::temp_dir().join(format!(
            "qa-chat-fence-{}-{}",
            std::process::id(),
            authority.replace([':', '.'], "-")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut env: HashMap<String, String> = [
            ("NOEVIA_LEGACY_UPSTREAM", format!("http://{authority}")),
            ("UI_DATA_DIR", dir.to_str().unwrap().to_owned()),
            ("NOEVIA_PROJECT_STORE_TOKEN", TOKEN.to_owned()),
            (
                "NOEVIA_START_ID",
                "0123456789abcdef0123456789abcdef".to_owned(),
            ),
            ("NOEVIA_RUST_TURN_FENCE", "1".to_owned()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        for (k, v) in extra {
            env.insert((*k).to_owned(), (*v).to_owned());
        }
        // The build host's own processes are not this front's container: an empty process table.
        let config = Config::from_lookup(|k| env.get(k).cloned())
            .unwrap()
            .with_node_presence(Arc::new(NodePresence::with_settle(
                authority,
                noevia_server::node_presence::SETTLE,
                &no_procs(),
            )));
        App::new(config)
    }

    async fn held_open(app: &App, chat: &str, token: &str, at: i64) -> bool {
        let res = app
            .turn_fences
            .as_ref()
            .unwrap()
            .serve(
                "check",
                json!({"user": USER, "chat": chat, "token": token, "approvedAt": at, "node": NODE_A})
                    .to_string()
                    .as_bytes(),
            )
            .await;
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice::<Value>(&bytes).unwrap()["open"] == json!(true)
    }

    /// Off (`NOEVIA_RUST_APPROVAL_REVOKE` unset): a Node that cannot acknowledge keeps every revoke pending, as
    /// before, and the front's own fences are not touched by it. On: the revoke reaches the fences in process
    /// at once, and is confirmed once Node has been provably absent for the settle time (never before).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_revoke_needs_no_node_only_when_the_switch_is_on_and_node_is_provably_gone() {
        for on in [false, true] {
            let authority = dead_authority().await;
            let extra: &[(&str, &str)] = if on {
                &[("NOEVIA_RUST_APPROVAL_REVOKE", "1")]
            } else {
                &[]
            };
            let app = app(&authority, extra).await;
            // Past the fence owner's startup gate (it waits a window after its own start), so that the first
            // look at Node's port is the revoke's.
            tokio::time::sleep(WINDOW + Duration::from_millis(100)).await;
            let owner = app.turn_fences.clone().unwrap();
            let token = owner.mint(USER, "qa-a", TURN_1).await.unwrap();
            let held = owner.mint(USER, "qa-b", TURN_1).await.unwrap();
            let wall = noevia_server::identity::now_ms();
            assert!(held_open(&app, "qa-a", &token, wall - 500).await);

            // First look at a closed Node port: the settle clock starts, nothing is proven yet.
            let first = app.revoke_approvals(USER, "qa-a").await;
            assert!(first.is_err(), "on={on}: Node is not yet provably absent");
            assert_eq!(
                held_open(&app, "qa-a", &token, wall - 500).await,
                !on,
                "on={on}: only the switch lets the revoke reach the fences in process"
            );
            tokio::time::sleep(noevia_server::node_presence::SETTLE + Duration::from_millis(300))
                .await;
            let later = app.revoke_approvals(USER, "qa-a").await;
            assert_eq!(later.is_ok(), on, "on={on}");
            let project = app.revoke_project_approvals(USER, "qa-project").await;
            assert_eq!(project.is_ok(), on, "on={on}");
            if on {
                assert!(
                    !held_open(&app, "qa-b", &held, wall - 500).await,
                    "a project deletion revokes the account's held approvals"
                );
            }
        }
    }

    /// `NOEVIA_RUST_CHAT_FENCE=1` alone (core then keeps no revoke record of its own): the revoke reaches the
    /// front's fences in process, so none can be lost with an unretried relay, while Node's acknowledgement is
    /// still required (there is no Node-absent shortcut without NOEVIA_RUST_APPROVAL_REVOKE).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn chat_fence_alone_revokes_the_fences_in_process_and_still_needs_node_s_ack() {
        let authority = dead_authority().await;
        let app = app(&authority, &[("NOEVIA_RUST_CHAT_FENCE", "1")]).await;
        tokio::time::sleep(WINDOW + Duration::from_millis(100)).await;
        let owner = app.turn_fences.clone().unwrap();
        let token = owner.mint(USER, "qa-a", TURN_1).await.unwrap();
        let wall = noevia_server::identity::now_ms();
        assert!(held_open(&app, "qa-a", &token, wall - 500).await);
        assert!(app.revoke_approvals(USER, "qa-a").await.is_err());
        assert!(!held_open(&app, "qa-a", &token, wall - 500).await);
        tokio::time::sleep(noevia_server::node_presence::SETTLE + Duration::from_millis(300)).await;
        assert!(
            app.revoke_approvals(USER, "qa-a").await.is_err(),
            "no Node-absent shortcut without the approval-revoke switch"
        );
    }

    /// A listening Node that does not acknowledge keeps the revoke pending even with the switch on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_node_that_answers_badly_is_not_absent() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let authority = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = [0u8; 4096];
                    let _ = s.read(&mut buf).await;
                    let _ = s
                        .write_all(
                            b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}",
                        )
                        .await;
                });
            }
        });
        let app = app(&authority, &[("NOEVIA_RUST_APPROVAL_REVOKE", "1")]).await;
        tokio::time::sleep(noevia_server::node_presence::SETTLE + Duration::from_millis(300)).await;
        assert!(app.revoke_approvals(USER, "qa-a").await.is_err());
        assert!(app.revoke_project_approvals(USER, "qa-p").await.is_err());
    }
}
