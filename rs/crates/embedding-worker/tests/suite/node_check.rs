//! noevia#3259 and chat executor slice 2: the local (front-only) embedding ownership proof also asks, at run time,
//! that Node is provably absent, so two owners never run at once; and `with_node_takeover` lets a paired front
//! take over only while that proof holds. A Node that answers keeps the paired proof it always had.
#![allow(clippy::unwrap_used)]
use embedding_worker::http::{Http, NodeAbsent};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const DEAD: &str = "http://127.0.0.1:9";
const START: &str = "0123456789abcdef0123456789abcdef";
const PROOF: &str = r#"{"protocol":"rust-embedding-worker-v1","start":"0123456789abcdef0123456789abcdef","nodeWorkersStopped":true,"indexOutboxStopped":true,"mediaWorkersStopped":true,"foregroundBusy":false}"#;

fn http() -> Http {
    Http::new("", None, "http://127.0.0.1:9", None).unwrap()
}

/// A switchable verdict and a count of how often it was asked.
fn verdict(absent: Arc<AtomicBool>, asked: Arc<AtomicUsize>) -> NodeAbsent {
    Arc::new(move || {
        asked.fetch_add(1, Ordering::SeqCst);
        let v = absent.load(Ordering::SeqCst);
        Box::pin(async move { v })
    })
}

/// A Node that answers every request with `body` (200), so the paired proof can be had.
async fn node_answering(body: &'static str) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf).await;
                let r = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(r.as_bytes()).await;
            });
        }
    });
    base
}

#[tokio::test]
async fn front_only_runs_only_while_node_is_provably_absent() {
    let absent = Arc::new(AtomicBool::new(true));
    let asked = Arc::new(AtomicUsize::new(0));
    let h = http()
        .with_local_ownership()
        .with_node_check(verdict(absent.clone(), asked.clone()));
    // Node absent: as the local proof always was (no network needed).
    assert!(h.ownership(DEAD, "t", START).await.is_ok());
    assert!(h.outbox_ready(DEAD, "t", START).await.unwrap());
    assert!(h.media_ready(DEAD, "t", START, true).await.unwrap());
    assert!(h.media_ready(DEAD, "t", START, false).await.unwrap());
    assert_eq!(
        asked.load(Ordering::SeqCst),
        4,
        "asked at every proof, never cached"
    );
    // A Node turns up: every proof refuses at once, so the owner stops instead of running beside it.
    absent.store(false, Ordering::SeqCst);
    assert!(h.ownership(DEAD, "t", START).await.is_err());
    assert!(!h.outbox_ready(DEAD, "t", START).await.unwrap());
    assert!(!h.media_ready(DEAD, "t", START, true).await.unwrap());
    assert!(!h.media_ready(DEAD, "t", START, false).await.unwrap());
    // It goes away again: ownership resumes.
    absent.store(true, Ordering::SeqCst);
    assert!(h.ownership(DEAD, "t", START).await.is_ok());
}

#[tokio::test]
async fn without_a_node_check_the_local_proof_is_as_before() {
    let h = http().with_local_ownership();
    assert!(h.ownership(DEAD, "t", START).await.is_ok());
    assert!(h.outbox_ready(DEAD, "t", START).await.unwrap());
}

#[tokio::test]
async fn takeover_needs_both_no_paired_proof_and_a_provably_absent_node() {
    let absent = Arc::new(AtomicBool::new(false));
    let asked = Arc::new(AtomicUsize::new(0));
    let h = http().with_node_takeover(verdict(absent.clone(), asked.clone()));
    // Node unreachable and not proven absent (hung, only just gone): unconfirmed, exactly as without the switch.
    assert!(h.ownership(DEAD, "t", START).await.is_err());
    assert!(h.outbox_ready(DEAD, "t", START).await.is_err());
    assert!(h.media_ready(DEAD, "t", START, true).await.is_err());
    assert!(h
        .source_changed(DEAD, "t", START, "u", "p", "f")
        .await
        .is_err());
    // Proven absent: the front's own proof stands in.
    absent.store(true, Ordering::SeqCst);
    assert!(h.ownership(DEAD, "t", START).await.is_ok());
    assert!(h.outbox_ready(DEAD, "t", START).await.unwrap());
    assert!(h.media_ready(DEAD, "t", START, true).await.unwrap());
    assert!(h
        .source_changed(DEAD, "t", START, "u", "p", "f")
        .await
        .is_ok());
}

#[tokio::test]
async fn takeover_never_overrides_a_node_that_answers() {
    // Node answers with its proof: that is the proof, whatever the presence check says.
    let node = node_answering(PROOF).await;
    let asked = Arc::new(AtomicUsize::new(0));
    let h = http().with_node_takeover(verdict(Arc::new(AtomicBool::new(true)), asked.clone()));
    assert!(h.ownership(&node, "t", START).await.is_ok());
    assert_eq!(
        asked.load(Ordering::SeqCst),
        0,
        "a paired proof needs no takeover"
    );

    // Node answers but does not confirm (its workers are not stopped, or a different start): no takeover
    // (the real check sees the listener, so it says present).
    let node = node_answering(
        r#"{"protocol":"rust-embedding-worker-v1","start":"0123456789abcdef0123456789abcdef","nodeWorkersStopped":false}"#,
    )
    .await;
    let h = http().with_node_takeover(verdict(Arc::new(AtomicBool::new(false)), Arc::default()));
    assert!(h.ownership(&node, "t", START).await.is_err());
}

#[tokio::test]
async fn beside_node_without_the_takeover_switch_nothing_changes() {
    let h = http();
    assert!(h.ownership(DEAD, "t", START).await.is_err());
    assert!(h.outbox_ready(DEAD, "t", START).await.is_err());
}
