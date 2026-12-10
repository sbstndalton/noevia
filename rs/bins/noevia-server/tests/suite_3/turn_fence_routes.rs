//! port-15 step B: `/v1/turn-fence/{start,check,revoke}` on the store listener
//! (src/turn_fence_routes.rs). Off (`NOEVIA_RUST_TURN_FENCE` unset/0): not routed, answered as
//! any unknown path. On: store-token auth, strict input, ack-or-wait, Node-restart wipe, fail
//! closed (503) on a poisoned state; and core's recorded turn-fence steps
//! (tests/fixtures/node-turn-fence.v1.json) replayed through the routes. Synthetic qa-* ids only.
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
use noevia_server::project_store::{self, Store, TOKEN_HEADER};
use noevia_server::turn_fence::positive_safe_ms;
use noevia_server::turn_fence_routes::{self as routes, Notifier, Owner, WINDOW};
use noevia_server::{config::Config, App};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const TOKEN: &str = "synthetic-turn-fence-store-secret-0000";
const START: &str = "0123456789abcdef0123456789abcdef";
const NODE_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const NODE_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const TURN_1: &str = "11111111111111111111111111111111";
const TURN_2: &str = "22222222222222222222222222222222";
const FIXTURE: &str = include_str!("../fixtures/node-turn-fence.v1.json");

fn store_router(switch: Option<&str>) -> Router {
    let dir = std::env::temp_dir().join(format!(
        "qa-turn-fence-{}-{}",
        std::process::id(),
        rand_suffix()
    ));
    let mut env: HashMap<String, String> = [
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9"),
        ("UI_DATA_DIR", dir.to_str().unwrap()),
        ("NOEVIA_PROJECT_STORE_TOKEN", TOKEN),
        ("NOEVIA_START_ID", START),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    if let Some(v) = switch {
        env.insert(routes::SWITCH.to_owned(), v.to_owned());
    }
    let app = App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    assert_eq!(app.turn_fences.is_some(), switch == Some("1"));
    let store = Store {
        data_dir: dir,
        token: TOKEN.into(),
        switch: server_store::RustProjects::owned(),
        start_id: START.into(),
    };
    project_store::router_with_app(store, None, Some(app))
}

fn rand_suffix() -> u64 {
    static N: AtomicUsize = AtomicUsize::new(0);
    N.fetch_add(1, Ordering::Relaxed) as u64
}

/// The routes alone over `owner`, with the store's header check.
fn owner_router(owner: Arc<Owner>) -> Router {
    routes::router(owner, |h| {
        h.get(TOKEN_HEADER).map(|v| v.as_bytes()) == Some(TOKEN.as_bytes())
    })
}

async fn post_raw(
    r: &Router,
    path: &str,
    token: Option<&str>,
    body: Vec<u8>,
) -> (StatusCode, Value, bool) {
    let mut req = Request::builder().method("POST").uri(path);
    if let Some(t) = token {
        req = req.header(TOKEN_HEADER, t);
    }
    let res = r
        .clone()
        .oneshot(req.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let cap = res
        .headers()
        .get(routes::CAPABILITY_HEADER)
        .is_some_and(|v| v == routes::CAPABILITY);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        cap,
    )
}

async fn post(r: &Router, op: &str, body: Value) -> (StatusCode, Value) {
    let (s, v, _) = post_raw(
        r,
        &format!("/v1/turn-fence/{op}"),
        Some(TOKEN),
        body.to_string().into_bytes(),
    )
    .await;
    (s, v)
}

fn acking(count: Arc<AtomicUsize>) -> Notifier {
    Notifier::custom(move |_, _| {
        count.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { true })
    })
}

fn stalled(count: Arc<AtomicUsize>) -> Notifier {
    Notifier::custom(move |_, _| {
        count.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::pending())
    })
}

fn owner(n: Notifier) -> Arc<Owner> {
    Arc::new(Owner::without_startup_gate(
        n,
        Arc::new(|| 1_800_000_000_000),
    ))
}

async fn start(r: &Router, chat: &str, turn: &str) -> String {
    let (s, v) = post(
        r,
        "start",
        json!({"user": "qa-user", "chat": chat, "turn": turn, "node": NODE_A}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    v["token"].as_str().unwrap().to_owned()
}

async fn check(r: &Router, chat: &str, token: &str, node: &str) -> bool {
    let (s, v) = post(
        r,
        "check",
        json!({"user": "qa-user", "chat": chat, "token": token, "node": node}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["windowMs"], json!(2000));
    v["open"].as_bool().unwrap()
}

#[tokio::test]
async fn off_the_paths_are_not_routed() {
    for switch in [None, Some(""), Some("0")] {
        let r = store_router(switch);
        let unknown = post_raw(&r, "/v1/turn-fence-qa-unknown", Some(TOKEN), b"{}".to_vec()).await;
        assert_eq!(unknown.0, StatusCode::NOT_FOUND);
        for op in routes::OPS {
            let body =
                json!({"user": "qa-user", "chat": "qa-chat", "turn": TURN_1, "node": NODE_A});
            for token in [Some(TOKEN), None] {
                let got = post_raw(
                    &r,
                    &format!("/v1/turn-fence/{op}"),
                    token,
                    body.to_string().into_bytes(),
                )
                .await;
                assert_eq!(got.0, unknown.0, "{op} {switch:?}");
                assert_eq!(got.1, unknown.1, "{op} {switch:?}");
                assert!(!got.2, "no capability header when off");
            }
        }
    }
}

#[tokio::test]
async fn on_the_store_listener_routes_answer_with_auth() {
    let r = store_router(Some("1"));
    let body = json!({"user": "qa-user", "chat": "qa-chat", "turn": TURN_1, "node": NODE_A})
        .to_string()
        .into_bytes();
    for bad in [None, Some("wrong"), Some("")] {
        let (s, _, _) = post_raw(&r, "/v1/turn-fence/start", bad, body.clone()).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
    }
    let (s, v, cap) = post_raw(&r, "/v1/turn-fence/start", Some(TOKEN), body).await;
    assert_eq!(s, StatusCode::OK);
    assert!(cap, "answers name the capability");
    let token = v["token"].as_str().unwrap();
    assert!(noevia_server::turn_fence::is_token(token));
    assert!(check(&r, "qa-chat", token, NODE_A).await);
    let get = r
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/v1/turn-fence/check")
                .header(TOKEN_HEADER, TOKEN)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get.status(), StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn bad_input_is_refused_before_any_work() {
    let o = owner(acking(Arc::default()));
    let r = owner_router(Arc::clone(&o));
    let ok = json!({"user": "qa-user", "chat": "qa-chat", "turn": TURN_1, "node": NODE_A});
    let with = |k: &str, v: Value| {
        let mut b = ok.clone();
        b[k] = v;
        b.to_string().into_bytes()
    };
    let without = |k: &str| {
        let mut b = ok.clone();
        b.as_object_mut().unwrap().remove(k);
        b.to_string().into_bytes()
    };
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("not json", b"{".to_vec()),
        ("not an object", b"[1]".to_vec()),
        ("empty", b"".to_vec()),
        (
            "lone surrogate",
            br#"{"user":"qa-user","chat":"qa-\ud800","turn":"11111111111111111111111111111111","node":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#.to_vec(),
        ),
        (
            "lone trailing surrogate in user",
            br#"{"user":"qa-\udc00","chat":"qa-chat","turn":"11111111111111111111111111111111","node":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#.to_vec(),
        ),
        ("invalid utf-8", {
            let mut b = br#"{"user":"qa-"#.to_vec();
            b.push(0xff);
            b.extend_from_slice(br#"","chat":"qa-chat"}"#);
            b
        }),
        ("unknown key", with("extra", json!(1))),
        ("user missing", without("user")),
        ("user empty", with("user", json!(""))),
        ("user number", with("user", json!(7))),
        ("user oversize", with("user", json!("u".repeat(201)))),
        ("user control", with("user", json!("qa-\nuser"))),
        ("chat missing", without("chat")),
        ("chat empty", with("chat", json!(""))),
        ("chat unstripped", with("chat", json!("qa/chat"))),
        ("chat all unsafe", with("chat", json!("///"))),
        ("chat unicode", with("chat", json!("qa-ch\u{e9}t"))),
        ("chat oversize", with("chat", json!("c".repeat(401)))),
        ("chat null on start", with("chat", Value::Null)),
        ("turn short", with("turn", json!("1234"))),
        ("turn upper", with("turn", json!("A".repeat(32)))),
        ("turn missing", without("turn")),
        ("node missing", without("node")),
        ("node bad", with("node", json!("node-a"))),
    ];
    for (what, body) in cases {
        let (s, v, _) = post_raw(&r, "/v1/turn-fence/start", Some(TOKEN), body).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{what}");
        assert_eq!(
            v,
            json!({"error": "invalid request"}),
            "{what}: fixed text, no echo"
        );
    }
    assert_eq!(o.size(), 0, "nothing minted for a refused request");
    // The chat id cap is 400 UTF-16 units, like core's.
    let (s, _, _) = post_raw(
        &r,
        "/v1/turn-fence/start",
        Some(TOKEN),
        with("chat", json!("c".repeat(400))),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let big = format!(
        r#"{{"user":"qa-user","chat":"qa-chat","turn":"{TURN_1}","node":"{NODE_A}","pad":"{}"}}"#,
        "x".repeat(routes::BODY_LIMIT)
    );
    let (s, _, _) = post_raw(&r, "/v1/turn-fence/start", Some(TOKEN), big.into_bytes()).await;
    assert_eq!(s, StatusCode::PAYLOAD_TOO_LARGE);
    for (op, body) in [
        (
            "check",
            json!({"user": "qa-user", "chat": "qa-chat", "token": "x", "node": NODE_A}),
        ),
        (
            "check",
            json!({"user": "qa-user", "chat": "qa-chat", "node": NODE_A}),
        ),
        (
            "check",
            json!({"user": "qa-user", "chat": "qa/chat", "token": TURN_1, "node": NODE_A}),
        ),
        ("revoke", json!({"user": "qa-user", "node": NODE_A})),
        (
            "revoke",
            json!({"user": "qa-user", "chat": "", "node": NODE_A}),
        ),
        (
            "revoke",
            json!({"user": "qa-user", "chat": "qa/chat", "node": NODE_A}),
        ),
        ("revoke", json!({"user": "", "chat": null, "node": NODE_A})),
        ("revoke", json!({"user": "qa-user", "chat": null})),
    ] {
        let (s, _) = post(&r, op, body.clone()).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{op} {body}");
    }
}

#[tokio::test]
async fn newest_turn_wins_and_a_retry_is_idempotent() {
    let r = owner_router(owner(acking(Arc::default())));
    let t1 = start(&r, "qa-chat", TURN_1).await;
    assert_eq!(
        start(&r, "qa-chat", TURN_1).await,
        t1,
        "same turn again: same token"
    );
    let t2 = start(&r, "qa-chat", TURN_2).await;
    assert_ne!(t1, t2);
    assert!(!check(&r, "qa-chat", &t1, NODE_A).await);
    assert!(check(&r, "qa-chat", &t2, NODE_A).await);
    assert_ne!(
        start(&r, "qa-chat", TURN_1).await,
        t1,
        "an old turn id mints anew"
    );
    assert!(!check(&r, "qa-chat", &t2, NODE_A).await);
    assert!(!check(&r, "qa-chat-other", &t2, NODE_A).await);
}

#[tokio::test]
async fn a_node_restart_wipes_every_turn_but_keeps_revokes() {
    let clock = Arc::new(AtomicI64::new(1_800_000_000_000));
    let c = Arc::clone(&clock);
    let o = Arc::new(Owner::without_startup_gate(
        acking(Arc::default()),
        Arc::new(move || c.load(Ordering::SeqCst)),
    ));
    let r = owner_router(o);
    let t = start(&r, "qa-chat", TURN_1).await;
    let held = |token: &str, node: &str, at: i64| json!({"user": "qa-user", "chat": "qa-chat", "token": token, "approvedAt": at, "node": node});
    let at = clock.load(Ordering::SeqCst) - 1000;
    assert_eq!(
        post(&r, "check", held(&t, NODE_A, at)).await.1["open"],
        json!(true)
    );
    let (s, v) = post(
        &r,
        "revoke",
        json!({"user": "qa-user", "chat": "qa-chat", "at": at, "node": NODE_A}),
    )
    .await;
    assert_eq!((s, v), (StatusCode::OK, json!({"revoked": true})));
    assert_eq!(
        post(&r, "check", held(&t, NODE_A, at)).await.1["open"],
        json!(false),
        "revoke at the answer time covers it"
    );
    assert!(
        check(&r, "qa-chat", &t, NODE_A).await,
        "a plain fence stays open"
    );
    // Another Node process asks: the token minted for the old one is gone.
    assert!(!check(&r, "qa-chat", &t, NODE_B).await);
    let mut b = json!({"user": "qa-user", "chat": "qa-chat", "turn": TURN_1, "node": NODE_B});
    let t_b = post(&r, "start", b.clone()).await.1["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(t_b, t, "the same turn id in the new process mints anew");
    assert_eq!(
        post(&r, "check", held(&t_b, NODE_B, at)).await.1["open"],
        json!(false),
        "revokes survive"
    );
    // The old process coming back is a change too (fail closed).
    b["node"] = json!(NODE_A);
    assert!(!check(&r, "qa-chat", &t_b, NODE_A).await);
}

#[tokio::test(start_paused = true)]
async fn a_superseding_start_waits_for_nodes_ack_or_the_window() {
    // Stalled Node: the newer token is answered only once Node's open answer has run out.
    let calls = Arc::new(AtomicUsize::new(0));
    let r = owner_router(owner(stalled(Arc::clone(&calls))));
    let t1 = start(&r, "qa-chat", TURN_1).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "a first turn supersedes nothing"
    );
    let _ = start(&r, "qa-chat", TURN_2).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "no open answer given: nothing to wait for"
    );
    let t3 = start(&r, "qa-chat", TURN_1).await;
    assert!(check(&r, "qa-chat", &t3, NODE_A).await);
    let confirmed = tokio::time::Instant::now();
    tokio::time::advance(Duration::from_millis(500)).await;
    let _ = start(&r, "qa-chat", TURN_2).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1, "Node was told");
    assert!(
        confirmed.elapsed() >= WINDOW,
        "answered only after the window"
    );
    assert!(confirmed.elapsed() < WINDOW + Duration::from_millis(50));
    let _ = t1;
    // An acking Node: no wait.
    let calls = Arc::new(AtomicUsize::new(0));
    let r = owner_router(owner(acking(Arc::clone(&calls))));
    let t = start(&r, "qa-chat", TURN_1).await;
    assert!(check(&r, "qa-chat", &t, NODE_A).await);
    let before = tokio::time::Instant::now();
    let _ = start(&r, "qa-chat", TURN_2).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(before.elapsed() < Duration::from_millis(10));
    // A retry of the newest turn supersedes nothing: no push, no wait.
    let t = start(&r, "qa-chat", TURN_2).await;
    assert!(check(&r, "qa-chat", &t, NODE_A).await);
    let _ = start(&r, "qa-chat", TURN_2).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn a_revoke_is_confirmed_only_after_ack_or_the_window() {
    let calls = Arc::new(AtomicUsize::new(0));
    let r = owner_router(owner(stalled(Arc::clone(&calls))));
    let a = start(&r, "qa-chat-a", TURN_1).await;
    let b = start(&r, "qa-chat-b", TURN_1).await;
    assert!(check(&r, "qa-chat-a", &a, NODE_A).await);
    tokio::time::advance(Duration::from_millis(700)).await;
    assert!(check(&r, "qa-chat-b", &b, NODE_A).await);
    let last = tokio::time::Instant::now();
    // User-wide: waits for the latest open answer of any of the account's chats.
    let (s, _) = post(
        &r,
        "revoke",
        json!({"user": "qa-user", "chat": null, "node": NODE_A}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(last.elapsed() >= WINDOW);
    // Nothing confirmed since: answered at once, Node not asked.
    let before = tokio::time::Instant::now();
    let (s, _) = post(
        &r,
        "revoke",
        json!({"user": "qa-user", "chat": "qa-chat-a", "at": 5, "node": NODE_A}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(before.elapsed() < Duration::from_millis(10));
}

#[tokio::test]
async fn a_poisoned_state_fails_closed() {
    let o = owner(acking(Arc::default()));
    let r = owner_router(Arc::clone(&o));
    let t = start(&r, "qa-chat", TURN_1).await;
    o.poison_for_test();
    for (op, body) in [
        (
            "start",
            json!({"user": "qa-user", "chat": "qa-chat", "turn": TURN_2, "node": NODE_A}),
        ),
        (
            "check",
            json!({"user": "qa-user", "chat": "qa-chat", "token": t, "node": NODE_A}),
        ),
        (
            "revoke",
            json!({"user": "qa-user", "chat": null, "node": NODE_A}),
        ),
    ] {
        let (s, v) = post(&r, op, body).await;
        assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{op}");
        assert_eq!(v, json!({"error": "turn fence unavailable"}));
    }
}

#[test]
fn the_routes_log_nothing() {
    let src = include_str!("../../src/turn_fence_routes.rs");
    for word in [
        "println!",
        "eprintln!",
        "print!",
        "tracing::",
        "log::",
        "dbg!",
    ] {
        assert!(!src.contains(word), "{word}");
    }
}

/// Core's recorded steps through the routes. Ops the routes have no counterpart for (Node-local:
/// executes, grants, tombstones, cancel/delete fence inputs) are skipped; a case is skipped whole
/// when it mints for an id the routes refuse (Node sends only `safeChatId` ids). After a Node
/// restart the routes keep revokes (stricter): there a recorded `true` may be `false`, never the
/// reverse.
#[tokio::test]
async fn core_recorded_steps_replay_through_the_routes() {
    let f: Value = serde_json::from_str(FIXTURE).unwrap();
    let base = f["base"].as_i64().unwrap();
    let (mut replayed, mut skipped, mut compared) = (0, 0, 0);
    'case: for case in f["cases"].as_array().unwrap() {
        let steps = case["steps"].as_array().unwrap();
        let routable = |u: &Value, c: &Value| {
            let ok_user = u
                .as_str()
                .is_some_and(|u| !u.is_empty() && u.encode_utf16().count() <= 200);
            let ok_chat = c.as_str().is_some_and(|c| {
                !c.is_empty() && c.len() <= 400 && noevia_server::turn_fence::safe_chat_id(c) == c
            });
            (ok_user, ok_chat)
        };
        for st in steps {
            let op = st["op"].as_str().unwrap();
            if matches!(op, "start" | "startTurn" | "revoke") && !st["out"].is_null()
                || op == "revoke"
            {
                let (u, c) = routable(&st["user"], &st["chat"]);
                let core_acts = op != "revoke"
                    || (st["user"].as_str().is_some_and(|u| !u.is_empty())
                        && st["chat"] != json!(""));
                if core_acts && !(u && (c || (op == "revoke" && st["chat"].is_null()))) {
                    skipped += 1;
                    continue 'case;
                }
            }
        }
        let clock = Arc::new(AtomicI64::new(base));
        let c = Arc::clone(&clock);
        let r = owner_router(Arc::new(Owner::without_startup_gate(
            acking(Arc::default()),
            Arc::new(move || c.load(Ordering::SeqCst)),
        )));
        let mut node = 0u8;
        let node_id = |n: u8| format!("{:032x}", u128::from(n) + 0xa0);
        let mut restarted = false;
        let mut labels: HashMap<String, String> = HashMap::new();
        let mut seen: HashMap<String, String> = HashMap::new();
        let mut fresh = 0u64;
        for st in steps {
            let op = st["op"].as_str().unwrap();
            let nid = node_id(node);
            let token_arg = |a: &Value, labels: &HashMap<String, String>| -> Option<String> {
                if let Some(l) = a.get("label") {
                    return labels.get(l.as_str()?).cloned();
                }
                a.get("raw").and_then(Value::as_str).map(str::to_owned)
            };
            match op {
                "clock" => clock.store(base + st["at"].as_i64().unwrap(), Ordering::SeqCst),
                "restart" => {
                    node += 1;
                    restarted = true;
                }
                "start" | "startTurn" | "opTurnFence" => {
                    let (user, chat, turn) = if op == "opTurnFence" {
                        let b = &st["body"];
                        let chat = b["chat"]
                            .as_str()
                            .map(noevia_server::turn_fence::safe_chat_id);
                        (
                            b["user"].clone(),
                            chat.map_or(Value::Null, Value::from),
                            b["turn"].clone(),
                        )
                    } else if op == "start" {
                        fresh += 1;
                        (
                            st["user"].clone(),
                            st["chat"].clone(),
                            json!(format!("{fresh:032x}")),
                        )
                    } else {
                        (st["user"].clone(), st["chat"].clone(), st["turn"].clone())
                    };
                    let (s, v) = post(
                        &r,
                        "start",
                        json!({"user": user, "chat": chat, "turn": turn, "node": nid}),
                    )
                    .await;
                    let want = if op == "opTurnFence" {
                        st["out"]["token"].clone()
                    } else {
                        st["out"].clone()
                    };
                    match want.as_str() {
                        None => assert_eq!(s, StatusCode::BAD_REQUEST, "{} {st}", case["name"]),
                        Some(label) => {
                            assert_eq!(s, StatusCode::OK, "{} {st}", case["name"]);
                            let t = v["token"].as_str().unwrap().to_owned();
                            match (labels.get(label), seen.get(&t)) {
                                (Some(known), _) => assert_eq!(known, &t, "{} {st}", case["name"]),
                                (None, Some(other)) => {
                                    panic!("{}: {label} reused {other}", case["name"])
                                }
                                (None, None) => {
                                    labels.insert(label.to_owned(), t.clone());
                                    seen.insert(t, label.to_owned());
                                }
                            }
                        }
                    }
                    compared += 1;
                }
                "startMany" => {
                    for i in 0..st["n"].as_u64().unwrap() {
                        fresh += 1;
                        let chat = format!("{}{i}", st["prefix"].as_str().unwrap());
                        let (s, _) = post(&r, "start", json!({"user": st["user"], "chat": chat, "turn": format!("{fresh:032x}"), "node": nid})).await;
                        assert_eq!(s, StatusCode::OK);
                    }
                }
                "latest" => {
                    let t = token_arg(&st["token"], &labels);
                    let (s, v) = post(
                        &r,
                        "check",
                        json!({"user": st["user"], "chat": st["chat"], "token": t, "node": nid}),
                    )
                    .await;
                    let open = s == StatusCode::OK && v["open"] == json!(true);
                    assert_eq!(json!(open), st["out"], "{} {st}", case["name"]);
                    compared += 1;
                }
                "fenceOpen" => {
                    if st.get("deleted") != Some(&Value::Bool(false))
                        || st["aborted"] != json!(false)
                        || !st["inner"].is_null()
                    {
                        continue; // Node-local inputs.
                    }
                    clock.store(base + st["now"].as_i64().unwrap(), Ordering::SeqCst);
                    let t = token_arg(&st["token"], &labels);
                    let mut body =
                        json!({"user": st["user"], "chat": st["chat"], "token": t, "node": nid});
                    if !st["held"].is_null() {
                        let at = &st["held"]["approvedAt"];
                        body["approvedAt"] = if positive_safe_ms(at).is_some() {
                            at.clone()
                        } else {
                            json!(0)
                        };
                    }
                    let (s, v) = post(&r, "check", body).await;
                    let open = s == StatusCode::OK && v["open"] == json!(true);
                    let want = st["out"]["open"].as_bool().unwrap();
                    if restarted && want && !open {
                        // Stricter after a restart (revokes kept): allowed.
                    } else {
                        assert_eq!(open, want, "{} {st}", case["name"]);
                    }
                    compared += 1;
                }
                "revoke" => {
                    let (s, _) = post(&r, "revoke", json!({"user": st["user"], "chat": st["chat"], "at": st["at"], "node": nid})).await;
                    if s != StatusCode::OK {
                        // Only where core records nothing either (an empty account or chat).
                        assert!(
                            st["user"] == json!("")
                                || st["chat"] == json!("")
                                || !st["user"].is_string(),
                            "{} {st}",
                            case["name"]
                        );
                    }
                }
                "revokeMany" => {
                    let (at0, step) = (st["at0"].as_i64().unwrap(), st["stepMs"].as_i64().unwrap());
                    for i in 0..st["n"].as_i64().unwrap() {
                        let chat = format!("{}{i}", st["prefix"].as_str().unwrap());
                        let (s, _) = post(&r, "revoke", json!({"user": st["user"], "chat": chat, "at": base + at0 + i * step, "node": nid})).await;
                        assert_eq!(s, StatusCode::OK);
                    }
                }
                "revokeBridge" => {
                    let b = &st["body"];
                    let chat = b["chat"]
                        .as_str()
                        .map(noevia_server::turn_fence::safe_chat_id);
                    let at = clock.load(Ordering::SeqCst);
                    let _ = post(
                        &r,
                        "revoke",
                        json!({"user": b["user"], "chat": chat, "at": at, "node": nid}),
                    )
                    .await;
                }
                // No route: Node-local or a read the routes do not expose.
                _ => {}
            }
        }
        replayed += 1;
    }
    assert!(replayed >= 12, "replayed {replayed}, skipped {skipped}");
    assert!(compared >= 60, "compared {compared}");
    eprintln!("turn fence oracle through routes: {replayed} cases, {skipped} skipped, {compared} steps compared");
}

#[tokio::test(start_paused = true)]
async fn every_start_and_revoke_inside_the_window_waits_from_the_last_open() {
    // Mutant (rs#706 review): reading the last open answer must not consume it.
    let calls = Arc::new(AtomicUsize::new(0));
    let r = owner_router(owner(stalled(Arc::clone(&calls))));
    let t = start(&r, "qa-chat", TURN_1).await;
    assert!(check(&r, "qa-chat", &t, NODE_A).await);
    let open_at = tokio::time::Instant::now();
    let revoke = json!({"user": "qa-user", "chat": "qa-chat", "node": NODE_A});
    // Two revokes racing inside the window: both answer only once the window from the open ran out.
    let (a, b) = tokio::join!(post(&r, "revoke", revoke.clone()), async {
        tokio::time::advance(Duration::from_millis(300)).await;
        post(&r, "revoke", revoke.clone()).await
    });
    assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK));
    assert!(open_at.elapsed() >= WINDOW);
    // A start and then a revoke, both inside a fresh window.
    let t = start(&r, "qa-chat", TURN_2).await;
    assert!(check(&r, "qa-chat", &t, NODE_A).await);
    let open_at = tokio::time::Instant::now();
    let (s1, s2) = tokio::join!(
        post(
            &r,
            "start",
            json!({"user": "qa-user", "chat": "qa-chat", "turn": TURN_1, "node": NODE_A})
        ),
        async {
            tokio::time::advance(Duration::from_millis(100)).await;
            let x = post(
                &r,
                "revoke",
                json!({"user": "qa-user", "chat": null, "node": NODE_A}),
            )
            .await;
            (x, open_at.elapsed())
        }
    );
    assert_eq!(s1.0, StatusCode::OK);
    assert_eq!((s2.0).0, StatusCode::OK);
    assert!(
        s2.1 >= WINDOW,
        "the revoke after the start still waited: {:?}",
        s2.1
    );
    // Past the window: answered at once.
    let before = tokio::time::Instant::now();
    assert_eq!(post(&r, "revoke", revoke).await.0, StatusCode::OK);
    assert!(before.elapsed() < Duration::from_millis(10));
}

#[tokio::test(start_paused = true)]
async fn a_fresh_front_holds_start_and_revoke_for_the_window() {
    let o = Arc::new(Owner::with_clock(
        acking(Arc::default()),
        Arc::new(|| 1_800_000_000_000),
    ));
    let born = tokio::time::Instant::now();
    let r = owner_router(o);
    let _ = start(&r, "qa-chat", TURN_1).await;
    assert!(
        born.elapsed() < Duration::from_millis(10),
        "an acking Node ends the gate's wait"
    );
    let o = Arc::new(Owner::with_clock(
        stalled(Arc::default()),
        Arc::new(|| 1_800_000_000_000),
    ));
    let born = tokio::time::Instant::now();
    let r = owner_router(o);
    tokio::time::advance(Duration::from_millis(400)).await;
    let _ = start(&r, "qa-chat", TURN_1).await;
    assert!(born.elapsed() >= WINDOW, "start held by the startup gate");
    let before = tokio::time::Instant::now();
    let (s, _) = post(
        &r,
        "revoke",
        json!({"user": "qa-user", "chat": null, "node": NODE_A}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        before.elapsed() < Duration::from_millis(10),
        "past the gate: at once"
    );
}

#[tokio::test(start_paused = true)]
async fn a_node_change_still_waits_out_the_old_processs_open_answers() {
    // Step C (rs#706 residual b): the wipe on a new node id must not skip the window. A stalled
    // (never acking) Node: an old process that overlapped the change could still act on the
    // open it was given, so the new process's start and a revoke wait until it ran out.
    let calls = Arc::new(AtomicUsize::new(0));
    let r = owner_router(owner(stalled(Arc::clone(&calls))));
    let t = start(&r, "qa-chat", TURN_1).await;
    assert!(check(&r, "qa-chat", &t, NODE_A).await);
    let open_at = tokio::time::Instant::now();
    tokio::time::advance(Duration::from_millis(400)).await;
    let (s, v) = post(
        &r,
        "start",
        json!({"user": "qa-user", "chat": "qa-chat-other", "turn": TURN_2, "node": NODE_B}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let waited = open_at.elapsed();
    assert!(
        waited >= WINDOW,
        "the new process's start waited: {waited:?}"
    );
    assert!(waited < WINDOW + Duration::from_millis(50));
    assert!(calls.load(Ordering::SeqCst) >= 1, "Node was told");
    // The old token is gone for the new process.
    assert!(!check(&r, "qa-chat", &t, NODE_B).await);
    // Past the window: answered at once again.
    let before = tokio::time::Instant::now();
    let (s, _) = post(
        &r,
        "revoke",
        json!({"user": "qa-user", "chat": null, "node": NODE_B}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(before.elapsed() < Duration::from_millis(10));
    // A change with no open answer given since: nothing to wait for.
    let before = tokio::time::Instant::now();
    let (s, _) = post(
        &r,
        "start",
        json!({"user": "qa-user", "chat": "qa-chat-third", "turn": TURN_1, "node": NODE_A}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(before.elapsed() < Duration::from_millis(10));
}
