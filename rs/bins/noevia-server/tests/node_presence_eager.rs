//! Integration tests for sbstndalton/noevia#3332 (`NOEVIA_RUST_NODE_PRESENCE_EAGER=1`):
//! - OFF (default): sampler stays lazy; first revoke after Node-stopped boot returns 503 without Retry-After.
//! - ON (`=1`):
//!   - before SETTLE elapses, pending-revocation 503 carries `Retry-After: 3` (store route; the public
//!     project routes share the same `App::revocation_retry_after` decision).
//!   - after `App::start_node_presence()` + SETTLE, the very first revoke succeeds with 200 immediately.
//!   - with a listening Node, `start_node_presence()` never marks Node absent (revokes still require Node ack),
//!     and the 503 carries no `Retry-After`: absence is not pending, Node answered (#3346).
//!   - with both `NOEVIA_RUST_APPROVAL_REVOKE` and `NOEVIA_RUST_EMBEDDING_OWNER` off, the sampler is not
//!     started at all (#3346).
#![allow(clippy::unwrap_used)]

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use noevia_server::{
    config::Config,
    node_presence,
    project_store::{self, Store},
    App,
};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const STORE_TOKEN: &str = "qa-store-token-3332-0123456789ab";
const START_ID: &str = "0123456789abcdef0123456789abcdef";
const USER: &str = "qa-user-3332";

/// A loopback authority nothing listens on, held for the whole test (sbstndalton/noevia-rs#872): bound with
/// `SO_REUSEADDR` but never listening, so connects are refused and no parallel test's listener can be handed
/// the port (a port bound and closed again was free for anyone, and "refused" then accepted). Keep the socket.
fn dead_authority() -> (tokio::net::TcpSocket, String) {
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.set_reuseaddr(true).unwrap();
    held.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let authority = held.local_addr().unwrap().to_string();
    (held, authority)
}

fn build_app(authority: &str, extra: &[(&str, &str)], tag: &str) -> (Arc<App>, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "qa-np-eager-{tag}-{}-{}",
        std::process::id(),
        authority.replace([':', '.'], "-")
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut env: HashMap<String, String> = [
        ("NOEVIA_LEGACY_UPSTREAM", format!("http://{authority}")),
        ("UI_DATA_DIR", dir.to_str().unwrap().to_owned()),
        ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.to_owned()),
        ("NOEVIA_START_ID", START_ID.to_owned()),
        ("NOEVIA_RUST_TURN_FENCE", "1".to_owned()),
        ("NOEVIA_RUST_APPROVAL_REVOKE", "1".to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    for (k, v) in extra {
        env.insert((*k).to_owned(), (*v).to_owned());
    }
    // sbstndalton/noevia#3274: the build host's own processes are not this front's container, so the
    // process table read is an empty one.
    let procs = dir.join("procs");
    std::fs::create_dir_all(&procs).unwrap();
    let config = Config::from_lookup(|k| env.get(k).cloned())
        .unwrap()
        .with_node_presence(Arc::new(node_presence::NodePresence::with_settle(
            authority,
            node_presence::SETTLE,
            &procs,
        )));
    (App::new(config), dir)
}

async fn store_revoke(app: Arc<App>, dir: &Path, chat: &str) -> axum::http::Response<Body> {
    let store = Store {
        data_dir: dir.to_path_buf(),
        token: STORE_TOKEN.into(),
        switch: server_store::RustProjects::owned(),
        start_id: START_ID.into(),
    };
    let router = project_store::router_with_app(store, None, Some(app));
    let req = Request::builder()
        .method("POST")
        .uri("/v1/approvals/revoke")
        .header("x-noevia-store-token", STORE_TOKEN)
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "user": USER, "chat": chat }).to_string(),
        ))
        .unwrap();
    router.oneshot(req).await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_switch_stays_lazy_and_omits_retry_after() {
    let (_held_authority, authority) = dead_authority();
    let (app, dir) = build_app(&authority, &[], "off");
    assert!(!app.config.node_presence_eager);
    // Even if start_node_presence() is called, it is a no-op while the switch is OFF.
    assert!(!app.start_node_presence());
    tokio::time::sleep(node_presence::SETTLE + Duration::from_millis(400)).await;

    let res = store_revoke(Arc::clone(&app), &dir, "qa-chat-off").await;
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        res.headers().get(header::RETRY_AFTER).is_none(),
        "OFF switch must not add Retry-After"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_switch_sends_retry_after_before_settle_and_succeeds_first_try_after_settle() {
    // Part 1: revoke immediately after boot (before SETTLE elapses) returns 503 WITH Retry-After: 3.
    let (_held_authority_early, authority_early) = dead_authority();
    let (app_early, dir_early) = build_app(
        &authority_early,
        &[(node_presence::EAGER_SWITCH, "1")],
        "early",
    );
    assert!(app_early.start_node_presence());
    let early = store_revoke(Arc::clone(&app_early), &dir_early, "qa-chat-early").await;
    assert_eq!(early.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        early
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some(node_presence::RETRY_AFTER_SECS),
        "ON switch must include Retry-After: 3 on pending-revocation 503"
    );
    let _ = std::fs::remove_dir_all(&dir_early);

    // Part 2: after boot + SETTLE, the VERY FIRST revoke returns 200 without any prior 503!
    let (_held_authority_settled, authority_settled) = dead_authority();
    let (app_settled, dir_settled) = build_app(
        &authority_settled,
        &[(node_presence::EAGER_SWITCH, "1")],
        "settled",
    );
    app_settled.start_node_presence();
    tokio::time::sleep(node_presence::SETTLE + Duration::from_millis(500)).await;
    let first = store_revoke(Arc::clone(&app_settled), &dir_settled, "qa-chat-first").await;
    assert_eq!(
        first.status(),
        StatusCode::OK,
        "first revoke after eager-boot settle must succeed with 200"
    );
    let _ = std::fs::remove_dir_all(&dir_settled);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_switch_never_treats_listening_node_as_absent() {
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
    let (app, dir) = build_app(&authority, &[(node_presence::EAGER_SWITCH, "1")], "present");
    app.start_node_presence();
    tokio::time::sleep(node_presence::SETTLE + Duration::from_millis(500)).await;

    let res = store_revoke(Arc::clone(&app), &dir, "qa-chat-live").await;
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    // #3346: Node is present and its ack failed; absence is not pending, so no Retry-After hint.
    assert!(!app.config.node_presence.absence_unproven());
    assert!(
        res.headers().get(header::RETRY_AFTER).is_none(),
        "a present Node whose ack failed must not get Retry-After"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// #3346: the eager switch alone does not start the sampler when nothing reads its proof.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn eager_switch_without_a_reader_does_not_start_the_sampler() {
    let (_held_authority, authority) = dead_authority();
    let (app, dir) = build_app(
        &authority,
        &[
            (node_presence::EAGER_SWITCH, "1"),
            ("NOEVIA_RUST_APPROVAL_REVOKE", "0"),
        ],
        "noreader",
    );
    assert!(app.config.node_presence_eager);
    assert!(!app.config.approval_revoke && !app.config.embedding_owner);
    assert!(!app.start_node_presence(), "nothing reads the proof");
    tokio::time::sleep(node_presence::SETTLE + Duration::from_millis(500)).await;
    assert!(
        !app.config.node_presence.reading(),
        "no sampler ran: no refusals were counted"
    );
    // The revoke path does not read the proof either, so its 503 carries no Retry-After.
    let res = store_revoke(Arc::clone(&app), &dir, "qa-chat-noreader").await;
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(res.headers().get(header::RETRY_AFTER).is_none());
    let _ = std::fs::remove_dir_all(&dir);

    // The embedding owner alone is a reader: the sampler starts and proves absence.
    let (_held_authority, authority) = dead_authority();
    let (app, dir) = build_app(
        &authority,
        &[
            (node_presence::EAGER_SWITCH, "1"),
            ("NOEVIA_RUST_APPROVAL_REVOKE", "0"),
            ("NOEVIA_RUST_EMBEDDING_OWNER", "1"),
        ],
        "embedonly",
    );
    assert!(app.start_node_presence());
    tokio::time::sleep(node_presence::SETTLE + Duration::from_millis(500)).await;
    assert!(app.config.node_presence.reading());
    let _ = std::fs::remove_dir_all(&dir);
}
