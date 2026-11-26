//! sbstndalton/noevia#3247 slice F: the maintenance latch in this process (model_maint/native_latch.rs) against
//! Node's own (core model-maintenance-lease.cjs createLeaseRoutes).
//!
//! - The oracle: `fixtures/maintenance-latch-node.v1.json`, recorded from Node's route over loopback by
//!   `tools/gen-maintenance-latch-oracle.cjs`, replayed step by step: the status, the body, and the holds and
//!   barriers taken and given back, in order. Latch ids are random on both sides and compared by position.
//! - The contract the front reads from a grant, a renewal and a release.
//! - Properties over random schedules: the fences that must hold whatever the order of calls.
//!
//! Synthetic schedules only: no engine, no model, no account data.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use engine_admission::latch::Leave;
use noevia_server::model_maint::lease::{Authority, Inference};
use noevia_server::model_maint::native_latch::{
    over_authority, Answer, HoldFault, Latch, Limits, PREFIX,
};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const FIXTURE: &str = include_str!("fixtures/maintenance-latch-node.v1.json");

fn limits_of(v: &Value) -> Limits {
    let ms = |k: &str| Duration::from_millis(v[k].as_u64().unwrap());
    Limits {
        ttl: ms("ttlMs"),
        hard: ms("hardMs"),
        max: ms("maxMs"),
        tombstones: usize::try_from(v["tombstones"].as_u64().unwrap()).unwrap(),
    }
}

/// The generator's scripted hold: `ok | busy | chat | fail` per ask, the effects logged in its words.
fn scripted(script: &[Value], effects: &Arc<Mutex<Vec<String>>>) -> Latch {
    let script: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(
        script
            .iter()
            .map(|s| s.as_str().unwrap().to_owned())
            .collect(),
    ));
    let held = Arc::new(Mutex::new(0usize));
    let (log, bars) = (Arc::clone(effects), Arc::clone(effects));
    let hold = move |recovery: bool| {
        let outcome = script
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| "ok".to_owned());
        let refuse = |why: &str, fault: HoldFault| {
            log.lock()
                .unwrap()
                .push(format!("refused:{why}:recovery={recovery}"));
            Err(fault)
        };
        match outcome.as_str() {
            "busy" => refuse("busy", HoldFault::Busy { chat_active: false }),
            "chat" => refuse("chat", HoldFault::Busy { chat_active: true }),
            "fail" => refuse("fail", HoldFault::Failed),
            _ => {
                let k = {
                    let mut n = held.lock().unwrap();
                    *n += 1;
                    *n - 1
                };
                log.lock()
                    .unwrap()
                    .push(format!("held#{k}:recovery={recovery}"));
                let log = Arc::clone(&log);
                Ok(Leave::new(move || {
                    log.lock().unwrap().push(format!("released#{k}"));
                }))
            }
        }
    };
    let barrier = move || {
        bars.lock().unwrap().push("barrier".to_owned());
        let bars = Arc::clone(&bars);
        Leave::new(move || bars.lock().unwrap().push("unbarred".to_owned()))
    };
    Latch::with(Arc::new(hold), Some(Arc::new(barrier)), Limits::default())
}

struct Run {
    latch: Latch,
    ids: Vec<String>,
    effects: Arc<Mutex<Vec<String>>>,
    authority: Authority,
    running: Vec<Inference>,
}

impl Run {
    fn new(scenario: &Value) -> Run {
        let effects = Arc::new(Mutex::new(Vec::new()));
        let authority = Authority::new();
        let limits = limits_of(&scenario["limits"]);
        let latch = if scenario["gate"] == "real" {
            // The production wiring's hold and barrier, with the recorded schedule's short limits.
            let native = over_authority(&authority, || true);
            native.latch.with_limits(limits)
        } else {
            scripted(scenario["holds"].as_array().unwrap(), &effects).with_limits(limits)
        };
        Run {
            latch,
            ids: Vec::new(),
            effects,
            authority,
            running: Vec::new(),
        }
    }

    fn named(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for n in 0..16 {
            let id = self.ids.get(n).cloned().unwrap_or_else(|| "f".repeat(32));
            out = out.replace(&format!("<lease:{n}>"), &id);
        }
        out
    }

    fn id(&self, n: &Value) -> String {
        self.ids[usize::try_from(n.as_u64().unwrap()).unwrap()].clone()
    }

    fn call(&mut self, method: &str, suffix: &str, body: Option<&str>) -> (u16, Value) {
        match self
            .latch
            .handle(method, &format!("{PREFIX}{suffix}"), body)
        {
            // Not the route's path: the generator's server answers 418 for those.
            None => (418, Value::Null),
            Some(Answer { status, body }) => {
                let mut body = body.unwrap_or(Value::Null);
                if let Some(lease) = body.get("lease").and_then(Value::as_str) {
                    let lease = lease.to_owned();
                    let n = self
                        .ids
                        .iter()
                        .position(|i| *i == lease)
                        .unwrap_or_else(|| {
                            self.ids.push(lease);
                            self.ids.len() - 1
                        });
                    body["lease"] = json!(format!("<lease:{n}>"));
                }
                (status, body)
            }
        }
    }

    async fn step(&mut self, step: &Value) -> (u16, Value) {
        let (a, b, c) = (&step[1], &step[2], &step[3]);
        match step[0].as_str().unwrap() {
            "acquire" => {
                let body = (!a.is_null()).then(|| a.to_string());
                self.call("POST", "", body.as_deref())
            }
            "acquire-raw" => self.call("POST", "", a.as_str()),
            "renew" => self.call("POST", &format!("/{}/renew", self.id(a)), None),
            "release" => self.call("DELETE", &format!("/{}", self.id(a)), None),
            "release-ticket" => {
                self.call("DELETE", &format!("/ticket/{}", a.as_str().unwrap()), None)
            }
            "require" => self.call("POST", &format!("/recovery/{}", a.as_str().unwrap()), None),
            "complete" => {
                let proof = json!({"lease": self.id(b), "generation": c}).to_string();
                self.call(
                    "DELETE",
                    &format!("/recovery/{}", a.as_str().unwrap()),
                    Some(&proof),
                )
            }
            "complete-raw" => {
                let (ticket, text) = (
                    self.named(a.as_str().unwrap()),
                    self.named(b.as_str().unwrap()),
                );
                self.call("DELETE", &format!("/recovery/{ticket}"), Some(&text))
            }
            "raw" => self.call(a.as_str().unwrap(), b.as_str().unwrap(), None),
            "wait" => {
                tokio::time::advance(Duration::from_millis(a.as_u64().unwrap())).await;
                // Node's timers have fired by now: let the table see the time.
                self.latch.size();
                (0, Value::Null)
            }
            "enter" => {
                self.running.push(self.authority.enter_inference().unwrap());
                (0, Value::Null)
            }
            "leave" => {
                self.running.pop();
                (0, Value::Null)
            }
            other => panic!("unknown step {other}"),
        }
    }
}

/// Replays `fixture`; every difference from Node, named by schedule and step.
async fn differences(fixture: &Value) -> (Vec<String>, usize) {
    let mut out = Vec::new();
    let mut steps = 0;
    for scenario in fixture["scenarios"].as_array().unwrap() {
        let name = scenario["name"].as_str().unwrap();
        let mut run = Run::new(scenario);
        for (i, expected) in scenario["steps"].as_array().unwrap().iter().enumerate() {
            steps += 1;
            let (status, body) = run.step(&expected["step"]).await;
            let at = format!("{name} step {i} {}", expected["step"]);
            if json!(status) != expected["status"] {
                out.push(format!(
                    "{at}: status {status}, Node {}",
                    expected["status"]
                ));
            }
            if body != expected["body"] {
                out.push(format!("{at}: body {body}, Node {}", expected["body"]));
            }
            if let Some(effects) = expected.get("effects") {
                let ours: Vec<String> = std::mem::take(&mut *run.effects.lock().unwrap());
                if json!(ours) != *effects {
                    out.push(format!("{at}: effects {ours:?}, Node {effects}"));
                }
            }
        }
    }
    (out, steps)
}

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
}

#[tokio::test(start_paused = true)]
async fn the_latch_answers_every_recorded_schedule_as_nodes_route_does() {
    let fixture = fixture();
    assert_eq!(fixture["prefix"], PREFIX);
    assert!(fixture["coreCommit"].as_str().unwrap().len() == 40);
    let (diff, steps) = differences(&fixture).await;
    assert!(
        diff.is_empty(),
        "{} differences:\n{}",
        diff.len(),
        diff.join("\n")
    );
    assert!(
        fixture["scenarios"].as_array().unwrap().len() >= 23 && steps >= 200,
        "{steps}"
    );
}

/// The comparison is not vacuous: one changed expectation of each kind is reported, naming its step.
#[tokio::test(start_paused = true)]
async fn a_changed_expectation_is_reported_by_schedule_and_step() {
    for (pointer, value, word) in [
        ("/scenarios/0/steps/0/status", json!(200), "status"),
        ("/scenarios/0/steps/0/body/ttlMs", json!(301), "body"),
        ("/scenarios/0/steps/0/body/generation", json!(2), "body"),
        ("/scenarios/0/steps/2/effects", json!([]), "effects"),
        ("/scenarios/4/steps/4/status", json!(201), "status"),
    ] {
        let mut changed = fixture();
        *changed.pointer_mut(pointer).unwrap() = value;
        let (diff, _) = differences(&changed).await;
        assert!(
            diff.len() == 1 && diff[0].contains(word) && diff[0].contains(" step "),
            "{pointer}: {diff:?}"
        );
    }
}

/// Node's route is the same 404 as an unknown path for anyone but the front (no secret, a wrong one, a proxied
/// request). The latch in this process has no route at all: it is recorded here so the boundary stays written down.
#[test]
fn nodes_route_trusts_only_the_front_and_this_latch_has_no_route() {
    let fixture = fixture();
    let untrusted = fixture["untrusted"].as_array().unwrap();
    assert_eq!(untrusted.len(), 4);
    for u in untrusted {
        assert_eq!(u["status"], 404, "{u}");
        assert_eq!(u["body"], json!({"error": "Not found"}), "{u}");
    }
    let routes = include_str!("../../../contracts/http/routes.toml");
    assert!(!routes.contains("/internal/model-maintenance"));
}

// ---- The contract the front reads (node_lease.rs). ----

fn open() -> (Latch, Arc<Mutex<Vec<String>>>) {
    let effects = Arc::new(Mutex::new(Vec::new()));
    (scripted(&[], &effects), effects)
}

fn post(latch: &Latch, suffix: &str, body: Option<&str>) -> Answer {
    latch
        .handle("POST", &format!("{PREFIX}{suffix}"), body)
        .unwrap()
}

fn delete(latch: &Latch, suffix: &str, body: Option<&str>) -> Answer {
    latch
        .handle("DELETE", &format!("{PREFIX}{suffix}"), body)
        .unwrap()
}

fn lease_of(a: &Answer) -> String {
    a.body.as_ref().unwrap()["lease"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test(start_paused = true)]
async fn a_grant_carries_what_the_front_reads_with_cores_limits() {
    let (latch, _) = open();
    let a = post(&latch, "", None);
    assert_eq!(a.status, 201);
    let body = a.body.clone().unwrap();
    let id = lease_of(&a);
    assert!(
        id.len() == 32
            && id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_eq!(
        (
            &body["ttlMs"],
            &body["renewMs"],
            &body["hardMs"],
            &body["generation"]
        ),
        (
            &json!(180_000),
            &json!(10_000),
            &json!(3_600_000),
            &json!(1)
        )
    );
    assert_eq!(body.as_object().unwrap().len(), 5);
    // A calibration's cap: what it asks, never under 60 min nor over 24 h, whatever is asked.
    for (ask, hard) in [
        (7_200_000_i64, 7_200_000_u64),
        (1, 3_600_000),
        (-1, 3_600_000),
        (86_400_000, 86_400_000),
        (86_400_001, 86_400_000),
        (9_007_199_254_740_991, 86_400_000),
    ] {
        let a = post(&latch, "", Some(&json!({"maxMs": ask}).to_string()));
        assert_eq!(a.body.unwrap()["hardMs"], json!(hard), "{ask}");
    }
    assert_eq!(
        post(&latch, &format!("/{id}/renew"), None),
        Answer {
            status: 200,
            body: Some(json!({}))
        }
    );
    assert_eq!(
        delete(&latch, &format!("/{id}"), None),
        Answer {
            status: 204,
            body: None
        }
    );
    assert_eq!(post(&latch, &format!("/{id}/renew"), None).status, 404);
    assert_eq!(delete(&latch, &format!("/{id}"), None).status, 204);
}

#[tokio::test(start_paused = true)]
async fn an_unrenewed_latch_ends_at_cores_ttl_and_a_renewed_one_at_its_cap() {
    let (latch, effects) = open();
    let a = lease_of(&post(&latch, "", None));
    tokio::time::advance(Duration::from_millis(179_999)).await;
    assert_eq!(post(&latch, &format!("/{a}/renew"), None).status, 200);
    tokio::time::advance(Duration::from_millis(180_000)).await;
    assert_eq!(post(&latch, &format!("/{a}/renew"), None).status, 404);
    assert!(latch.recovery_owed());
    // Renewed every minute, it still ends at 60 min.
    let b = lease_of(&post(&latch, "", None));
    for minute in 1..=59 {
        tokio::time::advance(Duration::from_secs(60)).await;
        assert_eq!(
            post(&latch, &format!("/{b}/renew"), None).status,
            200,
            "{minute}"
        );
    }
    tokio::time::advance(Duration::from_secs(60)).await;
    assert_eq!(post(&latch, &format!("/{b}/renew"), None).status, 404);
    assert_eq!(latch.size(), 0);
    let log = effects.lock().unwrap().clone();
    assert_eq!(
        log.iter().filter(|e| e.starts_with("released#")).count(),
        2,
        "{log:?}"
    );
    assert_eq!(log.iter().filter(|e| *e == "barrier").count(), 1, "{log:?}");
}

// ---- Properties: the fences, whatever the order of calls. ----

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const TICKETS: [&str; 4] = [
    "11111111111111111111111111111111",
    "22222222222222222222222222222222",
    "33333333333333333333333333333333",
    "44444444444444444444444444444444",
];

/// Random schedules against the production hold and barrier (`over_authority`):
/// - never two latches at once;
/// - no latch but a recovery's is granted while an inference this front admitted runs;
/// - an id is granted once; a generation only grows; a latch that ended (released, given back by its ticket, or
///   expired) is never renewed again;
/// - a ticket given back is never granted again;
/// - an expired latch owes a recovery, and while one is owed only a recovery's latch is granted.
#[tokio::test(start_paused = true)]
async fn the_fences_hold_over_random_schedules() {
    let mut grants = 0usize;
    for seed in 1..=300u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let authority = Authority::new();
        let latch = over_authority(&authority, || true)
            .latch
            .with_limits(Limits {
                ttl: Duration::from_millis(300),
                hard: Duration::from_millis(900),
                max: Duration::from_millis(2000),
                tombstones: if seed % 10 == 0 { 3 } else { 1024 },
            });
        let mut running: Vec<Inference> = Vec::new();
        let mut live: Option<(String, Option<&str>)> = None;
        let mut ended: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut given_back: HashSet<&str> = HashSet::new();
        let mut generation = 0u64;
        for op in 0..250 {
            let at = format!("seed {seed} op {op}");
            // What the table holds after any time that passed.
            if latch.size() == 0 {
                if let Some((id, _)) = live.take() {
                    ended.push(id);
                }
            }
            match rng.below(9) {
                0..=2 => {
                    let ticket = (rng.below(2) == 0).then(|| TICKETS[rng.below(4) as usize]);
                    let recovery = rng.below(4) == 0;
                    let mut ask = serde_json::Map::new();
                    if let Some(t) = ticket {
                        ask.insert("ticket".into(), json!(t));
                    }
                    if recovery {
                        ask.insert("recovery".into(), json!(true));
                    }
                    if rng.below(3) == 0 {
                        ask.insert("maxMs".into(), json!(rng.below(4000)));
                    }
                    let owed = latch.recovery_owed();
                    let a = post(&latch, "", Some(&Value::Object(ask).to_string()));
                    if a.status == 201 {
                        let body = a.body.clone().unwrap();
                        let id = lease_of(&a);
                        let again = live.as_ref().is_some_and(|(l, _)| *l == id);
                        if !again {
                            grants += 1;
                            assert!(live.is_none(), "{at}: a second latch beside one held");
                            assert!(seen.insert(id.clone()), "{at}: an id granted twice");
                            assert!(
                                recovery || running.is_empty(),
                                "{at}: granted beside an inference"
                            );
                            assert!(recovery || !owed, "{at}: granted while a recovery is owed");
                            let g = body["generation"].as_u64().unwrap();
                            assert!(g > generation, "{at}: generation {g} after {generation}");
                            generation = g;
                            let hard = body["hardMs"].as_u64().unwrap();
                            assert!((900..=2000).contains(&hard), "{at}: cap {hard}");
                            assert_eq!(body["ttlMs"], json!(300), "{at}");
                            live = Some((id, ticket));
                        }
                        assert!(
                            ticket.is_none_or(|t| !given_back.contains(t)),
                            "{at}: a ticket given back was granted"
                        );
                    } else {
                        assert!(matches!(a.status, 409 | 410 | 503), "{at}: {}", a.status);
                        if a.status == 410 {
                            assert!(ticket.is_some_and(|t| given_back.contains(t)), "{at}");
                        }
                    }
                }
                3 => {
                    if let Some((id, _)) = live.as_ref() {
                        assert_eq!(
                            post(&latch, &format!("/{id}/renew"), None).status,
                            200,
                            "{at}"
                        );
                    }
                }
                4 => {
                    if let Some((id, _)) = live.take() {
                        assert_eq!(delete(&latch, &format!("/{id}"), None).status, 204, "{at}");
                        ended.push(id);
                    }
                }
                5 => {
                    let t = TICKETS[rng.below(4) as usize];
                    assert_eq!(
                        delete(&latch, &format!("/ticket/{t}"), None).status,
                        204,
                        "{at}"
                    );
                    // Remembered unless the table was full, and then every new ask is refused instead.
                    given_back.insert(t);
                    if live.as_ref().is_some_and(|(_, ticket)| *ticket == Some(t)) {
                        if let Some((id, _)) = live.take() {
                            ended.push(id);
                        }
                    }
                }
                6 => {
                    if rng.below(2) == 0 {
                        if let Ok(i) = authority.enter_inference() {
                            running.push(i);
                        }
                    } else {
                        running.pop();
                    }
                }
                7 => tokio::time::advance(Duration::from_millis(rng.below(500))).await,
                _ => {
                    // A repair: a wrong generation lifts nothing; the held latch's own may (if it is a
                    // recovery's and the incident was owed when it was taken).
                    if let Some((id, _)) = live.as_ref() {
                        let mut keys: Vec<String> =
                            TICKETS.iter().map(|t| (*t).to_owned()).collect();
                        keys.extend(ended.iter().cloned());
                        let t = keys[rng.below(keys.len() as u64) as usize].clone();
                        let owed = latch.recovery_owed();
                        let wrong = json!({"lease": id, "generation": generation + 1}).to_string();
                        let refused = delete(&latch, &format!("/recovery/{t}"), Some(&wrong));
                        // 204 only for an incident already completed.
                        assert!(matches!(refused.status, 409 | 204), "{at}");
                        assert_eq!(
                            latch.recovery_owed(),
                            owed,
                            "{at}: a wrong proof changed what is owed"
                        );
                        let right = json!({"lease": id, "generation": generation}).to_string();
                        let answer = delete(&latch, &format!("/recovery/{t}"), Some(&right));
                        assert!(matches!(answer.status, 409 | 204), "{at}");
                    }
                }
            }
            for id in &ended {
                assert_eq!(
                    post(&latch, &format!("/{id}/renew"), None).status,
                    404,
                    "{at}: an ended latch was renewed"
                );
            }
            assert!(latch.size() <= 1, "{at}");
        }
    }
    assert!(grants > 200, "{grants}");
}

/// A given-back ticket stays refused when the table of given-back tickets is full: new asks are refused (503)
/// rather than an old cancellation forgotten.
#[tokio::test(start_paused = true)]
async fn a_full_table_of_given_back_tickets_refuses_rather_than_forgets() {
    let effects = Arc::new(Mutex::new(Vec::new()));
    let latch = scripted(&[], &effects).with_limits(Limits {
        tombstones: 4,
        ..Limits::default()
    });
    let ticket = |n: u32| format!("{n:032x}");
    for n in 0..4 {
        assert_eq!(
            delete(&latch, &format!("/ticket/{}", ticket(n)), None).status,
            204
        );
    }
    assert_eq!(post(&latch, "", None).status, 201);
    assert_eq!(
        delete(&latch, &format!("/ticket/{}", ticket(99)), None).status,
        204
    );
    for n in 0..4 {
        let ask = json!({"ticket": ticket(n)}).to_string();
        assert_eq!(post(&latch, "", Some(&ask)).status, 410, "{n}");
    }
    assert_eq!(post(&latch, "", None).status, 503);
    let ask = json!({"ticket": ticket(99)}).to_string();
    assert_eq!(post(&latch, "", Some(&ask)).status, 503);
}
