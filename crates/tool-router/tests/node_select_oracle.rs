//! core's own chat-tool-routing.cjs `select` answers, recorded by `tests/record_select.cjs` into
//! `tests/fixtures/node-select.v1.json`, replayed through [`tool_router::ChatToolRouter`] with the
//! same scripted embedder: per step the answer is compared as `JSON.stringify` text and every
//! embed call by its texts and kind (so the cache hits and misses match too). Until the fixture is
//! recorded (on the build host or in CI) the test reports that it compared nothing; with
//! `TOOL_ROUTER_ORACLE_REQUIRED=1` a missing fixture fails.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use js_json::JValue;
use std::future::Future;
use std::sync::Mutex;
use tool_router::{BoxRow, ChatToolRouter, EmbedKind, Options, Ports};

const AXES: [&str; 5] = ["file", "calendar", "wiki", "notes", "mail"];

/// The recorder's `vec`: keyword counts on the ASCII-lowercased text, then 0.01.
fn vec_of(text: &str) -> Vec<f64> {
    let t = text.to_ascii_lowercase();
    AXES.iter()
        .map(|k| t.matches(k).count() as f64)
        .chain([0.01])
        .collect()
}

struct Fault {
    call: usize,
    kind: String,
    message: String,
}

#[derive(Default)]
struct Step {
    boxes: Vec<BoxRow>,
    enabled: bool,
    model: String,
    calls: Vec<(Vec<String>, EmbedKind)>,
}

struct Replay {
    faults: Vec<Fault>,
    count: Mutex<usize>,
    step: Mutex<Step>,
}

impl Ports for Replay {
    fn enabled(&self) -> bool {
        self.step.lock().unwrap().enabled
    }

    fn boxes(&self) -> Vec<BoxRow> {
        self.step.lock().unwrap().boxes.clone()
    }

    fn embed_model(&self) -> String {
        self.step.lock().unwrap().model.clone()
    }

    fn embed(
        &self,
        texts: Vec<String>,
        kind: EmbedKind,
    ) -> impl Future<Output = Result<Vec<Vec<f64>>, String>> + Send {
        let call = {
            let mut n = self.count.lock().unwrap();
            *n += 1;
            *n
        };
        self.step.lock().unwrap().calls.push((texts.clone(), kind));
        let (fault, message) = self
            .faults
            .iter()
            .find(|f| f.call == call)
            .map(|f| (f.kind.clone(), f.message.clone()))
            .unwrap_or_default();
        async move {
            match fault.as_str() {
                "throw" => Err(message),
                "hang" => std::future::pending().await,
                "emptyReply" if kind == EmbedKind::Query => Ok(vec![]),
                "emptyVector" => Ok(texts.iter().map(|_| vec![]).collect()),
                _ => Ok(texts.iter().map(|t| vec_of(t)).collect()),
            }
        }
    }
}

/// A JS number option, `"NaN"`/`"Infinity"` as the recorder writes them.
fn num(v: &JValue) -> Option<f64> {
    match v {
        JValue::Num(n) => Some(*n),
        JValue::Str(s) => Some(match s.as_str() {
            "NaN" => f64::NAN,
            "Infinity" => f64::INFINITY,
            "-Infinity" => f64::NEG_INFINITY,
            other => panic!("an option: {other}"),
        }),
        _ => None,
    }
}

fn strings(v: &JValue) -> Vec<String> {
    match v {
        JValue::Arr(items) => items
            .iter()
            .map(|s| s.as_str().unwrap().to_owned())
            .collect(),
        _ => panic!("a string array: {v:?}"),
    }
}

fn arr(v: &JValue) -> &[JValue] {
    match v {
        JValue::Arr(items) => items,
        _ => panic!("an array: {v:?}"),
    }
}

#[tokio::test]
async fn replays_core_select_answers() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/node-select.v1.json"
    );
    let Ok(text) = std::fs::read_to_string(path) else {
        assert!(
            std::env::var("TOOL_ROUTER_ORACLE_REQUIRED").as_deref() != Ok("1"),
            "TOOL_ROUTER_ORACLE_REQUIRED=1 but {path} is missing: record it with tests/record_select.cjs"
        );
        eprintln!("COUNTS select oracle: fixture not recorded, 0 compared");
        return;
    };
    let fixture = js_json::parse(&text).unwrap();
    let scenarios = arr(fixture.get("scenarios"));
    assert!(scenarios.len() >= 200, "{} scenarios", scenarios.len());
    let (mut steps_seen, mut calls_seen, mut routed_seen) = (0usize, 0usize, 0usize);
    for scenario in scenarios {
        let name = scenario.get("name").as_str().unwrap();
        let o = scenario.get("options");
        let defaults = Options::default();
        let options = Options {
            top_k: num(o.get("topK")).unwrap_or(defaults.top_k),
            threshold: num(o.get("threshold")).unwrap_or(defaults.threshold),
            cache_max: num(o.get("cacheMax")).unwrap_or(defaults.cache_max),
            timeout_ms: num(o.get("timeoutMs")).unwrap_or(defaults.timeout_ms),
        };
        let faults = arr(scenario.get("faults"))
            .iter()
            .map(|f| Fault {
                call: f.get("call").as_num().unwrap() as usize,
                kind: f.get("kind").as_str().unwrap().to_owned(),
                message: f.get("message").as_str().unwrap_or("").to_owned(),
            })
            .collect();
        let router = ChatToolRouter::new(
            Replay {
                faults,
                count: Mutex::new(0),
                step: Mutex::new(Step::default()),
            },
            options,
        );
        for (i, s) in arr(scenario.get("steps")).iter().enumerate() {
            *router.ports().step.lock().unwrap() = Step {
                boxes: arr(s.get("boxes"))
                    .iter()
                    .map(|b| BoxRow::from_json(b).unwrap())
                    .collect(),
                enabled: s.get("enabled").as_bool().unwrap(),
                model: s.get("model").as_str().unwrap().to_owned(),
                calls: vec![],
            };
            let out = router
                .select(
                    &strings(s.get("selected")),
                    s.get("message").as_str().unwrap(),
                )
                .await;
            let got = js_json::stringify(&out.to_json()).unwrap();
            assert_eq!(
                got,
                s.get("output").as_str().unwrap(),
                "{name} step {i}: answer"
            );
            let calls = std::mem::take(&mut router.ports().step.lock().unwrap().calls);
            let want: Vec<(Vec<String>, String)> = arr(s.get("calls"))
                .iter()
                .map(|c| {
                    (
                        strings(c.get("texts")),
                        c.get("kind").as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            let got_calls: Vec<(Vec<String>, String)> = calls
                .into_iter()
                .map(|(t, k)| (t, k.as_str().to_owned()))
                .collect();
            assert_eq!(got_calls, want, "{name} step {i}: embed calls");
            steps_seen += 1;
            calls_seen += want.len();
            routed_seen += usize::from(out.routed());
        }
    }
    eprintln!(
        "COUNTS select oracle: {} scenarios, {steps_seen} steps, {calls_seen} embed calls, {routed_seen} routed",
        scenarios.len()
    );
    assert!(routed_seen > 0 && routed_seen < steps_seen);
}
