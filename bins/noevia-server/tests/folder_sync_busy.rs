//! Council p22-1: the front's folder sync asks Core whether it tunes (`FrontHost::busy`, folder_sync.rs) on
//! Core's trusted bridge `POST /internal/models/tuning-active` (core rust-folder-sync-tuning.cjs): `{}` in,
//! `{"active": bool}` out, with the per-start store token. Only a clear `200 {"active":false}` lets a scan
//! run; Core tuning, Core refusing, a Core without the bridge (404), a Core that does not answer in time
//! and a Core that is not there all defer it. A scripted Core over 127.0.0.1 only; QA-named data; no engine.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use model_folder_sync::Host;
use noevia_server::{config::Config, folder_sync::FrontHost, App};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const SECRET: &str = "qa-store-token-0123456789abcdef0123456789";

/// What the scripted Core answers the tuning question: (status, body, delay in ms).
type Script = Arc<Mutex<(u16, String, u64)>>;
/// Every request Core saw: (method, target, lower-cased head, body).
type Seen = Arc<Mutex<Vec<(String, String, String, String)>>>;

async fn core(script: Script, seen: Seen) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = listener.accept().await {
            let (script, seen) = (Arc::clone(&script), Arc::clone(&seen));
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let (head, body) = loop {
                    let Ok(n) = c.read(&mut chunk).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let t = String::from_utf8_lossy(&buf).into_owned();
                    if let Some((h, b)) = t.split_once("\r\n\r\n") {
                        let want = h
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length: ")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if b.len() >= want {
                            break (h.to_owned(), b.to_owned());
                        }
                    }
                };
                let mut words = head.split_whitespace();
                let (method, target) = (
                    words.next().unwrap_or("").to_owned(),
                    words.next().unwrap_or("").to_owned(),
                );
                seen.lock().unwrap().push((
                    method.clone(),
                    target.clone(),
                    head.to_ascii_lowercase(),
                    body.clone(),
                ));
                let (code, text, delay) = if target == "/internal/models/tuning-active" {
                    script.lock().unwrap().clone()
                } else {
                    (404, r#"{"error":"Not found"}"#.to_owned(), 0)
                };
                tokio::time::sleep(Duration::from_millis(delay)).await;
                let out = format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
                let _ = c.write_all(out.as_bytes()).await;
            });
        }
    });
    port
}

fn app(core_port: u16, dir: &std::path::Path) -> Arc<App> {
    let env: HashMap<String, String> = [
        (
            "NOEVIA_LEGACY_UPSTREAM",
            format!("http://127.0.0.1:{core_port}"),
        ),
        ("UI_DATA_DIR", dir.display().to_string()),
        ("PUBLIC_ORIGIN", "http://127.0.0.1:9".to_owned()),
        ("NOEVIA_PROJECT_STORE_TOKEN", SECRET.to_owned()),
        ("NOEVIA_RUST_FOLDER_SYNC", "rust".to_owned()),
        ("MODEL_LOADER_URL", "http://127.0.0.1:9".to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap())
}

/// `busy()` as the scan calls it: on a blocking thread that drives the runtime.
async fn busy(app: &Arc<App>) -> bool {
    let host = FrontHost::new(Arc::clone(app), tokio::runtime::Handle::current());
    tokio::task::spawn_blocking(move || host.busy())
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_core_saying_it_does_not_tune_lets_a_scan_run() {
    let dir = tempfile::tempdir().unwrap();
    let script: Script = Arc::new(Mutex::new((200, r#"{"active":false}"#.into(), 0)));
    let seen: Seen = Arc::default();
    let port = core(Arc::clone(&script), Arc::clone(&seen)).await;
    let app = app(port, dir.path());

    assert!(!busy(&app).await, "Core is free: the scan runs");
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let (method, target, head, body) = &seen[0];
        assert_eq!(method, "POST");
        assert_eq!(target, "/internal/models/tuning-active");
        assert!(
            head.contains(&format!(
                "x-noevia-store-token: {}",
                SECRET.to_ascii_lowercase()
            )),
            "the trusted front's token"
        );
        assert!(!head.contains("x-forwarded-for") && !head.contains("x-noevia-client-ip"));
        assert_eq!(body, "{}");
    }

    for (status, body, why) in [
        (
            200,
            r#"{"active":true}"#,
            "Core's calibrator or auto-tuner runs",
        ),
        (
            503,
            r#"{"error":"Tuning state is unavailable."}"#,
            "Core cannot tell",
        ),
        (
            404,
            r#"{"error":"Not found"}"#,
            "a Core without the bridge (or the switch unset there)",
        ),
        (
            400,
            r#"{"error":"Invalid tuning question."}"#,
            "Core refuses the question",
        ),
        (200, r#"{"active":"false"}"#, "not a boolean"),
        (200, r#"{}"#, "no answer in the body"),
        (200, "not json", "not JSON"),
    ] {
        *script.lock().unwrap() = (status, body.into(), 0);
        assert!(busy(&app).await, "{why}: busy");
    }

    // The same question is asked again on every scan (no cache): free again, the scan runs.
    *script.lock().unwrap() = (200, r#"{"active":false}"#.into(), 0);
    assert!(!busy(&app).await);
    assert_eq!(seen.lock().unwrap().len(), 9);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_core_that_is_slow_or_gone_defers_the_scan() {
    let dir = tempfile::tempdir().unwrap();
    // Slower than the front's 5 s wait.
    let script: Script = Arc::new(Mutex::new((200, r#"{"active":false}"#.into(), 7000)));
    let port = core(script, Arc::default()).await;
    let app_slow = app(port, dir.path());
    let started = std::time::Instant::now();
    assert!(busy(&app_slow).await, "no answer in time: busy");
    assert!(
        started.elapsed() < Duration::from_secs(7),
        "the front stops waiting at its own limit"
    );

    // Nothing listens on the Core address.
    let gone = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead = gone.local_addr().unwrap().port();
    drop(gone);
    let app_gone = app(dead, dir.path());
    assert!(busy(&app_gone).await, "Core unreachable: busy");
}
