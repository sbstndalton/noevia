//! The refusal pins end to end (pool item 8, council p32): the real front in front of a fake Node, once with
//! `NOEVIA_RUST_REFUSAL_PINS` unset and once with it set to `1`, asked every recorded probe the pins answer. Off,
//! nothing changes (what reached Node still does). On, a probe that reached Node no longer does and gets Node's
//! recorded refusal byte for byte, and a probe the front already answered natively gets the same answer as before.
//! Synthetic data only; every wait has a deadline.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use noevia_server::config::Config;
use noevia_server::refusal_pins;
use noevia_server::serve::{serve, Limits};
use std::collections::{BTreeSet, HashMap};
use std::net::SocketAddr;
use std::path::PathBuf;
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

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "noevia-server-refusal-pins-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("dist")).unwrap();
    std::fs::write(dir.join("dist/index.html"), "<!doctype html>").unwrap();
    std::fs::create_dir_all(dir.join("data")).unwrap();
    dir
}

async fn start_front(upstream: SocketAddr, tag: &str, pins: bool) -> SocketAddr {
    let dir = scratch(tag);
    let mut env: HashMap<&str, String> = HashMap::new();
    env.insert("NOEVIA_LEGACY_UPSTREAM", format!("http://{upstream}"));
    env.insert("UI_PORT", "1".to_string());
    env.insert("NOEVIA_WEB_DIST", dir.join("dist").display().to_string());
    env.insert("UI_DATA_DIR", dir.join("data").display().to_string());
    if pins {
        env.insert(refusal_pins::SWITCH, "1".to_string());
    }
    let config = Config::from_lookup(|k| env.get(k).cloned()).unwrap();
    assert_eq!(config.refusal_pins, pins);
    let app = noevia_server::App::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve(
        listener,
        app,
        Limits::default(),
        std::future::pending(),
    ));
    addr
}

/// `(status, headers, body)` of one plain request (no session, no body).
async fn ask(addr: SocketAddr, method: &str, path: &str) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let stream = TcpStream::connect(addr).await.unwrap();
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

/// Every recorded probe the pins answer, once per (method, path).
fn pinned_probes() -> Vec<(String, String)> {
    let rec = route_pins::embedded().unwrap();
    let mut out = BTreeSet::new();
    for s in &rec.stubs {
        for r in &s.refusals {
            if refusal_pins::reply_for(&r.method, &r.path).is_some() {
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
    assert!(!probes.is_empty(), "the recording holds pinned probes");
    let (node_off, hits_off) = recording_node().await;
    let (node_on, hits_on) = recording_node().await;
    let off = start_front(node_off, "off", false).await;
    let on = start_front(node_on, "on", true).await;
    let mut pinned_here = 0usize;
    for (method, path) in &probes {
        let before = hits_off.lock().unwrap().len();
        let (s_off, h_off, b_off) = ask(off, method, path).await;
        let reached_node = hits_off.lock().unwrap().len() > before;
        let before_on = hits_on.lock().unwrap().len();
        let (s_on, h_on, b_on) = ask(on, method, path).await;
        assert_eq!(
            hits_on.lock().unwrap().len(),
            before_on,
            "{method} {path} reached Node with the pins on"
        );
        assert!(header(&h_on, "x-upstream").is_none(), "{method} {path}");
        if reached_node {
            // Off: Node's answer, as today. On: the pin.
            assert_eq!(header(&h_off, "x-upstream"), Some("1"), "{method} {path}");
            pinned_here += 1;
            let pin = refusal_pins::reply_for(method, path).unwrap();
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
            // The front answered before its Node forward (its own gate or a residual answer): the pins change
            // nothing there.
            assert_eq!((s_on, &b_on), (s_off, &b_off), "{method} {path}");
        }
    }
    assert!(
        pinned_here > 0,
        "no pinned probe reached Node with the pins off"
    );
    println!(
        "pinned probes: {}, answered by the pins: {pinned_here}",
        probes.len()
    );
}
