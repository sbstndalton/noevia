//! The refusal pins end to end (pool item 8, council p32): the real front in front of a fake Node, once with
//! `NOEVIA_RUST_REFUSAL_PINS` unset and once with it set to `1`, asked every recorded probe the pins answer. Off,
//! nothing changes (what reached Node still does). On, a probe that reached Node no longer does and gets Node's
//! recorded refusal byte for byte, and a probe the front already answered natively gets the same answer as before.
//! The probes are sent as the signed-in owner: the front's own sign-in check answers a signed-out caller first.
//! Synthetic data only; every wait has a deadline.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

#[path = "support/approval_front.rs"]
mod fixture;
use bytes::Bytes;
use fixture::*;
use http_body_util::{BodyExt, Empty};
use noevia_server::refusal_pins;
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};

/// One request's deadline, and the whole sweep's.
const EACH_WITHIN: Duration = Duration::from_secs(10);
const SWEEP_WITHIN: Duration = Duration::from_secs(600);

/// A fake Node that answers everything with `x-upstream: 1` and records `METHOD path` for each request it saw.
async fn recording_node() -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
    let hits = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&hits);
    let router = axum::Router::new().fallback(move |req: axum::extract::Request| {
        let seen = Arc::clone(&seen);
        async move {
            seen.lock()
                .unwrap()
                .push(format!("{} {}", req.method(), req.uri().path()));
            (
                [("x-upstream", "1"), ("content-type", "application/json")],
                "{}",
            )
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (addr, hits)
}

/// The signed-in front of the shared fixture in front of `upstream`, with the pins switch set or not.
async fn start_front(upstream: SocketAddr, pins: bool) -> Front {
    let (_unused, node) = node().await;
    let extra: &[(&'static str, &str)] = if pins {
        &[(refusal_pins::SWITCH, "1")]
    } else {
        &[]
    };
    front_with_env(format!("http://{upstream}"), node, extra).await
}

/// `(status, headers, body)` of one request as the front's signed-in owner (no body). The pins sit at the front's
/// Node forward, behind its own sign-in and CSRF checks: a signed-out caller gets the front's answer with or
/// without them.
async fn ask(front: &Front, method: &str, path: &str) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let stream = TcpStream::connect(front.addr).await.unwrap();
    let (mut send, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .unwrap();
    let conn = tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = hyper::Request::builder()
        .method(method)
        .uri(path)
        .header("host", "front.test")
        .header("origin", ORIGIN)
        .header("cookie", &front.jar)
        .header("x-csrf-token", &front.csrf)
        .body(Empty::<Bytes>::new())
        .unwrap();
    let res = tokio::time::timeout(EACH_WITHIN, send.send_request(req))
        .await
        .unwrap_or_else(|_| panic!("{method} {path}: no answer within {EACH_WITHIN:?}"))
        .unwrap();
    let status = res.status().as_u16();
    let headers = res
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    let body = tokio::time::timeout(EACH_WITHIN, res.into_body().collect())
        .await
        .unwrap_or_else(|_| panic!("{method} {path}: body not done within {EACH_WITHIN:?}"))
        .unwrap()
        .to_bytes()
        .to_vec();
    conn.abort();
    (status, headers, body)
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// Every recorded probe the route table alone would pin, once per (method, path): the binary's own pins (which
/// also leave out what the residual fallback answers) and the probes the front answers itself before its forward.
fn pinned_probes() -> Vec<(String, String)> {
    let rec = route_pins::embedded().unwrap();
    let wide = route_pins::PinTable::early(&rec, &noevia_server::owned_routes::answers);
    let mut out = BTreeSet::new();
    for s in &rec.stubs {
        for r in &s.refusals {
            if refusal_pins::reply_in(&wide, &r.method, &r.path).is_some() {
                out.insert((r.method.clone(), r.path.clone()));
            }
        }
    }
    out.into_iter().collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pins_answer_what_node_only_refused_and_change_nothing_else() {
    tokio::time::timeout(SWEEP_WITHIN, sweep())
        .await
        .expect("the sweep finished within its deadline");
}

async fn sweep() {
    let probes = pinned_probes();
    assert!(
        !probes.is_empty(),
        "the recording holds refusals the route table forwards"
    );
    let (node_off, hits_off) = recording_node().await;
    let (node_on, hits_on) = recording_node().await;
    let off = start_front(node_off, false).await;
    let on = start_front(node_on, true).await;
    let mut pinned_here = 0usize;
    // What the front without the pins answered instead of forwarding, for the failure text below.
    let mut native: std::collections::BTreeMap<(u16, String), (usize, String)> = Default::default();
    for (method, path) in &probes {
        let before = hits_off.lock().unwrap().len();
        let (s_off, h_off, b_off) = ask(&off, method, path).await;
        let reached_off = hits_off.lock().unwrap().len() > before;
        let before_on = hits_on.lock().unwrap().len();
        let (s_on, h_on, b_on) = ask(&on, method, path).await;
        let reached_on = hits_on.lock().unwrap().len() > before_on;
        if let Some(pin) = refusal_pins::reply_for(method, path) {
            // Off: Node's answer, as today. On: the pin, and Node sees nothing.
            assert!(reached_off, "{method} {path}");
            assert_eq!(header(&h_off, "x-upstream"), Some("1"), "{method} {path}");
            assert!(!reached_on, "{method} {path} reached Node with the pins on");
            assert!(header(&h_on, "x-upstream").is_none(), "{method} {path}");
            pinned_here += 1;
            assert_eq!(s_on, pin.status, "{method} {path}");
            for (k, v) in &pin.headers {
                assert_eq!(header(&h_on, k), Some(v.as_str()), "{method} {path} {k}");
            }
            assert_eq!(
                header(&h_on, "x-noevia-api"),
                path.starts_with("/api/").then_some("1"),
                "{method} {path}"
            );
            assert_eq!(
                header(&h_on, "x-frame-options"),
                Some("DENY"),
                "{method} {path}"
            );
            let want: &[u8] = if method == "HEAD" { &[] } else { &pin.body };
            assert_eq!(b_on, want, "{method} {path}");
        } else {
            // The front answers before its Node forward (the residual fallback): the pins change nothing there,
            // including whether that answer reads from Node.
            assert_eq!(
                (s_on, &b_on, reached_on),
                (s_off, &b_off, reached_off),
                "{method} {path}"
            );
            assert_eq!(
                header(&h_on, "x-upstream"),
                header(&h_off, "x-upstream"),
                "{method} {path}"
            );
            let body = String::from_utf8_lossy(&b_off).chars().take(80).collect();
            let seen = native
                .entry((s_off, body))
                .or_insert_with(|| (0, format!("{method} {path}")));
            seen.0 += 1;
        }
    }
    // The sweep stayed signed in on both fronts, so the answers compared above are the owner's.
    for f in [&off, &on] {
        let (status, _, body) = ask(f, "GET", "/api/auth/session").await;
        assert_eq!(status, 200);
        assert!(String::from_utf8_lossy(&body).contains(&f.csrf));
    }
    println!("answered by the front without the pins: {native:#?}");
    println!(
        "pinned probes: {}, answered by the pins: {pinned_here}",
        probes.len()
    );
}
