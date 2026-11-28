//! sbstndalton/noevia#2972: differential replay of the latch registry. `tests/fixtures/
//! inference-admission-latch-node.v2.json` (tools/gen-admission-latch-oracle.cjs) holds what Node's
//! registry (core `inference-admission-lease.cjs` `createAdmissionRoutes`, asked over loopback as the
//! front asks it) answered each step of synthetic schedules, and which holds it took and gave back at
//! that step. The Rust registry ([`engine_admission::latch`]) is driven through the same schedules, read
//! from the fixture, over the same synthetic holds, and must answer every step the same: status, body,
//! the two refusal headers, the holds in the same order, and the number of latches left.
//!
//! Time is tokio's paused clock, so the TTL and settle steps are exact.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use engine_admission::latch::{
    Answer, Fault, Fence, GateLease, Holds, Leave, Registry, Session, Settle, Target, Wait,
};
use model_stream::Cancel;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

type Log = Arc<Mutex<Vec<String>>>;

/// core tools/admission-oracle-scenarios.cjs `holds(spec, log)`.
struct Synthetic {
    spec: Value,
    log: Log,
    waiting: Mutex<Vec<oneshot::Sender<()>>>,
}

impl Synthetic {
    fn push(&self, line: impl Into<String>) {
        self.log.lock().unwrap().push(line.into());
    }

    fn leave(&self, line: &'static str) -> Leave {
        let log = Arc::clone(&self.log);
        Leave::new(move || log.lock().unwrap().push(line.to_owned()))
    }

    async fn wait(&self) {
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().unwrap().push(tx);
        let _ = rx.await;
    }

    fn open(&self) {
        for tx in self.waiting.lock().unwrap().drain(..) {
            let _ = tx.send(());
        }
    }

    /// What a thrown `Object.assign(Error(message), fields)` carried.
    fn thrown(message: &str, fields: &Value) -> Fault {
        Fault {
            status: fields["status"]
                .as_u64()
                .and_then(|s| u16::try_from(s).ok()),
            message: Some(message.to_owned()),
            public: fields["publicMessage"].as_str().map(str::to_owned),
            code: fields["code"].as_str().map(str::to_owned),
        }
    }

    fn maintenance(&self, with_code: bool) -> Result<(), Fault> {
        let m = &self.spec["maintenance"];
        if m["status"].is_u64() {
            let mut fault = Self::thrown(m["message"].as_str().unwrap_or(""), m);
            if !with_code {
                fault.code = None;
            }
            return Err(fault);
        }
        Ok(())
    }
}

impl Holds for Synthetic {
    fn enter(&self) -> Result<Leave, Fault> {
        self.maintenance(false)?;
        self.push("enter");
        Ok(self.leave("leave"))
    }

    fn enter_within<'a>(
        &'a self,
        wait: Duration,
        gone: &'a Cancel,
    ) -> Wait<'a, Result<Leave, Fault>> {
        Box::pin(async move {
            self.maintenance(true)?;
            self.push(format!("enter-within {}", wait.as_millis()));
            if self.spec["exchangeWait"] == true {
                self.wait().await;
            }
            if gone.is_cancelled() {
                return Err(Fault::default());
            }
            Ok(self.leave("leave"))
        })
    }

    fn gate<'a>(
        &'a self,
        model: &'a str,
        max_wait: Duration,
        _gone: &'a Cancel,
    ) -> Option<Wait<'a, Result<GateLease, Fault>>> {
        let gate = &self.spec["gate"];
        if !gate.is_object() {
            return None;
        }
        Some(Box::pin(async move {
            self.push(format!("gate {model} {}", max_wait.as_millis()));
            if gate["wait"] == true {
                self.wait().await;
            }
            if gate["refuse"].is_object() {
                return Err(Self::thrown("gate words", &gate["refuse"]));
            }
            Ok(GateLease {
                header: gate["header"].as_str().map(str::to_owned),
                release: self.leave("gate-release"),
            })
        }))
    }

    fn budget<'a>(&'a self, model: &'a str, _gone: &'a Cancel) -> Wait<'a, Result<(), Fault>> {
        Box::pin(async move {
            self.push(format!("budget {model}"));
            match &self.spec["budget"] {
                b if b.is_object() => Err(Self::thrown("over", b)),
                _ => Ok(()),
            }
        })
    }

    fn machine_target<'a>(&'a self, _role: &'a str) -> Wait<'a, Result<Option<Target>, Fault>> {
        let machine = &self.spec["machine"];
        let target = machine.is_object().then(|| Target {
            machine: if machine["moved"] == true {
                "other"
            } else {
                "m1"
            }
            .to_owned(),
            model: "m".to_owned(),
            place: None,
            unready: None,
        });
        Box::pin(async move { Ok(target) })
    }

    fn machine_ready<'a>(&'a self, _target: &'a Target) -> Wait<'a, Result<(), Fault>> {
        Box::pin(async move {
            self.push("ready");
            let machine = &self.spec["machine"];
            if machine["wait"] == true {
                self.wait().await;
            }
            match &machine["unready"] {
                u if u.is_object() => Err(Fault {
                    status: None,
                    message: None,
                    public: u["error"].as_str().map(str::to_owned),
                    code: u["code"].as_str().map(str::to_owned),
                }),
                _ => Ok(()),
            }
        })
    }

    fn begin_turn<'a>(&'a self, _machine: &'a str) -> Wait<'a, Result<Leave, Fault>> {
        Box::pin(async move {
            self.push("turn");
            Ok(self.leave("turn-end"))
        })
    }

    fn diary(&self) -> bool {
        self.spec["diary"].is_object()
    }

    fn throttled(&self, user: &str) -> bool {
        self.push(format!("throttle {user}"));
        self.spec["diary"]["limited"] == true
    }

    fn foreground(&self) -> Leave {
        self.push("pause");
        self.leave("resume")
    }
}

fn session(v: &Value) -> Option<Session> {
    Some(Session {
        epoch: v["epoch"].as_str()?.to_owned(),
        incarnation: v["incarnation"].as_u64()?,
    })
}

fn ticket(n: &mut u32) -> String {
    *n += 1;
    format!("{n:032x}")
}

/// What the recorder kept of an answer.
fn seen(answer: &Answer, id: &str) -> Value {
    let mut body = answer.body.clone().unwrap_or(Value::Null);
    if body["lease"] == id {
        body["lease"] = json!("<lease>");
    }
    let mut out = json!({ "status": answer.status, "body": body });
    let mut hdr = serde_json::Map::new();
    if let Some(code) = answer.code.as_ref() {
        hdr.insert("code".into(), json!(code));
    }
    if let Some(wait) = answer.retry_after {
        hdr.insert("retryAfter".into(), json!(wait));
    }
    if !hdr.is_empty() {
        out["hdr"] = Value::Object(hdr);
    }
    out
}

async fn settle(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

async fn replay(fixture: &Value, scenario: &Value) {
    let name = scenario["name"].as_str().unwrap();
    let log: Log = Arc::default();
    let holds = Arc::new(Synthetic {
        spec: scenario["spec"].clone(),
        log: Arc::clone(&log),
        waiting: Mutex::default(),
    });
    let registry = Registry::with_timing(
        Arc::clone(&holds) as Arc<dyn Holds>,
        Duration::from_millis(fixture["ttlMs"].as_u64().unwrap()),
        Duration::from_millis(fixture["settleMs"].as_u64().unwrap()),
        Duration::from_millis(fixture["gateWaitMs"].as_u64().unwrap()),
    );
    let schedule = scenario["schedule"].as_array().unwrap();
    let a = &fixture["sessions"]["own"];
    // The recorder's `own`: the session the schedule started with, or the first it was given.
    let own = if scenario.get("session").is_some() {
        schedule
            .iter()
            .find(|s| s[0] == "session" && s[1].is_object())
            .map_or(a, |s| &s[1])
            .clone()
    } else {
        registry.set_session(session(a));
        a.clone()
    };
    let mut tickets = 0u32;
    let mut leases: Vec<String> = Vec::new();
    let mut covers: Vec<Option<Settle>> = Vec::new();
    let mut logged = 0usize;
    let never = Cancel::new();
    for (i, (step, want)) in schedule
        .iter()
        .zip(scenario["steps"].as_array().unwrap())
        .enumerate()
    {
        let (op, arg, extra) = (step[0].as_str().unwrap(), &step[1], &step[2]);
        let fenced = |v: &Value| {
            (
                v["epoch"].as_str().map(str::to_owned),
                v["incarnation"].as_u64().map(|n| n.to_string()),
            )
        };
        let mut got = json!({ "op": op });
        let merge = |got: &mut Value, more: Value| {
            for (k, v) in more.as_object().unwrap() {
                got[k] = v.clone();
            }
        };
        match op {
            "acquire" | "acquire-as" | "reacquire" => {
                let id = if op == "reacquire" {
                    leases[usize::try_from(arg.as_u64().unwrap()).unwrap()].clone()
                } else {
                    ticket(&mut tickets)
                };
                let (epoch, incarnation) = fenced(if op == "acquire-as" { extra } else { &own });
                let fence = Fence {
                    epoch: epoch.as_deref(),
                    incarnation: incarnation.as_deref(),
                };
                let ask = if op == "reacquire" { extra } else { arg };
                let answer = registry.put(&id, fence, ask, &never).await.unwrap();
                if answer.status == 201 {
                    leases.push(id.clone());
                }
                merge(&mut got, seen(&answer, &id));
            }
            "acquire-abort" | "acquire-given-back" => {
                let id = ticket(&mut tickets);
                let gone = Cancel::new();
                let (epoch, incarnation) = fenced(&own);
                let asking = tokio::spawn({
                    let (registry, id, ask, gone) =
                        (registry.clone(), id.clone(), arg.clone(), gone.clone());
                    async move {
                        let fence = Fence {
                            epoch: epoch.as_deref(),
                            incarnation: incarnation.as_deref(),
                        };
                        registry.put(&id, fence, &ask, &gone).await
                    }
                });
                settle(30).await;
                if op == "acquire-abort" {
                    // The asker leaves and its ticket is given back (lib.rs `Pending`).
                    gone.cancel();
                    registry.give_back(&id);
                    settle(30).await;
                    holds.open();
                    settle(30).await;
                    let outcome = if asking.await.unwrap().is_some() {
                        "answered"
                    } else {
                        "gone"
                    };
                    got["outcome"] = json!(outcome);
                } else {
                    got["release"] = json!(registry.give_back(&id).status);
                    settle(30).await;
                    holds.open();
                    let answer = asking.await.unwrap().unwrap();
                    merge(&mut got, seen(&answer, &id));
                }
            }
            "renew" | "renew-as" => {
                let id = match arg.as_u64() {
                    Some(n) => leases[usize::try_from(n).unwrap()].clone(),
                    None => ticket(&mut tickets),
                };
                let (epoch, incarnation) = fenced(if op == "renew-as" { extra } else { &own });
                let fence = Fence {
                    epoch: epoch.as_deref(),
                    incarnation: incarnation.as_deref(),
                };
                merge(&mut got, seen(&registry.renew(&id, fence), &id));
            }
            "release" => {
                let id = &leases[usize::try_from(arg.as_u64().unwrap()).unwrap()];
                merge(&mut got, seen(&registry.give_back(id), id));
            }
            "raw" => {
                let id = extra
                    .as_str()
                    .unwrap()
                    .trim_start_matches('/')
                    .trim_end_matches("/renew");
                let (epoch, incarnation) = fenced(&own);
                let fence = Fence {
                    epoch: epoch.as_deref(),
                    incarnation: incarnation.as_deref(),
                };
                let answer = match arg.as_str().unwrap() {
                    "PUT" => registry
                        .put(id, fence, &json!({ "model": "m" }), &never)
                        .await
                        .unwrap(),
                    "POST" => registry.renew(id, fence),
                    _ => registry.give_back(id),
                };
                merge(&mut got, seen(&answer, id));
            }
            "session" => registry.set_session(session(arg)),
            "cover" => {
                let n = usize::try_from(arg.as_u64().unwrap()).unwrap();
                let cover = registry.cover(&leases[n], extra.as_str().unwrap());
                got["covered"] = json!(cover.is_some());
                if cover.is_some() {
                    covers.resize_with(covers.len().max(n + 1), || None);
                    covers[n] = cover;
                }
            }
            "settle" => {
                let n = usize::try_from(arg.as_u64().unwrap()).unwrap();
                covers[n].as_ref().unwrap().settle();
            }
            "wait" => settle(arg.as_u64().unwrap()).await,
            other => panic!("{name}: unknown step {other}"),
        }
        settle(10).await;
        let all = log.lock().unwrap().clone();
        got["holds"] = json!(all[logged..]);
        logged = all.len();
        got["open"] = json!(registry.size());
        assert_eq!(&got, want, "{name} step {i} ({op})");
    }
    settle(1000).await;
    let all = log.lock().unwrap().clone();
    assert_eq!(json!(all[logged..]), scenario["after"], "{name}: after");
    assert_eq!(json!(registry.size()), scenario["open"], "{name}: open");
}

#[tokio::test(start_paused = true)]
async fn the_rust_registry_answers_every_recorded_schedule_as_nodes_did() {
    let fixture: Value = serde_json::from_str(include_str!(
        "fixtures/inference-admission-latch-node.v2.json"
    ))
    .unwrap();
    assert_eq!(fixture["version"], 2);
    let scenarios = fixture["scenarios"].as_array().unwrap();
    assert!(scenarios.len() >= 49, "{}", scenarios.len());
    let mut steps = 0;
    for scenario in scenarios {
        replay(&fixture, scenario).await;
        steps += scenario["steps"].as_array().unwrap().len();
    }
    assert!(steps >= 150, "{steps}");
}

/// The replay can fail: a registry that differs in one decision is told apart from Node's.
#[tokio::test(start_paused = true)]
#[should_panic(expected = "ticket-latched-twice-409-given-back-404 step 3")]
async fn a_registry_that_forgot_given_back_tickets_is_caught() {
    let mut fixture: Value = serde_json::from_str(include_str!(
        "fixtures/inference-admission-latch-node.v2.json"
    ))
    .unwrap();
    let scenario = fixture["scenarios"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["name"] == "ticket-latched-twice-409-given-back-404")
        .unwrap();
    // As if Node had latched a given-back ticket again: the Rust registry's 404 must not match.
    scenario["steps"][3]["status"] = json!(201);
    let scenario = scenario.clone();
    replay(&fixture, &scenario).await;
}
