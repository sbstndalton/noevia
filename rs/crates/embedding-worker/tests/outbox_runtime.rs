#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod support;
use embedding_worker::{fill::Store, http::Http, runtime, Index, Options};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use support::*;
fn queued_media_source(
    file: serde_json::Value,
) -> (
    tempfile::TempDir,
    embedding_worker::sqlite::SqlStore,
    std::path::PathBuf,
) {
    let (tmp, mut store) = seed();
    store.seed.next = None;
    let user = "11111111-1111-4111-8111-111111111111";
    let auth = rusqlite::Connection::open(store.root.join("cowork.db")).unwrap();
    auth.execute("INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?,'notify','notify','Synthetic','member','synthetic','notify',0,0)",[user]).unwrap();
    let dir = store.root.join("users").join(user);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("projects.json"),
        serde_json::json!({"projects":[{"id":"p","files":[file]}]}).to_string(),
    )
    .unwrap();
    server_projects::outbox::enqueue(
        &dir,
        &[server_projects::outbox::Job {
            kind: "index",
            project: "p",
            file: Some("a.md"),
            payload: None,
        }],
        1,
    )
    .unwrap();
    // Exercise the last permitted text attempt: media failure must never exhaust it.
    rusqlite::Connection::open(dir.join("index-outbox.db"))
        .unwrap()
        .execute("UPDATE jobs SET attempts=4", [])
        .unwrap();
    (tmp, store, dir)
}
fn outbox_ready_reply(path: &str) -> (u16, String) {
    if path == "/internal/embedding-worker-owner" {
        let mut proof: serde_json::Value = serde_json::from_str(PROOF).unwrap();
        proof["indexOutboxStopped"] = true.into();
        proof["foregroundBusy"] = false.into();
        return (200, proof.to_string());
    }
    default_reply(path)
}
async fn media_notification_preserves_text(fail: bool) {
    let text = (0..400)
        .map(|n| format!("unique synthetic paragraph {n:04}. "))
        .collect::<String>();
    let (_tmp, store, dir) = queued_media_source(serde_json::json!({"name":"a.md","content":text}));
    let verify = store.clone();
    let notices = Arc::new(AtomicUsize::new(0));
    let prepared = Arc::new(AtomicBool::new(false));
    let (seen, ready, path) = (notices.clone(), prepared.clone(), dir.join("rag/p.db"));
    let stub = server(move |route, _| {
        if route == "/internal/embedding-worker-owner/source-changed" {
            seen.fetch_add(1, Ordering::SeqCst);
            let rows = rusqlite::Connection::open_with_flags(
                &path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .ok()
            .and_then(|db| {
                db.query_row("SELECT COUNT(*) FROM chunks WHERE file='a.md'", [], |r| {
                    r.get::<_, i64>(0)
                })
                .ok()
            })
            .unwrap_or(0);
            ready.store(rows > 0, Ordering::SeqCst);
            if fail {
                return (
                    503,
                    r#"{"error":"private credential must not be recorded"}"#.into(),
                );
            }
        }
        outbox_ready_reply(route)
    })
    .await;
    let http = Http::new(&stub.base, None, &stub.base, None).unwrap();
    let worker = runtime::start(
        store,
        http,
        stub.base.clone(),
        "synthetic-token".into(),
        START.into(),
        Options::default(),
        None,
    )
    .unwrap();
    let completed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !server_projects::outbox::jobs(&dir).unwrap().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .is_ok();
    // A new two-second drain must not retry a dropped media notification. A run deferred by a
    // missed ownership proof (rs#669) runs again and notifies again, as Node's indexSource does,
    // so the count is taken at completion: the drain after it adds nothing.
    let at_completion = notices.load(Ordering::SeqCst);
    if completed {
        tokio::time::sleep(std::time::Duration::from_millis(2200)).await;
    }
    // Join even on the failing baseline, before asserting, so an expected red
    // result cannot leave background tasks behind during runtime teardown.
    worker.shutdown().await;
    assert!(
        completed,
        "text job must complete on its last attempt even when media notification fails"
    );
    assert!(at_completion >= 1, "notify independently of text success");
    assert_eq!(
        notices.load(Ordering::SeqCst),
        at_completion,
        "a completed job's dropped notification is never retried"
    );
    assert!(
        !prepared.load(Ordering::SeqCst),
        "notify before source preparation, matching Node"
    );
    let index = Index {
        user: Some("11111111-1111-4111-8111-111111111111".into()),
        project: "p".into(),
    };
    assert_eq!(
        verify.remaining(&index, &target("active")).unwrap(),
        0,
        "text vectors must finish despite media failure"
    );
    let db = rusqlite::Connection::open(dir.join("rag/p.db")).unwrap();
    assert!(
        db.query_row(
            "SELECT COUNT(*) FROM chunks WHERE file='a.md' AND direct=0",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap()
            > 1
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn media_notification_is_sent_once_before_source_preparation() {
    media_notification_preserves_text(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_media_notification_does_not_fail_text_or_retry_notification() {
    media_notification_preserves_text(true).await;
}
/// noevia-rs#669: the publication proof taken while a source is prepared must answer within
/// 250 ms. Under load it can miss that window; the pass then loses ownership and must yield the
/// job uncharged, not fail it on its last text attempt. Here every ownership answer of the first
/// run is held 400 ms, so its proof always misses; the second run is answered at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missed_ownership_proof_on_last_attempt_defers_instead_of_failing() {
    let (_tmp, store, dir) =
        queued_media_source(serde_json::json!({"name":"a.md","content":"synthetic text"}));
    let notices = Arc::new(AtomicUsize::new(0));
    let seen = notices.clone();
    let stub = server_async(move |route, _| {
        let seen = seen.clone();
        async move {
            if route == "/internal/embedding-worker-owner/source-changed" {
                seen.fetch_add(1, Ordering::SeqCst);
            } else if route == "/internal/embedding-worker-owner"
                && seen.load(Ordering::SeqCst) == 1
            {
                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            }
            outbox_ready_reply(&route)
        }
    })
    .await;
    let http = Http::new(&stub.base, None, &stub.base, None).unwrap();
    let worker = runtime::start(
        store,
        http,
        stub.base.clone(),
        "synthetic-token".into(),
        START.into(),
        Options::default(),
        None,
    )
    .unwrap();
    let db = rusqlite::Connection::open(dir.join("index-outbox.db")).unwrap();
    let state = || {
        db.query_row("SELECT state FROM jobs", [], |r| r.get::<_, String>(0))
            .ok()
    };
    let settled = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while !server_projects::outbox::jobs(&dir).unwrap().is_empty()
            && state().as_deref() != Some("failed")
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .is_ok();
    let last = state();
    worker.shutdown().await;
    assert!(settled, "the job neither completed nor failed: {last:?}");
    assert_eq!(
        last, None,
        "a missed ownership proof must not fail the last text attempt"
    );
    assert!(
        notices.load(Ordering::SeqCst) >= 2,
        "the deferred job runs again"
    );
}

/// noevia-rs#905: the uncharged deferral of #669 is bounded. Here Core never proves ownership
/// within the publication window (every ownership answer is held 400 ms), so every pass of the
/// row loses its proof. After `deferral_limit` such passes in a row the last one is charged; on
/// the last text attempt that fails the row instead of deferring it every two seconds forever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ownership_that_never_proves_in_time_ends_the_row_within_the_bound() {
    let (_tmp, store, dir) =
        queued_media_source(serde_json::json!({"name":"a.md","content":"synthetic text"}));
    let passes = Arc::new(AtomicUsize::new(0));
    let seen = passes.clone();
    let stub = server_async(move |route, _| {
        let seen = seen.clone();
        async move {
            if route == "/internal/embedding-worker-owner/source-changed" {
                seen.fetch_add(1, Ordering::SeqCst);
            } else if route == "/internal/embedding-worker-owner" {
                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            }
            outbox_ready_reply(&route)
        }
    })
    .await;
    let http = Http::new(&stub.base, None, &stub.base, None).unwrap();
    let worker = runtime::start(
        store,
        http,
        stub.base.clone(),
        "synthetic-token".into(),
        START.into(),
        Options {
            deferral_limit: 3,
            deferral_backoff_ms: 10,
            ..Options::default()
        },
        None,
    )
    .unwrap();
    let db = rusqlite::Connection::open(dir.join("index-outbox.db")).unwrap();
    let state = || {
        db.query_row("SELECT state,attempts FROM jobs", [], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .ok()
    };
    let ended = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        while state().is_some_and(|(s, _)| s != "failed") {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .is_ok();
    let last = state();
    let at_end = passes.load(Ordering::SeqCst);
    worker.shutdown().await;
    assert!(
        ended,
        "the row was deferred forever: {last:?} after {at_end} passes"
    );
    assert_eq!(last, Some(("failed".to_owned(), 5)));
    assert_eq!(
        at_end, 3,
        "two uncharged deferrals, then the third pass is charged"
    );
}

/// noevia-rs#669 (after-stress): another test binary's TLS client reached the stub on a reused
/// port; the stub panicked on the non-UTF-8 hello and every later ownership request of the test
/// failed. A stray connection is dropped and the stub keeps answering.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stub_survives_a_stray_non_http_connection() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let stub = server(|path, _| default_reply(path)).await;
    let address = stub.base.trim_start_matches("http://").to_owned();
    let mut stray = tokio::net::TcpStream::connect(&address).await.unwrap();
    stray
        .write_all(&[
            0x16, 0x03, 0x01, 0x00, 0xf2, 0x01, 0x00, 0x00, 0xee, 0x03, 0x03,
        ])
        .await
        .unwrap();
    let mut gone = Vec::new();
    let _ = stray.read_to_end(&mut gone).await;
    let mut client = tokio::net::TcpStream::connect(&address).await.unwrap();
    client
        .write_all(b"GET /internal/embedding-worker-owner HTTP/1.1\r\nHost: stub\r\n\r\n")
        .await
        .unwrap();
    let mut answer = Vec::new();
    let _ = client.read_to_end(&mut answer).await;
    assert!(
        answer.starts_with(b"HTTP/1.1 200 "),
        "the stub stopped answering after a stray connection: {:?}",
        String::from_utf8_lossy(&answer)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_text_job_persists_a_bounded_sanitized_diagnostic() {
    let (_tmp, store, dir) =
        queued_media_source(serde_json::json!({"name":"a.md","textRef":"a".repeat(64)}));
    let stub = server(|path, _| outbox_ready_reply(path)).await;
    let http = Http::new(&stub.base, None, &stub.base, None).unwrap();
    let worker = runtime::start(
        store,
        http,
        stub.base.clone(),
        "synthetic-token".into(),
        START.into(),
        Options::default(),
        None,
    )
    .unwrap();
    let db = rusqlite::Connection::open(dir.join("index-outbox.db")).unwrap();
    wait_until(|| {
        db.query_row("SELECT state='failed' FROM jobs", [], |r| {
            r.get::<_, bool>(0)
        })
        .unwrap_or(false)
    })
    .await;
    worker.shutdown().await;
    let error: String = db
        .query_row("SELECT last_error FROM jobs", [], |r| r.get(0))
        .expect("failed text row must retain a diagnostic");
    let error: serde_json::Value = serde_json::from_str(&error).unwrap();
    assert_eq!(error["operation"], "prepare");
    assert_eq!(error["job"].as_str().unwrap().len(), 16);
    assert!(error["reason"].as_str().unwrap().len() < 64);
    assert!(!error.to_string().contains("a.md"));
    assert_eq!(
        db.query_row("SELECT attempts FROM jobs", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        5
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn final_attempt_text_preparation_failure_still_notifies_media() {
    for failed_notification in [false, true] {
        let (_tmp, store, dir) =
            queued_media_source(serde_json::json!({"name":"a.md","textRef":"a".repeat(64)}));
        let notices = Arc::new(AtomicUsize::new(0));
        let seen = notices.clone();
        let stub = server(move |path, _| {
            if path == "/internal/embedding-worker-owner/source-changed" {
                seen.fetch_add(1, Ordering::SeqCst);
                if failed_notification {
                    return (503, "{}".into());
                }
            }
            outbox_ready_reply(path)
        })
        .await;
        let http = Http::new(&stub.base, None, &stub.base, None).unwrap();
        let worker = runtime::start(
            store,
            http,
            stub.base.clone(),
            "synthetic-token".into(),
            START.into(),
            Options::default(),
            None,
        )
        .unwrap();
        let db = rusqlite::Connection::open(dir.join("index-outbox.db")).unwrap();
        let failed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !db
                .query_row("SELECT state='failed' FROM jobs", [], |r| {
                    r.get::<_, bool>(0)
                })
                .unwrap_or(false)
            {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .is_ok();
        worker.shutdown().await;
        assert!(
            failed,
            "missing text must still fail its final text attempt"
        );
        assert_eq!(
            notices.load(Ordering::SeqCst),
            1,
            "notify media even when text preparation fails"
        );
        let (attempts, error): (i64, String) = db
            .query_row("SELECT attempts,last_error FROM jobs", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(attempts, 5);
        let error: serde_json::Value = serde_json::from_str(&error).unwrap();
        assert_eq!(
            error["operation"], "prepare",
            "media errors must not replace text diagnostics"
        );
        assert!(
            !dir.join("rag/p.db").exists(),
            "no text index is created for a missing blob"
        );
    }
}
