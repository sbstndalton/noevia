//! Council p24-3: the front's folder sync over a scripted model manager and Core on 127.0.0.1
//! (`FrontHost`, folder_sync.rs; crates/model-folder-sync). A 404 is permanent only when the manager's
//! `detail` is its own "no such file" answer (noevia#2841 item 3): a 404 without it (a manager without the
//! route, a proxy while the manager restarts) is retried at the next scan; 400 and 409 stay permanent. The
//! registrations go out as `POST /api/v1/sections/{stem}/safe-defaults` with `{}`, and the never-retry list
//! lands in `model-folder-sync.json`. QA-named data only; no engine (no preset router: the unheld path).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use model_folder_sync::{FolderSync, Host, Report};
use noevia_server::{
    config::Config,
    folder_sync::{FrontHost, MANAGER_NO_FILE},
    App,
};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const SECRET: &str = "qa-store-token-0123456789abcdef0123456789";

/// The scripted answers: the listings in order, and per registration target the answers in order (an
/// exhausted queue answers 200).
#[derive(Default)]
struct Script {
    lists: VecDeque<String>,
    register: HashMap<String, VecDeque<(u16, String)>>,
}

/// Every request seen: (method, target, body).
type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

const SAFE: &str = "/safe-defaults";
const SECTIONS: &str = "/api/v1/sections/";

fn no_file() -> (u16, String) {
    (404, format!(r#"{{"detail":"{MANAGER_NO_FILE}"}}"#))
}

/// One listener plays both the model manager (`/api/v1/...`) and Core's tuning bridge (always free).
async fn serve(script: Arc<Mutex<Script>>, seen: Seen) -> u16 {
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
                seen.lock()
                    .unwrap()
                    .push((method.clone(), target.clone(), body.clone()));
                let (code, text) = {
                    let mut s = script.lock().unwrap();
                    if target == "/internal/models/tuning-active" {
                        (200, r#"{"active":false}"#.to_owned())
                    } else if method == "GET" && target == "/api/v1/models" {
                        let list = s.lists.pop_front().unwrap_or_else(|| "[]".to_owned());
                        (200, format!(r#"{{"models":[],"unregistered":{list}}}"#))
                    } else if method == "POST"
                        && target.starts_with(SECTIONS)
                        && target.ends_with(SAFE)
                    {
                        s.register
                            .get_mut(&target)
                            .and_then(VecDeque::pop_front)
                            .unwrap_or_else(|| (200, r#"{"section":{}}"#.to_owned()))
                    } else {
                        (404, r#"{"detail":"Not Found"}"#.to_owned())
                    }
                };
                let out = format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
                let _ = c.write_all(out.as_bytes()).await;
            });
        }
    });
    port
}

fn target(stem: &str) -> String {
    format!("{SECTIONS}{stem}{SAFE}")
}

fn app(port: u16, dir: &std::path::Path) -> Arc<App> {
    let env: HashMap<String, String> = [
        ("NOEVIA_LEGACY_UPSTREAM", format!("http://127.0.0.1:{port}")),
        ("UI_DATA_DIR", dir.display().to_string()),
        ("PUBLIC_ORIGIN", "http://127.0.0.1:9".to_owned()),
        ("NOEVIA_PROJECT_STORE_TOKEN", SECRET.to_owned()),
        ("NOEVIA_RUST_FOLDER_SYNC", "rust".to_owned()),
        ("MODEL_LOADER_URL", format!("http://127.0.0.1:{port}")),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap())
}

fn host(app: &Arc<App>) -> FrontHost {
    FrontHost::new(Arc::clone(app), tokio::runtime::Handle::current())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_registration_reads_the_managers_answer() {
    let dir = tempfile::tempdir().unwrap();
    let script = Arc::new(Mutex::new(Script::default()));
    {
        let mut s = script.lock().unwrap();
        s.register.insert(target("qa-gone"), [no_file()].into());
        s.register.insert(
            target("qa-route"),
            [(404, r#"{"detail":"Not Found"}"#.to_owned())].into(),
        );
        s.register.insert(
            target("qa-taken"),
            [(
                409,
                r#"{"detail":"settings already exist for this model"}"#.to_owned(),
            )]
            .into(),
        );
        s.register.insert(
            target("qa-draft"),
            [(
                400,
                r#"{"error":"draft heads are not registered on their own"}"#.to_owned(),
            )]
            .into(),
        );
        s.register.insert(
            target("qa-down"),
            [(503, format!(r#"{{"detail":"{MANAGER_NO_FILE}"}}"#))].into(),
        );
    }
    let seen: Seen = Arc::default();
    let port = serve(Arc::clone(&script), Arc::clone(&seen)).await;
    let app = app(port, dir.path());
    let h = host(&app);
    let results = tokio::task::spawn_blocking(move || {
        [
            "qa-ok", "qa-gone", "qa-route", "qa-taken", "qa-draft", "qa-down",
        ]
        .map(|stem| (stem, h.register(stem)))
    })
    .await
    .unwrap();
    let by = |stem: &str| results.iter().find(|(s, _)| *s == stem).unwrap().1.clone();
    assert!(by("qa-ok").is_ok());
    let gone = by("qa-gone").unwrap_err();
    assert!(
        gone.missing_file && gone.never_retry(),
        "the manager's own no-file 404"
    );
    assert_eq!(
        (gone.status, gone.message.as_str()),
        (Some(404), "model manager HTTP 404")
    );
    let route = by("qa-route").unwrap_err();
    assert!(
        !route.missing_file && !route.never_retry(),
        "a 404 without the answer"
    );
    let taken = by("qa-taken").unwrap_err();
    assert!(taken.never_retry() && !taken.missing_file);
    let draft = by("qa-draft").unwrap_err();
    assert!(draft.never_retry());
    assert_eq!(draft.message, "draft heads are not registered on their own");
    let down = by("qa-down").unwrap_err();
    assert!(!down.never_retry(), "the detail counts only on a 404");

    let seen = seen.lock().unwrap();
    assert_eq!(
        seen.len(),
        6,
        "one request per registration, no busy question"
    );
    for (method, t, body) in seen.iter() {
        assert_eq!(method, "POST");
        assert!(t.starts_with(SECTIONS) && t.ends_with(SAFE), "{t}");
        assert_eq!(body, "{}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scan_remembers_only_permanent_refusals_and_retries_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let script = Arc::new(Mutex::new(Script::default()));
    {
        let mut s = script.lock().unwrap();
        s.lists
            .push_back(r#"["qa-ok","qa-gone","qa-route","qa-taken"]"#.to_owned());
        // qa-ok is registered now; the others are still listed at the next scan.
        s.lists
            .push_back(r#"["qa-gone","qa-route","qa-taken"]"#.to_owned());
        s.register.insert(target("qa-gone"), [no_file()].into());
        // The route answers 404 once (a restarting proxy), then registers.
        s.register.insert(
            target("qa-route"),
            [(404, r#"{"detail":"Not Found"}"#.to_owned())].into(),
        );
        s.register.insert(
            target("qa-taken"),
            [(
                409,
                r#"{"detail":"settings already exist for this model"}"#.to_owned(),
            )]
            .into(),
        );
    }
    let seen: Seen = Arc::default();
    let port = serve(Arc::clone(&script), Arc::clone(&seen)).await;
    let app = app(port, dir.path());
    let state = dir.path().join(model_folder_sync::STATE_FILE);
    let sync = Arc::new(FolderSync::new(Some(state.clone())));

    let scan = |sync: &Arc<FolderSync>| {
        let (sync, h) = (Arc::clone(sync), host(&app));
        tokio::task::spawn_blocking(move || sync.run(&h))
    };
    let first = scan(&sync).await.unwrap();
    let Report::Done {
        added,
        skipped,
        failed,
        deferred,
        ..
    } = first.clone()
    else {
        panic!("{}", first.to_json())
    };
    assert_eq!(added, ["qa-ok"]);
    assert_eq!(skipped, ["qa-gone", "qa-taken"]);
    assert_eq!(failed, ["qa-route (model manager HTTP 404)"]);
    assert!(!deferred);
    assert_eq!(
        std::fs::read_to_string(&state).unwrap(),
        r#"{"skip":["qa-gone","qa-taken"]}"#
    );

    let second = scan(&sync).await.unwrap();
    let Report::Done {
        added,
        skipped,
        failed,
        ..
    } = second.clone()
    else {
        panic!("{}", second.to_json())
    };
    assert_eq!(
        added,
        ["qa-route"],
        "the 404 without the answer was retried"
    );
    assert_eq!(skipped, ["qa-gone", "qa-taken"]);
    assert!(failed.is_empty());

    let seen = seen.lock().unwrap();
    let posts = |stem: &str| {
        seen.iter()
            .filter(|(m, t, _)| m == "POST" && *t == target(stem))
            .count()
    };
    assert_eq!(posts("qa-ok"), 1);
    assert_eq!(posts("qa-gone"), 1, "never asked again");
    assert_eq!(posts("qa-taken"), 1, "never asked again");
    assert_eq!(posts("qa-route"), 2, "asked again at the next scan");
    // The unheld path asks Core before the scan and before each registration.
    let asked = seen
        .iter()
        .filter(|(_, t, _)| t == "/internal/models/tuning-active")
        .count();
    assert_eq!(asked, (1 + 4) + (1 + 1));
    // A restart reads the same never-retry list.
    assert_eq!(
        FolderSync::new(Some(state)).skipped(),
        ["qa-gone", "qa-taken"]
    );
}
