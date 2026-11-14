//! core's own chat-skill-routing.cjs `select` answers, recorded by `tests/record_skill_select.cjs`
//! into `tests/fixtures/node-skill-select.v1.json`, replayed through
//! [`tool_router::ChatSkillRouter`] with the same scripted embedder: per step the answer is
//! compared as `JSON.stringify` text (loaded skills by `file`) and every embed call by its texts and
//! kind. Until the fixture is recorded (on the build host or in CI) the test reports that it
//! compared nothing; with `TOOL_ROUTER_ORACLE_REQUIRED=1` a missing fixture fails.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use js_json::JValue;
use std::future::Future;
use std::sync::Mutex;
use tool_router::{ChatSkillRouter, EmbedKind, SkillOptions, SkillPorts, SkillRow};

const AXES: [&str; 5] = ["file", "calendar", "wiki", "notes", "mail"];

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
    enabled: bool,
    identity: String,
    calls: Vec<(Vec<String>, EmbedKind)>,
}

struct Replay {
    faults: Vec<Fault>,
    count: Mutex<usize>,
    step: Mutex<Step>,
}

impl SkillPorts for Replay {
    fn enabled(&self) -> bool {
        self.step.lock().unwrap().enabled
    }

    fn embed_identity(&self) -> String {
        self.step.lock().unwrap().identity.clone()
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
                "emptyReply" if kind == EmbedKind::Query => Ok(vec![]),
                "emptyVector" => Ok(texts.iter().map(|_| vec![]).collect()),
                _ => Ok(texts.iter().map(|t| vec_of(t)).collect()),
            }
        }
    }
}

fn num(v: &JValue) -> Option<f64> {
    match v {
        JValue::Num(n) => Some(*n),
        JValue::Str(s) if s == "Infinity" => Some(f64::INFINITY),
        JValue::Str(s) if s == "NaN" => Some(f64::NAN),
        JValue::Undefined => None,
        other => panic!("an option: {other:?}"),
    }
}

fn arr(v: &JValue) -> &[JValue] {
    match v {
        JValue::Arr(items) => items,
        _ => panic!("an array: {v:?}"),
    }
}

fn strings(v: &JValue) -> Vec<String> {
    arr(v)
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn replays_core_skill_select_answers() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/node-skill-select.v1.json"
    );
    let Ok(text) = std::fs::read_to_string(path) else {
        assert!(
            std::env::var("TOOL_ROUTER_ORACLE_REQUIRED").as_deref() != Ok("1"),
            "TOOL_ROUTER_ORACLE_REQUIRED=1 but {path} is missing: record it with tests/record_skill_select.cjs"
        );
        eprintln!("COUNTS skill select oracle: fixture not recorded, 0 compared");
        return;
    };
    let fixture = js_json::parse(&text).unwrap();
    let scenarios = arr(fixture.get("scenarios"));
    assert!(scenarios.len() >= 200, "{} scenarios", scenarios.len());
    let (mut steps_seen, mut calls_seen, mut matched_seen) = (0usize, 0usize, 0usize);
    for scenario in scenarios {
        let name = scenario.get("name").as_str().unwrap();
        let o = scenario.get("options");
        let d = SkillOptions::default();
        let options = SkillOptions {
            threshold: num(o.get("threshold")).unwrap_or(d.threshold),
            margin: num(o.get("margin")).unwrap_or(d.margin),
            cache_max: num(o.get("cacheMax")).unwrap_or(d.cache_max),
            timeout_ms: d.timeout_ms,
        };
        let faults = arr(scenario.get("faults"))
            .iter()
            .map(|f| Fault {
                call: f.get("call").as_num().unwrap() as usize,
                kind: f.get("kind").as_str().unwrap().to_owned(),
                message: f.get("message").as_str().unwrap_or("").to_owned(),
            })
            .collect();
        let router = ChatSkillRouter::new(
            Replay {
                faults,
                count: Mutex::new(0),
                step: Mutex::new(Step::default()),
            },
            options,
        );
        for (i, s) in arr(scenario.get("steps")).iter().enumerate() {
            *router.ports().step.lock().unwrap() = Step {
                enabled: s.get("enabled").as_bool().unwrap(),
                identity: s.get("identity").as_str().unwrap().to_owned(),
                calls: vec![],
            };
            let skills: Vec<SkillRow> = arr(s.get("skills"))
                .iter()
                .map(|v| SkillRow::from_json(v).unwrap())
                .collect();
            let pick = router
                .select(&skills, s.get("message").as_str().unwrap())
                .await;
            let got = js_json::stringify(
                &pick.to_json(|row| row.file.as_deref().map_or(JValue::Null, JValue::from)),
            )
            .unwrap();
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
            matched_seen += usize::from(pick.reason == "matched");
        }
    }
    eprintln!(
        "COUNTS skill select oracle: {} scenarios, {steps_seen} steps, {calls_seen} embed calls, {matched_seen} matched",
        scenarios.len()
    );
    assert!(matched_seen > 0 && matched_seen < steps_seen);
}
