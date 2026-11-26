//! A front that runs without Node (noevia#2988) has no Core to prove ownership: the local proof holds
//! with no network, and only this process's own foreground work still defers the outbox and media
//! workers. Beside Node the proof still needs Core's answer (an unreachable Core is "unconfirmed").
#![allow(clippy::unwrap_used)]
use embedding_worker::http::Http;

const DEAD: &str = "http://127.0.0.1:9";
const START: &str = "0123456789abcdef0123456789abcdef";

fn http() -> Http {
    Http::new("", None, "http://127.0.0.1:9", None).unwrap()
}

#[tokio::test]
async fn the_local_proof_needs_no_core_and_yields_to_foreground_work() {
    let h = http().with_local_ownership();
    assert!(h.ownership(DEAD, "t", START).await.is_ok());
    assert!(h.outbox_ready(DEAD, "t", START).await.unwrap());
    assert!(h.media_ready(DEAD, "t", START, true).await.unwrap());
    assert!(h.media_ready(DEAD, "t", START, false).await.unwrap());
    // Nothing to tell: the media hint is a no-op, not an error.
    assert!(h
        .source_changed(DEAD, "t", START, "u", "p", "f")
        .await
        .is_ok());
    // It still yields to this process's own foreground work (one test: the count is process-wide).
    let busy = embedding_worker::foreground::enter();
    assert!(!h.outbox_ready(DEAD, "t", START).await.unwrap());
    assert!(!h.media_ready(DEAD, "t", START, true).await.unwrap());
    // A background-only media pass does not look at the foreground.
    assert!(h.media_ready(DEAD, "t", START, false).await.unwrap());
    drop(busy);
    assert!(h.outbox_ready(DEAD, "t", START).await.unwrap());
}

#[tokio::test]
async fn beside_node_an_unreachable_core_is_still_unconfirmed() {
    let h = http();
    assert!(h.ownership(DEAD, "t", START).await.is_err());
    assert!(h.outbox_ready(DEAD, "t", START).await.is_err());
    assert!(h
        .source_changed(DEAD, "t", START, "u", "p", "f")
        .await
        .is_err());
}
