//! sbstndalton/noevia#2398: HEAD answers as GET does (RFC 9110 §9.3.2), on every route the front
//! serves, native or Node's: the same status and headers, no body.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
#[path = "mcp_support/mod.rs"]
mod support;
use support::*;

const UNTUNED: &str = "/api/models/autotune/untuned";
const FACTS: &str = "/internal/autotune-untuned/facts";

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix(':').map(str::trim))
}

async fn rig() -> (tempfile::TempDir, Front, Upstream) {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    up.set(|r| {
        if r.path == FACTS {
            reply("200 OK", r#"{"available":true,"version":1,"rows":[]}"#)
        } else {
            reply_with("200 OK", "X-Synthetic: node\r\n", r#"{"node":"answer"}"#)
        }
    });
    let f = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", up.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
        ],
    )
    .await;
    (d, f, up)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn head_on_a_native_get_route_answers_as_get_without_a_body() {
    let (_d, f, _up) = rig().await;
    let (get_status, get_head, get_body) = raw_text(f.addr, "GET", UNTUNED, ADMIN, "", b"").await;
    assert_eq!(get_status, 200, "{get_body}");
    assert!(!get_body.is_empty());
    let (status, head, body) = raw_text(f.addr, "HEAD", UNTUNED, ADMIN, "", b"").await;
    assert_eq!(status, get_status, "HEAD {UNTUNED}: {head}");
    assert_eq!(body, "", "HEAD has no body");
    assert_eq!(
        header(&head, "content-type"),
        header(&get_head, "content-type")
    );
    assert_eq!(
        header(&head, "content-length"),
        Some(get_body.len().to_string().as_str()),
        "HEAD names the GET body's length"
    );
    // Signed out, HEAD is refused exactly as GET is.
    assert_eq!(
        raw_text(f.addr, "HEAD", UNTUNED, "", "", b"").await.0,
        raw_text(f.addr, "GET", UNTUNED, "", "", b"").await.0
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn head_on_a_node_route_is_forwarded_as_get_and_answered_without_a_body() {
    let (_d, f, up) = rig().await;
    let path = "/api/not-listed/at/all";
    let (status, head, body) = raw_text(f.addr, "HEAD", path, ADMIN, "", b"").await;
    assert_eq!(status, 200, "{head}");
    assert_eq!(body, "");
    assert_eq!(header(&head, "x-synthetic"), Some("node"));
    let seen: Vec<_> = up.seen().into_iter().filter(|r| r.path == path).collect();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "GET", "Node is asked its GET answer");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn head_answers_every_route_with_gets_status_and_no_body() {
    // The routes the live test found (#2398) and the ones whose tests pinned Node's HEAD answer.
    let (_d, f, _up) = rig().await;
    for path in [
        "/api/models/assignments",
        UNTUNED,
        "/api/chats/search?q=x",
        "/api/stats",
        "/api/usage",
        "/api/reasoning-settings",
        "/api/sampling-settings",
        "/api/models/capabilities",
        "/api/models/preset",
        "/api/providers/chatgpt",
        "/api/admin/decision-settings",
        "/api/model-manager/models",
        "/.well-known/webauthn",
        "/api/instance",
        "/api/ready",
        "/",
    ] {
        for cookie in ["", ADMIN] {
            let (get, _, _) = raw_text(f.addr, "GET", path, cookie, "", b"").await;
            let (head, _, body) = raw_text(f.addr, "HEAD", path, cookie, "", b"").await;
            assert_eq!(head, get, "HEAD {path} signed in: {}", !cookie.is_empty());
            assert_eq!(body, "", "HEAD {path}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn head_on_a_streamed_route_states_no_length() {
    // A Node answer of unknown length (chunked, as an event stream is): HEAD must not claim
    // `content-length: 0`, since GET's length is not known (RFC 9110 9.3.2, 8.6). Review of #852.
    let (_d, f, up) = rig().await;
    let path = "/api/streamed/answer";
    up.set(|r| {
        if r.path == FACTS {
            reply("200 OK", r#"{"available":true,"version":1,"rows":[]}"#)
        } else {
            (
                std::time::Duration::ZERO,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n0\r\n\r\n".to_string(),
            )
        }
    });
    let (get_status, get_head, _) = raw_text(f.addr, "GET", path, ADMIN, "", b"").await;
    assert_eq!(get_status, 200, "{get_head}");
    assert_eq!(header(&get_head, "content-length"), None, "GET is streamed");
    let (status, head, body) = raw_text(f.addr, "HEAD", path, ADMIN, "", b"").await;
    assert_eq!(status, 200, "{head}");
    assert_eq!(body, "", "HEAD has no body");
    assert_eq!(
        header(&head, "content-length"),
        None,
        "HEAD on a streamed route states no length: {head}"
    );
}
