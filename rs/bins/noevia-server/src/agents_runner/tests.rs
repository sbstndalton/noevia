#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
//! The runner's rules with a mock engine (no network, never the live engine ports).
use super::*;
use std::sync::atomic::AtomicUsize;

const A: &str = "qa-user-a";

/// A mock engine: records every call; `complete` answers `answer` after `delay` (a dropped call is
/// seen through `dropped`).
struct Mock {
    rows: Mutex<Vec<Value>>,
    answer: Mutex<Value>,
    delay: Duration,
    model_calls: AtomicUsize,
    complete_calls: AtomicUsize,
    bodies: Mutex<Vec<Value>>,
    dropped: Arc<AtomicUsize>,
    preferred: Option<String>,
}

struct DropFlag(Arc<AtomicUsize>, bool);
impl Drop for DropFlag {
    fn drop(&mut self) {
        if !self.1 {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl Mock {
    fn new(rows: Vec<Value>, answer: Value, delay: Duration) -> Arc<Mock> {
        Arc::new(Mock {
            rows: Mutex::new(rows),
            answer: Mutex::new(answer),
            delay,
            model_calls: AtomicUsize::new(0),
            complete_calls: AtomicUsize::new(0),
            bodies: Mutex::new(Vec::new()),
            dropped: Arc::new(AtomicUsize::new(0)),
            preferred: None,
        })
    }
}

impl Engine for Mock {
    fn models(&self) -> BoxFut<'_, Option<Vec<Value>>> {
        self.model_calls.fetch_add(1, Ordering::SeqCst);
        let rows = self.rows.lock().unwrap().clone();
        Box::pin(async move { Some(rows) })
    }
    fn complete(&self, body: Value, _timeout: Duration) -> BoxFut<'_, Result<Value, ()>> {
        self.complete_calls.fetch_add(1, Ordering::SeqCst);
        self.bodies.lock().unwrap().push(body);
        let answer = self.answer.lock().unwrap().clone();
        let delay = self.delay;
        let dropped = Arc::clone(&self.dropped);
        Box::pin(async move {
            let mut flag = DropFlag(dropped, false);
            tokio::time::sleep(delay).await;
            flag.1 = true;
            Ok(answer)
        })
    }
    fn preferred(&self) -> Option<String> {
        self.preferred.clone()
    }
}

fn chat_rows() -> Vec<Value> {
    vec![
        json!({"id": "qa-embedder", "status": {"value": "loaded", "args": ["--embedding"]}}),
        json!({"id": "qa-chat-model", "status": {"value": "loaded", "args": ["-c", "8192"]}}),
        json!({"id": "qa-other-model", "status": {"value": "unloaded"}}),
        json!({"id": "qa-sleeper", "status": {"value": "sleeping"}}),
    ]
}

fn answer(content: &str, model: &str, tin: i64, tout: i64) -> Value {
    json!({"model": model, "choices": [{"message": {"role": "assistant", "content": content}}],
           "usage": {"prompt_tokens": tin, "completion_tokens": tout}})
}

fn good_brief() -> String {
    r#"{"title":"QA morning","points":["Nothing urgent."]}"#.to_owned()
}

fn timing() -> Timing {
    Timing {
        quiet: Duration::from_millis(150),
        poll: Duration::from_millis(10),
        no_model_notice: Duration::from_millis(80),
        max_wait: Duration::from_secs(30),
    }
}

fn service(engine: Arc<Mock>, held: Arc<AtomicUsize>) -> (tempfile::TempDir, Arc<Service>) {
    let d = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(d.path()).unwrap());
    let h = Arc::clone(&held);
    let svc = Service::new(
        store,
        Some(engine as Arc<dyn Engine>),
        timing(),
        Arc::new(move || h.load(Ordering::SeqCst)),
        Some(d.path().join(LOCK_FILE)),
    );
    (d, svc)
}

fn start(svc: &Arc<Service>) -> String {
    let id = svc
        .store
        .create_run(
            A,
            "brief",
            "manual",
            BRIEF_CHANNEL,
            "Daily brief",
            crate::identity::now_ms(),
        )
        .unwrap()
        .unwrap();
    svc.spawn(A.into(), id.clone());
    id
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn state(svc: &Service, id: &str) -> String {
    svc.store.run(A, id).unwrap().unwrap().state
}

#[test]
fn pick_model_takes_only_a_loaded_chat_model() {
    assert_eq!(
        pick_model(&chat_rows(), None).as_deref(),
        Some("qa-chat-model")
    );
    assert_eq!(
        pick_model(&chat_rows(), Some("qa-other-model")).as_deref(),
        Some("qa-chat-model")
    );
    let two = vec![
        json!({"id": "qa-a", "status": {"value": "loaded"}}),
        json!({"id": "qa-b", "status": {"value": "loaded"}}),
    ];
    assert_eq!(pick_model(&two, None), None, "ambiguous: wait, never guess");
    assert_eq!(pick_model(&two, Some("qa-b")).as_deref(), Some("qa-b"));
    let none = vec![
        json!({"id": "qa-sleeper", "status": {"value": "sleeping"}}),
        json!({"id": "qa-x", "status": {"value": "loading"}}),
    ];
    assert_eq!(pick_model(&none, Some("qa-sleeper")), None);
}

#[tokio::test]
async fn the_brief_sends_exactly_the_loaded_model_framed_and_posts_a_briefing() {
    let mock = Mock::new(
        chat_rows(),
        answer(&good_brief(), "qa-chat-model", 300, 40),
        Duration::from_millis(5),
    );
    let (_d, svc) = service(Arc::clone(&mock), Arc::new(AtomicUsize::new(0)));
    let id = start(&svc);
    until("done", || state(&svc, &id) == "done").await;
    let bodies = mock.bodies.lock().unwrap().clone();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["model"], "qa-chat-model");
    assert_eq!(bodies[0]["stream"], false);
    let user = bodies[0]["messages"][1]["content"].as_str().unwrap();
    assert!(
        user.contains("agent-facts"),
        "facts are inside the untrusted frame: {user}"
    );
    assert!(user.contains("finishedRuns"));
    // The engine was only listed and asked once: the trait has no load call at all, and the real
    // engine's one completion path asks the router not to load (see router_engine test).
    assert_eq!(mock.complete_calls.load(Ordering::SeqCst), 1);
    assert!(COMPLETION_PATH.ends_with("?autoload=false"));
    let feed = svc.store.feed(A, None, None, 10).unwrap();
    assert_eq!(feed.len(), 1);
    assert_eq!(feed[0].kind, "briefing");
    assert_eq!(feed[0].title, "QA morning");
    assert_eq!(feed[0].body["source"], "model");
    let run = svc.store.run(A, &id).unwrap().unwrap();
    assert_eq!(run.model.as_deref(), Some("qa-chat-model"));
    assert_eq!((run.tokens_in, run.tokens_out), (300, 40));
    let audit = svc.store.audit_entries(A, None, 50).unwrap();
    assert!(audit.iter().any(|a| a.action == "model.call"
        && a.outcome == "ok"
        && a.target.as_deref() == Some("qa-chat-model")));
    assert!(audit
        .iter()
        .any(|a| a.action == "run.end" && a.outcome == "done"));
}

#[tokio::test]
async fn a_bad_answer_posts_the_facts_not_a_repair() {
    let mock = Mock::new(
        chat_rows(),
        answer("Sure! Here is your brief: ...", "qa-chat-model", 10, 10),
        Duration::from_millis(1),
    );
    let (_d, svc) = service(mock, Arc::new(AtomicUsize::new(0)));
    let id = start(&svc);
    until("done", || state(&svc, &id) == "done").await;
    let feed = svc.store.feed(A, None, None, 10).unwrap();
    assert_eq!(feed[0].body["source"], "facts");
    assert_eq!(feed[0].title, "Daily brief");
}

#[tokio::test]
async fn with_no_model_loaded_it_waits_never_loads_and_says_so_once() {
    let rows = vec![json!({"id": "qa-other-model", "status": {"value": "unloaded"}})];
    let mock = Mock::new(
        rows,
        answer(&good_brief(), "qa-other-model", 1, 1),
        Duration::from_millis(1),
    );
    let (_d, svc) = service(Arc::clone(&mock), Arc::new(AtomicUsize::new(0)));
    let id = start(&svc);
    until("notice", || {
        svc.store.feed(A, None, None, 10).unwrap().len() == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let run = svc.store.run(A, &id).unwrap().unwrap();
    assert_eq!(
        (run.state.as_str(), run.reason.as_deref()),
        ("queued", Some("no-model"))
    );
    assert_eq!(
        mock.complete_calls.load(Ordering::SeqCst),
        0,
        "no model call, so nothing can load"
    );
    assert_eq!(
        svc.store.feed(A, None, None, 10).unwrap()[0].title,
        "Brief delayed: no model loaded"
    );
    assert_eq!(
        svc.store.feed(A, None, None, 10).unwrap().len(),
        1,
        "one notice only"
    );
    assert_eq!(svc.cancel(A, &id, "user").as_deref(), Some("cancelled"));
}

#[tokio::test]
async fn a_chat_turn_makes_the_run_step_aside_within_one_step_then_resume() {
    let mock = Mock::new(
        chat_rows(),
        answer(&good_brief(), "qa-chat-model", 5, 5),
        Duration::from_millis(400),
    );
    let (_d, svc) = service(Arc::clone(&mock), Arc::new(AtomicUsize::new(0)));
    let id = start(&svc);
    until("completion in flight", || {
        mock.complete_calls.load(Ordering::SeqCst) == 1
    })
    .await;
    let asked = Instant::now();
    svc.note_interactive(crate::identity::now_ms());
    until("the in-flight call is dropped", || {
        mock.dropped.load(Ordering::SeqCst) == 1
    })
    .await;
    assert!(
        asked.elapsed() < Duration::from_millis(100),
        "yielded in {:?}",
        asked.elapsed()
    );
    assert_eq!(state(&svc, &id), "queued");
    let events = svc.store.events(A, &id).unwrap();
    assert!(events.iter().any(|e| e.event == "step.yielded"));
    // Quiet again after the window: the step runs again and the run finishes.
    until("done", || state(&svc, &id) == "done").await;
    assert_eq!(mock.complete_calls.load(Ordering::SeqCst), 2);
    assert!(
        asked.elapsed() >= Duration::from_millis(150),
        "waited for the quiet window"
    );
}

#[tokio::test]
async fn a_held_admission_lease_keeps_the_run_waiting() {
    let held = Arc::new(AtomicUsize::new(1));
    let mock = Mock::new(
        chat_rows(),
        answer(&good_brief(), "qa-chat-model", 5, 5),
        Duration::from_millis(1),
    );
    let (_d, svc) = service(Arc::clone(&mock), Arc::clone(&held));
    let id = start(&svc);
    until("busy", || {
        svc.store.run(A, &id).unwrap().unwrap().reason.as_deref() == Some("busy")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(mock.complete_calls.load(Ordering::SeqCst), 0);
    held.store(0, Ordering::SeqCst);
    until("done", || state(&svc, &id) == "done").await;
}

#[tokio::test]
async fn the_kill_switch_cancels_the_run_pauses_and_audits() {
    let mock = Mock::new(
        chat_rows(),
        answer(&good_brief(), "qa-chat-model", 5, 5),
        Duration::from_secs(5),
    );
    let (_d, svc) = service(Arc::clone(&mock), Arc::new(AtomicUsize::new(0)));
    let id = start(&svc);
    until("completion in flight", || {
        mock.complete_calls.load(Ordering::SeqCst) == 1
    })
    .await;
    assert_eq!(svc.stop_user(A).unwrap(), 1);
    until("dropped", || mock.dropped.load(Ordering::SeqCst) == 1).await;
    assert_eq!(state(&svc, &id), "cancelled");
    assert!(svc.store.settings(A).unwrap().paused);
    let audit = svc.store.audit_entries(A, None, 50).unwrap();
    assert!(audit
        .iter()
        .any(|a| a.action == "stop" && a.detail_code.as_deref() == Some("cancelled:1")));
    assert!(audit.iter().any(|a| a.action == "run.cancel"));
    // Paused: a new run is refused.
    let now = crate::identity::now_ms();
    assert_eq!(
        svc.store
            .create_run(A, "brief", "manual", BRIEF_CHANNEL, "t", now)
            .unwrap(),
        Err(server_agents::Refusal::Paused)
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        svc.store.feed(A, None, None, 10).unwrap().is_empty(),
        "nothing posted after a stop"
    );
}

#[tokio::test]
async fn over_the_run_token_cap_fails_with_cap() {
    let mock = Mock::new(
        chat_rows(),
        answer(&good_brief(), "qa-chat-model", 40_000, 20_000),
        Duration::from_millis(1),
    );
    let (_d, svc) = service(mock, Arc::new(AtomicUsize::new(0)));
    let id = start(&svc);
    until("failed", || state(&svc, &id) == "failed").await;
    let run = svc.store.run(A, &id).unwrap().unwrap();
    assert_eq!(run.error_code.as_deref(), Some("cap"));
    let feed = svc.store.feed(A, None, None, 10).unwrap();
    assert_eq!(feed.len(), 1);
    assert_eq!(feed[0].kind, "update");
}

#[tokio::test]
async fn a_daily_cap_already_used_fails_before_any_model_call() {
    let mock = Mock::new(
        chat_rows(),
        answer(&good_brief(), "qa-chat-model", 1, 1),
        Duration::from_millis(1),
    );
    let (_d, svc) = service(Arc::clone(&mock), Arc::new(AtomicUsize::new(0)));
    let mut s = svc.store.settings(A).unwrap();
    s.daily_token_cap = 100; // below one call's estimate
    svc.store.put_settings(A, &s).unwrap();
    let id = start(&svc);
    until("failed", || state(&svc, &id) == "failed").await;
    assert_eq!(
        svc.store
            .run(A, &id)
            .unwrap()
            .unwrap()
            .error_code
            .as_deref(),
        Some("cap")
    );
    assert_eq!(mock.complete_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_answer_from_another_model_is_discarded() {
    let mock = Mock::new(
        chat_rows(),
        answer(&good_brief(), "qa-other-model", 1, 1),
        Duration::from_millis(1),
    );
    let (_d, svc) = service(mock, Arc::new(AtomicUsize::new(0)));
    let id = start(&svc);
    until("failed", || state(&svc, &id) == "failed").await;
    assert_eq!(
        svc.store
            .run(A, &id)
            .unwrap()
            .unwrap()
            .error_code
            .as_deref(),
        Some("model-changed")
    );
    assert!(svc
        .store
        .feed(A, None, None, 10)
        .unwrap()
        .iter()
        .all(|f| f.kind != "briefing"));
}

#[tokio::test]
async fn another_front_holding_the_runner_lock_refuses_the_run() {
    let mock = Mock::new(
        chat_rows(),
        answer(&good_brief(), "qa-chat-model", 1, 1),
        Duration::from_millis(1),
    );
    let (d, svc) = service(Arc::clone(&mock), Arc::new(AtomicUsize::new(0)));
    let other = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(d.path().join(LOCK_FILE))
        .unwrap();
    rustix::fs::flock(&other, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    let id = start(&svc);
    until("failed", || state(&svc, &id) == "failed").await;
    assert_eq!(
        svc.store
            .run(A, &id)
            .unwrap()
            .unwrap()
            .error_code
            .as_deref(),
        Some("other-front")
    );
    assert_eq!(mock.complete_calls.load(Ordering::SeqCst), 0);
}

/// The real engine against a synthetic router on 127.0.0.1 (an ephemeral port, never a live one):
/// the runner's only calls are `GET /models` and `POST /v1/chat/completions?autoload=false`.
#[tokio::test]
async fn the_router_calls_are_the_listing_and_one_completion_without_autoload() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen2 = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            let mut buf = vec![0u8; 65536];
            let mut n = 0;
            while let Ok(k) = s.read(&mut buf[n..]).await {
                if k == 0 {
                    break;
                }
                n += k;
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let len = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if body.len() >= len {
                        break;
                    }
                }
            }
            let text = String::from_utf8_lossy(&buf[..n]).to_string();
            let line = text.lines().next().unwrap_or("").to_owned();
            let model_in_body = text
                .split_once("\r\n\r\n")
                .map(|(_, b)| b.to_owned())
                .unwrap_or_default();
            seen2
                .lock()
                .unwrap()
                .push(format!("{line} {model_in_body}"));
            let reply = if line.starts_with("GET /models ") {
                json!({"data": chat_rows()}).to_string()
            } else {
                answer(&good_brief(), "qa-chat-model", 1, 1).to_string()
            };
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).as_bytes()).await;
        }
    });
    let router = crate::model_maint::router::Router::new(&format!("http://{addr}"), None).unwrap();
    let rows = router_models(&router).await;
    assert_eq!(pick_model(&rows, None).as_deref(), Some("qa-chat-model"));
    let body = request_body("qa-chat-model", &brief::Facts::default());
    let reply = router
        .send_raw(
            reqwest::Method::POST,
            COMPLETION_PATH,
            Some(&body),
            None,
            &[],
            Duration::from_secs(5),
        )
        .await
        .unwrap();
    assert!(reply.ok);
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2);
    assert!(seen[0].starts_with("GET /models HTTP/1.1"), "{seen:?}");
    assert!(
        seen[1].starts_with("POST /v1/chat/completions?autoload=false HTTP/1.1"),
        "{seen:?}"
    );
    assert!(seen[1].contains("\"model\":\"qa-chat-model\""));
    assert!(seen
        .iter()
        .all(|s| !s.contains("/models/load") && !s.contains("/load")));
}

async fn router_models(router: &crate::model_maint::router::Router) -> Vec<Value> {
    let reply = router.models(None).await.unwrap();
    crate::model_maint::router::rows(&reply.body)
        .cloned()
        .unwrap()
}

#[test]
fn busy_counts_leases_and_the_quiet_window() {
    let held = Arc::new(AtomicUsize::new(0));
    let mock = Mock::new(vec![], json!({}), Duration::ZERO);
    let (_d, svc) = service(mock, Arc::clone(&held));
    let now = 1_000_000;
    assert!(!svc.busy(now));
    svc.note_interactive(now);
    assert!(svc.busy(now + 100));
    assert!(!svc.busy(now + 151));
    held.store(2, Ordering::SeqCst);
    assert!(svc.busy(now + 10_000));
}
