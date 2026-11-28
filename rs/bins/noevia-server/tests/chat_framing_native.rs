//! chat_framing_native.rs: the native turn's framing reasoner, reasoning trace and decision log, replayed
//! against core (tests/fixtures/framing-native.v1.json, written by tests/record_framing_native.cjs from core
//! 0e995b5) and the cases of core's deleted bridge tests (rust-chat-native.test.cjs: the condense,
//! reasoner-trace and gate-record ops).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::sync::Mutex;
use std::time::Duration;

use framing_reasoner::{Cancel, CompletionDeps, CompletionError, EngineCompletion};
use js_json::{wtf16, JValue};
use noevia_server::chat_framing_native as fx;

fn fixture() -> JValue {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/framing-native.v1.json"
    ))
    .unwrap();
    wtf16::parse(&text).unwrap()
}

fn js(v: &JValue) -> String {
    wtf16::stringify(v).unwrap()
}

/// `entry` without its `ms` (the recorder's clock was fixed; ours is real).
fn without_ms(v: &JValue) -> JValue {
    match v {
        JValue::Obj(items) => {
            JValue::Obj(items.iter().filter(|(k, _)| k != "ms").cloned().collect())
        }
        other => other.clone(),
    }
}

/// Scripted ports: what each call answers, and what was asked.
struct Ports {
    enabled: bool,
    model: String,
    admit: Result<bool, ()>,
    output: Result<String, CompletionError>,
    asked: Mutex<Vec<(String, JValue, JValue)>>,
    admitted: Mutex<Vec<(String, String)>>,
    logs: Mutex<Vec<JValue>>,
    hang: bool,
}

impl Ports {
    fn new(output: &str) -> Ports {
        Ports {
            enabled: true,
            model: " qa-reasoner ".into(),
            admit: Ok(true),
            output: Ok(output.into()),
            asked: Mutex::new(Vec::new()),
            admitted: Mutex::new(Vec::new()),
            logs: Mutex::new(Vec::new()),
            hang: false,
        }
    }
}

impl fx::ReasonerPorts for Ports {
    fn enabled(&self) -> bool {
        self.enabled
    }
    fn model(&self) -> String {
        self.model.clone()
    }
    async fn admit(&self, model: &str, answer_model: &str) -> Result<bool, ()> {
        self.admitted
            .lock()
            .unwrap()
            .push((model.into(), answer_model.into()));
        self.admit
    }
    async fn complete(
        &self,
        model: &str,
        messages: &JValue,
        schema: &JValue,
        cancel: &Cancel,
        _deadline: Duration,
    ) -> Result<String, CompletionError> {
        self.asked
            .lock()
            .unwrap()
            .push((model.into(), messages.clone(), schema.clone()));
        if self.hang {
            cancel.cancelled().await;
            return Err(CompletionError::Cancelled);
        }
        self.output.clone()
    }
    fn log(&self, entry: JValue) {
        self.logs.lock().unwrap().push(entry);
    }
}

#[test]
fn the_schema_and_the_system_prompt_are_cores() {
    let f = fixture();
    assert_eq!(js(&fx::packet_json_schema()), js(f.get("schema")));
    assert_eq!(fx::SYSTEM, f.get("system").as_str().unwrap());
}

#[tokio::test]
async fn every_recorded_condense_replays_byte_for_byte() {
    let f = fixture();
    let JValue::Arr(rows) = f.get("rows") else {
        panic!("rows")
    };
    assert_eq!(rows.len(), 6);
    for row in rows {
        let name = row.get("name").as_str().unwrap();
        let ports = Ports::new(row.get("output").as_str().unwrap());
        let got = fx::condense(
            &ports,
            "search",
            row.get("message").as_str().unwrap(),
            row.get("tool").as_str().unwrap(),
            row.get("resultText").as_str().unwrap(),
            "qa-answer",
            &Cancel::new(),
        )
        .await;
        // The request core's reasoner sent: the trimmed model, the two messages, the schema.
        let asked = ports.asked.lock().unwrap();
        let (model, messages, schema) = &asked[0];
        assert_eq!(
            model,
            row.get("request").get("model").as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            js(messages),
            js(row.get("request").get("messages")),
            "{name}"
        );
        assert_eq!(js(schema), js(f.get("schema")), "{name}");
        assert_eq!(
            *ports.admitted.lock().unwrap(),
            vec![("qa-reasoner".to_string(), "qa-answer".to_string())],
            "{name}: admitted with the turn's model as the answer model"
        );
        let result = row.get("result");
        match got {
            Some((rendered, trace)) => {
                assert_eq!(rendered, result.get("rendered").as_str().unwrap(), "{name}");
                assert_eq!(js(trace.get("packet")), js(result.get("packet")), "{name}");
                assert_eq!(trace.get("kind").as_str(), Some("search"));
                assert_eq!(trace.get("tool").as_str(), row.get("tool").as_str());
                assert!(trace.get("timings").get("reasonerMs").as_num().is_some());
            }
            None => assert!(
                result.get("reason").as_str().is_some(),
                "{name}: core skipped too"
            ),
        }
        let logs: Vec<String> = ports
            .logs
            .lock()
            .unwrap()
            .iter()
            .map(|e| js(&without_ms(e)))
            .collect();
        let JValue::Arr(want) = row.get("logs") else {
            panic!("logs")
        };
        // D4: a schema refusal is logged with its reason only (core adds the validator's `path: rule`).
        let want: Vec<String> = want
            .iter()
            .map(|e| {
                let e = without_ms(e);
                match (&e, e.get("reason").as_str()) {
                    (JValue::Obj(items), Some("schema")) => js(&JValue::Obj(
                        items
                            .iter()
                            .filter(|(k, _)| k != "detail")
                            .cloned()
                            .collect(),
                    )),
                    _ => js(&e),
                }
            })
            .collect();
        assert_eq!(logs, want, "{name}");
    }
}

#[tokio::test]
async fn every_skip_keeps_the_raw_result_and_a_refusal_never_calls_the_model() {
    let good =
        r#"{"packet_schema":1,"goal":"QA goal","facts":[],"constraints":[],"open_questions":[]}"#;
    let run = |p: Ports, kind: &'static str, tool: &'static str| async move {
        let r = fx::condense(&p, kind, "QA", tool, "QA raw", "qa-answer", &Cancel::new()).await;
        let reasons: Vec<String> = p
            .logs
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| e.get("reason").as_str().map(str::to_string))
            .collect();
        (r.is_none(), reasons, p.asked.lock().unwrap().len())
    };
    // off: nothing logged.
    let mut off = Ports::new(good);
    off.enabled = false;
    assert_eq!(run(off, "search", "qa_read").await, (true, vec![], 0));
    assert_eq!(
        run(Ports::new(good), "idea", "qa_read").await,
        (true, vec!["kind".into()], 0)
    );
    // The coworker page save is a write whatever the list says.
    let page = chat_prepare::toolboxes::PAGE_SAVE;
    assert_eq!(
        run(Ports::new(good), "action", page).await,
        (true, vec!["write-tool".into()], 0)
    );
    for blank in ["", "   "] {
        let mut p = Ports::new(good);
        p.model = blank.into();
        assert_eq!(
            run(p, "search", "qa_read").await,
            (true, vec!["no-model".into()], 0)
        );
    }
    let mut budget = Ports::new(good);
    budget.admit = Ok(false);
    assert_eq!(
        run(budget, "search", "qa_read").await,
        (true, vec!["budget".into()], 0)
    );
    let mut thrown = Ports::new(good);
    thrown.admit = Err(());
    assert_eq!(
        run(thrown, "search", "qa_read").await,
        (true, vec!["error".into()], 0)
    );
    let mut late = Ports::new(good);
    late.output = Err(CompletionError::Deadline);
    assert_eq!(
        run(late, "search", "qa_read").await,
        (true, vec!["deadline".into()], 1)
    );
    let mut failed = Ports::new(good);
    failed.output = Err(CompletionError::Status(500));
    assert_eq!(
        run(failed, "search", "qa_read").await,
        (true, vec!["error".into()], 1)
    );
    // A good packet on an action frame is handed on.
    assert!(!run(Ports::new(good), "action", "qa_read").await.0);
}

#[tokio::test]
async fn the_ops_input_checks_refuse_before_anything_runs() {
    // rust-chat-native.test.cjs: kind not text, an empty tool, a model past 400 units answered 400.
    let long = "m".repeat(401);
    for (kind, tool, model) in [
        ("", "qa_read", "qa"),
        ("search", "", "qa"),
        ("search", "qa_read", long.as_str()),
    ] {
        let p = Ports::new("{}");
        assert!(
            fx::condense(&p, kind, "QA", tool, "r", model, &Cancel::new())
                .await
                .is_none()
        );
        assert!(p.logs.lock().unwrap().is_empty() && p.asked.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_cancelled_condense_stops_the_completion() {
    let mut p = Ports::new("{}");
    p.hang = true;
    let cancel = Cancel::new();
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        c.cancel();
    });
    let r = tokio::time::timeout(
        Duration::from_secs(5),
        fx::condense(&p, "search", "QA", "qa_read", "r", "qa", &cancel),
    )
    .await
    .expect("the cancel ended the call");
    assert!(r.is_none());
    assert_eq!(
        p.logs.lock().unwrap()[0].get("reason").as_str(),
        Some("error")
    );
}

/// A loopback engine that answers every request with `status` (and `Location` for a redirect), counting them.
async fn engine(
    status: u16,
    body: &'static str,
) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            h.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut buf = vec![0u8; 65536];
            let _ = sock.read(&mut buf).await;
            let reply = format!(
                "HTTP/1.1 {status} X\r\nLocation: http://127.0.0.1:{}/elsewhere\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                addr.port(),
                body.len()
            );
            let _ = sock.write_all(reply.as_bytes()).await;
        }
    });
    (format!("http://{addr}/v1"), hits)
}

fn row(base: &str) -> JValue {
    wtf16::parse(&format!(
        r#"{{"id":"default","baseUrl":"{base}","apiKey":"qa-key","capabilities":{{"jsonSchemaParam":true}}}}"#
    ))
    .unwrap()
}

#[tokio::test]
async fn the_front_engine_refuses_a_redirect_and_sends_the_rows_key() {
    let client = noevia_server::chat_framing_native::client().unwrap();
    let (base, hits) = engine(302, "").await;
    let e = EngineCompletion::new(fx::FrontEngine::with_row(row(&base), client.clone()));
    let r = e
        .complete(
            "qa",
            &JValue::Arr(vec![]),
            &fx::packet_json_schema(),
            &Cancel::new(),
            Some(Duration::from_secs(5)),
        )
        .await;
    assert_eq!(r, Err(CompletionError::Status(302)));
    assert_eq!(
        hits.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "no follow, no retry"
    );
    let deps = fx::FrontEngine::with_row(row(&base), client.clone());
    let headers = deps.headers(
        &deps.provider(),
        vec![("Content-Type".into(), "application/json".into())],
    );
    assert!(headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("authorization") && v == "Bearer qa-key"));
    // An answer: its content.
    let (ok, _) = engine(200, r#"{"choices":[{"message":{"content":"OUT"}}]}"#).await;
    let e = EngineCompletion::new(fx::FrontEngine::with_row(row(&ok), client));
    let r = e
        .complete(
            "qa",
            &JValue::Arr(vec![]),
            &fx::packet_json_schema(),
            &Cancel::new(),
            Some(Duration::from_secs(5)),
        )
        .await;
    assert_eq!(r, Ok("OUT".into()));
}

fn packet() -> JValue {
    fixture().get("trace").get("packet").clone()
}

fn trace() -> JValue {
    let mut t = vec![
        ("kind".to_string(), JValue::Str("search".into())),
        (
            "tool".to_string(),
            JValue::Str("synthetic_web_search".into()),
        ),
        ("packet".to_string(), packet()),
    ];
    t.push((
        "timings".into(),
        JValue::Obj(vec![("reasonerMs".into(), JValue::Num(12.0))]),
    ));
    JValue::Obj(t)
}

fn opt_in(dir: &std::path::Path, on: bool) {
    std::fs::write(
        dir.join("chat-framing.json"),
        format!(r#"{{"autoAccept":false,"keepReasoningTraces":{on}}}"#),
    )
    .unwrap();
}

#[test]
fn the_trace_is_kept_only_when_the_person_opted_in_with_cores_line() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(fx::TRACE_FILE);
    // Not opted in (no file, or false): nothing written.
    assert!(!fx::reasoner_trace(
        dir.path(),
        dir.path(),
        &trace(),
        42.0,
        7.0
    ));
    opt_in(dir.path(), false);
    assert!(!fx::reasoner_trace(
        dir.path(),
        dir.path(),
        &trace(),
        42.0,
        7.0
    ));
    assert!(!file.exists());
    opt_in(dir.path(), true);
    assert!(fx::reasoner_trace(
        dir.path(),
        dir.path(),
        &trace(),
        42.0,
        7.0
    ));
    let line = std::fs::read_to_string(&file).unwrap();
    let mut got = wtf16::parse(line.trim_end()).unwrap();
    if let JValue::Obj(items) = &mut got {
        for (k, v) in items.iter_mut() {
            if k == "at" {
                assert!(v.as_str().unwrap().ends_with('Z'));
                *v = JValue::Str("<at>".into());
            }
        }
    }
    assert_eq!(
        js(&got),
        js(fixture().get("trace")),
        "appendTrace's line, key for key"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn a_refused_trace_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    opt_in(dir.path(), true);
    let with = |k: &str, v: JValue| {
        let JValue::Obj(mut items) = trace() else {
            unreachable!()
        };
        for item in items.iter_mut() {
            if item.0 == k {
                item.1 = v.clone();
            }
        }
        JValue::Obj(items)
    };
    let bad_packet = wtf16::parse(r#"{"goal":"not a packet"}"#).unwrap();
    for (t, chars, ms) in [
        (JValue::Null, 42.0, 7.0),
        (with("timings", JValue::Num(1.0)), 42.0, 7.0),
        (
            with("timings", wtf16::parse(r#"{"reasonerMs":"x"}"#).unwrap()),
            42.0,
            7.0,
        ),
        (with("packet", bad_packet), 42.0, 7.0),
        (trace(), -1.0, 7.0),
        (trace(), 1.5, 7.0),
        (trace(), 42.0, f64::NAN),
    ] {
        assert!(
            !fx::reasoner_trace(dir.path(), dir.path(), &t, chars, ms),
            "{}",
            js(&t)
        );
    }
    assert!(!dir.path().join(fx::TRACE_FILE).exists());
}

#[test]
fn the_trace_file_rotates_and_a_line_past_the_cap_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let entry = wtf16::parse(&format!(
        r#"{{"kind":"search","tool":"synthetic_web_search","packet":{},"answerChars":42,"timings":{{"reasonerMs":5,"answerMs":9}},"resultText":"RAW"}}"#,
        js(&packet())
    ))
    .unwrap();
    for _ in 0..12 {
        assert!(fx::append_trace_with(dir.path(), &entry, 0.0, 2000, 2).unwrap());
    }
    let mut files: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    assert_eq!(
        files,
        vec![
            fx::TRACE_FILE.to_string(),
            format!("{}.1", fx::TRACE_FILE),
            format!("{}.2", fx::TRACE_FILE)
        ]
    );
    for f in &files {
        let text = std::fs::read_to_string(dir.path().join(f)).unwrap();
        assert!(text.len() <= 2000);
        assert!(!text.contains("RAW"));
    }
    let huge = wtf16::parse(&format!(
        r#"{{"packet":{{"goal":"{}"}}}}"#,
        "x".repeat(5000)
    ))
    .unwrap();
    assert!(!fx::append_trace_with(dir.path(), &huge, 0.0, 2000, 2).unwrap());
}

#[test]
fn the_gate_log_takes_only_cores_three_events_into_the_decision_log() {
    let dir = tempfile::tempdir().unwrap();
    for e in ["gate.retry", "gate.miss", "prefetch.failed"] {
        assert!(fx::gate_record(dir.path(), e, "drive_read_file"));
    }
    let long = "t".repeat(201);
    for (e, t) in [
        ("decision", "x"),
        ("gate.miss", ""),
        ("gate.miss", long.as_str()),
    ] {
        assert!(!fx::gate_record(dir.path(), e, t));
    }
    let text = std::fs::read_to_string(dir.path().join(fx::DECISION_FILE)).unwrap();
    let lines: Vec<JValue> = text.lines().map(|l| wtf16::parse(l).unwrap()).collect();
    assert_eq!(lines.len(), 3);
    for (l, e) in lines
        .iter()
        .zip(["gate.retry", "gate.miss", "prefetch.failed"])
    {
        let JValue::Obj(items) = l else { panic!() };
        let keys: Vec<&str> = items.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            ["at", "kind", "event", "tool"],
            "decision-log.cjs: {{at, kind, ...entry}}"
        );
        assert_eq!(l.get("kind").as_str(), Some("tool-gate"));
        assert_eq!(l.get("event").as_str(), Some(e));
    }
}

#[test]
fn the_decision_log_rotates_once_at_its_cap() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(fx::DECISION_FILE);
    std::fs::write(&file, vec![b'x'; fx::DECISION_MAX_BYTES - 10]).unwrap();
    fx::decision_log(
        dir.path(),
        "chat-reasoner",
        &wtf16::parse(r#"{"event":"reasoner.fallback","reason":"budget","tool":"qa_read","ms":3}"#)
            .unwrap(),
    );
    assert_eq!(
        std::fs::metadata(dir.path().join(format!("{}.1", fx::DECISION_FILE)))
            .unwrap()
            .len() as usize,
        fx::DECISION_MAX_BYTES - 10
    );
    let line = std::fs::read_to_string(&file).unwrap();
    assert!(
        line.starts_with(r#"{"at":""#)
            && line.contains(r#""kind":"chat-reasoner","event":"reasoner.fallback""#)
    );
    assert_eq!(
        fx::decision_line(0.0, "k", &JValue::Null),
        "{\"at\":\"1970-01-01T00:00:00.000Z\",\"kind\":\"k\"}\n"
    );
}

#[cfg(unix)]
#[test]
fn a_planted_symlink_is_never_read_or_written_through() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    // The preference file a link to an opted-in file elsewhere: not opted in.
    std::fs::write(
        outside.path().join("prefs.json"),
        r#"{"keepReasoningTraces":true}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("prefs.json"),
        dir.path().join("chat-framing.json"),
    )
    .unwrap();
    assert!(!fx::keeps_traces(dir.path()));
    assert!(!fx::reasoner_trace(
        dir.path(),
        dir.path(),
        &trace(),
        42.0,
        7.0
    ));
    // The trace file a link out of the workspace: the append is refused, the target untouched.
    let dir2 = tempfile::tempdir().unwrap();
    opt_in(dir2.path(), true);
    let target = outside.path().join("victim.txt");
    std::fs::write(&target, "QA original").unwrap();
    std::os::unix::fs::symlink(&target, dir2.path().join(fx::TRACE_FILE)).unwrap();
    assert!(!fx::reasoner_trace(
        dir2.path(),
        dir2.path(),
        &trace(),
        42.0,
        7.0
    ));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "QA original");
    // The same for the decision log.
    std::os::unix::fs::symlink(&target, dir2.path().join(fx::DECISION_FILE)).unwrap();
    assert!(fx::gate_record(dir2.path(), "gate.miss", "qa_read"));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "QA original");
}

#[test]
fn an_oversized_preference_file_reads_as_not_opted_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut big = String::from(r#"{"keepReasoningTraces":true,"pad":""#);
    big.push_str(&"x".repeat(fx::PREFERENCES_MAX_BYTES as usize));
    big.push_str("\"}");
    std::fs::write(dir.path().join("chat-framing.json"), big).unwrap();
    assert!(!fx::keeps_traces(dir.path()));
}

#[test]
fn side_writes_are_bounded() {
    let slots: Vec<_> = std::iter::from_fn(fx::SideWrite::take)
        .take(fx::SIDE_WRITES_MAX + 3)
        .collect();
    assert_eq!(slots.len(), fx::SIDE_WRITES_MAX);
    assert!(fx::SideWrite::take().is_none());
    drop(slots);
    assert!(fx::SideWrite::take().is_some());
}

#[test]
fn input_checks_are_public_and_strict() {
    assert!(fx::condense_input_ok("search", "qa_read", ""));
    assert!(!fx::condense_input_ok(
        "search",
        "qa_read",
        &"m".repeat(401)
    ));
    assert!(fx::gate_input_ok("gate.miss", "qa_read"));
    assert!(!fx::gate_input_ok("gate.other", "qa_read"));
}

#[cfg(unix)]
#[test]
fn a_link_between_the_data_dir_and_the_workspace_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    opt_in(outside.path(), true);
    std::fs::create_dir(root.path().join("users")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("users").join("qa")).unwrap();
    let dir = root.path().join("users").join("qa");
    assert!(!fx::under_root(root.path(), &dir));
    assert!(!fx::reasoner_trace(root.path(), &dir, &trace(), 42.0, 7.0));
    assert!(!outside.path().join(fx::TRACE_FILE).exists());
    let real = root.path().join("users").join("qb");
    std::fs::create_dir(&real).unwrap();
    assert!(fx::under_root(root.path(), &real));
    assert!(!fx::under_root(root.path(), outside.path()));
}

#[cfg(unix)]
#[test]
fn a_planted_fifo_never_blocks_a_read_or_a_write() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["chat-framing.json", fx::TRACE_FILE] {
        let st = std::process::Command::new("mkfifo")
            .arg(dir.path().join(name))
            .status()
            .unwrap();
        assert!(st.success());
    }
    let d = dir.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let kept = fx::keeps_traces(&d);
        let wrote = fx::append_trace(&d, &trace(), 0.0).unwrap_or(false);
        let _ = tx.send((kept, wrote));
    });
    let (kept, wrote) = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("no open blocked");
    assert!(!kept && !wrote);
}

/// The lockfile core's decision-log.cjs takes too (#3102): held by a live writer, the line is still
/// appended but nothing rotates; left behind by a dead one (stale), it is broken and the rotation runs.
#[test]
fn the_decision_log_rotates_only_under_the_shared_lock() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(fx::DECISION_FILE);
    let backup = dir.path().join(format!("{}.1", fx::DECISION_FILE));
    let lock = dir
        .path()
        .join(format!("{}{}", fx::DECISION_FILE, fx::DECISION_LOCK_SUFFIX));
    std::fs::write(&file, vec![b'x'; fx::DECISION_MAX_BYTES - 10]).unwrap();
    std::fs::write(&lock, "1").unwrap();
    let entry = wtf16::parse(r#"{"selected":"fast"}"#).unwrap();
    fx::decision_log(dir.path(), "route", &entry);
    assert!(!backup.exists(), "no rotation without the lock");
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .ends_with("\"kind\":\"route\",\"selected\":\"fast\"}\n"));
    assert!(lock.exists(), "another writer's lock is left alone");
    let old = std::time::SystemTime::now() - fx::DECISION_LOCK_STALE - Duration::from_secs(1);
    std::fs::File::options()
        .write(true)
        .open(&lock)
        .unwrap()
        .set_modified(old)
        .unwrap();
    fx::decision_log(dir.path(), "route", &entry);
    assert!(backup.exists(), "rotated once the stale lock was broken");
    assert!(!lock.exists(), "released");
}

/// #3102 boundary: core (node processes running core/server/decision-log.cjs) and this process (threads)
/// write at once right at the cap. Exactly one rotation; the backup keeps every line it had; every record
/// is kept once, as a whole line; no lock is left behind.
#[test]
fn core_and_the_front_rotating_at_once_keep_every_record() {
    race_at_the_cap(false);
}

/// #3102 B1: the same, every writer (core's and this process's) racing to reclaim a stale lock left by a
/// writer that died: reclaiming is serialised under `.reap`, so still exactly one rotation.
#[test]
fn core_and_the_front_reclaiming_a_stale_lock_keep_every_record() {
    race_at_the_cap(true);
}

fn stale_lock(path: &std::path::Path) {
    std::fs::write(path, "a writer that died").unwrap();
    let old = std::time::SystemTime::now() - fx::DECISION_LOCK_STALE - Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(old)
        .unwrap();
}

fn race_at_the_cap(stale: bool) {
    const WORKER: &str = r"
const { createDecisionLog } = require(process.argv[1]);
const [dir, id, n, startAt] = process.argv.slice(2);
const log = createDecisionLog({ dir, echo: null, lockWaitMs: 5000 });
while (Date.now() < Number(startAt)) { /* start together */ }
for (let i = 0; i < Number(n); i++) log('route', { w: 'node' + id, i: String(i) });
";
    let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../core/server/decision-log.cjs");
    assert!(
        core.exists(),
        "core's decision-log.cjs at {}",
        core.display()
    );
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipped: no node on PATH to run core's writer");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(fx::DECISION_FILE);
    let fill = "{\"kind\":\"fill\"}\n";
    let fills = (fx::DECISION_MAX_BYTES - 200) / fill.len();
    std::fs::write(&file, fill.repeat(fills)).unwrap();
    let lock = dir
        .path()
        .join(format!("{}{}", fx::DECISION_FILE, fx::DECISION_LOCK_SUFFIX));
    if stale {
        stale_lock(&lock);
    }
    let (procs, threads, each) = (4, 4, 150);
    let now_ms = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    };
    let start_at = now_ms() + 1500;
    let children: Vec<_> = (0..procs)
        .map(|id| {
            std::process::Command::new("node")
                .arg("-e")
                .arg(WORKER)
                .arg(&core)
                .arg(dir.path())
                .arg(id.to_string())
                .arg(each.to_string())
                .arg(start_at.to_string())
                .spawn()
                .unwrap()
        })
        .collect();
    std::thread::scope(|s| {
        for t in 0..threads {
            let dir = dir.path();
            s.spawn(move || {
                while now_ms() < start_at {
                    std::thread::sleep(Duration::from_millis(1));
                }
                for i in 0..each {
                    let entry = wtf16::parse(&format!(r#"{{"w":"rs{t}","i":"{i}"}}"#)).unwrap();
                    fx::decision_log(dir, "route", &entry);
                }
            });
        }
    });
    for mut c in children {
        assert!(c.wait().unwrap().success(), "core's writer exited cleanly");
    }
    let backup =
        std::fs::read_to_string(dir.path().join(format!("{}.1", fx::DECISION_FILE))).unwrap();
    let current = std::fs::read_to_string(&file).unwrap();
    assert!(backup.len() <= fx::DECISION_MAX_BYTES && current.len() <= fx::DECISION_MAX_BYTES);
    let mut seen = std::collections::HashMap::<String, usize>::new();
    let mut kept_fills = 0;
    for raw in backup.lines().chain(current.lines()) {
        let line = wtf16::parse(raw).unwrap_or_else(|_| panic!("a whole line: {raw:?}"));
        if line.get("kind").as_str() == Some("fill") {
            kept_fills += 1;
            continue;
        }
        let key = format!(
            "{}:{}",
            line.get("w").as_str().unwrap(),
            line.get("i").as_str().unwrap()
        );
        *seen.entry(key).or_default() += 1;
    }
    assert_eq!(kept_fills, fills, "the rotated file was never replaced");
    for w in (0..procs)
        .map(|id| format!("node{id}"))
        .chain((0..threads).map(|t| format!("rs{t}")))
    {
        for i in 0..each {
            assert_eq!(
                seen.get(&format!("{w}:{i}")),
                Some(&1),
                "record {w}:{i} kept once"
            );
        }
    }
    assert_eq!(seen.len(), (procs + threads) * each);
    let mut reap = lock.clone().into_os_string();
    reap.push(fx::DECISION_REAP_SUFFIX);
    assert!(!lock.exists() && !std::path::Path::new(&reap).exists());
}

/// #3102 B1: a holder stalled past the stale age, whose lock was reclaimed, never removes its successor's
/// lock when it finally gives its own back; the successor's lock still excludes others.
#[test]
fn a_stalled_holder_never_removes_its_successors_lock() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("qa.lock");
    let first = fx::take_decision_lock(&lock, fx::DECISION_LOCK_WAIT).unwrap();
    let old = std::time::SystemTime::now() - fx::DECISION_LOCK_STALE - Duration::from_secs(1);
    std::fs::File::options()
        .write(true)
        .open(&lock)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let second = fx::take_decision_lock(&lock, fx::DECISION_LOCK_WAIT).expect("reclaimed");
    assert_ne!(first.token(), second.token());
    assert!(!first.still_held() && second.still_held());
    drop(first);
    assert_eq!(std::fs::read_to_string(&lock).unwrap(), second.token());
    assert!(fx::take_decision_lock(&lock, Duration::from_millis(20)).is_none());
    drop(second);
    assert!(!lock.exists() && !dir.path().join("qa.lock.reap").exists());
}
