//! sbstndalton/noevia#3247 slice F (`NOEVIA_RUST_ADMISSION_AUTHORITY`): a machine's turn in this
//! front's own latch.
//!
//! - the Node oracle: `tests/fixtures/admission-machine-turn-node.v1.json`
//!   (tools/gen-admission-machine-oracle.cjs: core's own createAdmissionRoutes, createChatMachines and
//!   createMachineHealth over a scripted fetch and a scripted registry) replayed step by step against
//!   the production path (crates/engine-admission `latch::Registry` over [`NativeHolds`] over
//!   [`MachineSide`] over the real [`Service`]): status, body, the refusal headers, every URL a machine
//!   was asked, the turns counted on each machine and the latches left;
//! - contract tests of each answer the caller reads, through `Admission::enter(Ask::Machine)`;
//! - scenarios with a counting fake Node: switch on and off, bound and not, Node dead;
//! - a property test over random interleavings on two machines.
//!
//! Synthetic only: QA-named machines, no network (the fetch is a script), no account data.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::model_maint::admission_latch::NativeHolds;
use crate::model_maint::Maint;
use engine_admission::latch::{Answer, Fence, Holds, Registry, Session};
use engine_admission::machine_health::{FetchError, Reply};
use engine_admission::{authority, Admission, Ask, Authority};
use model_stream::Cancel;
use serde_json::{json, Map};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use tokio::sync::oneshot;

const FIXTURE: &str = include_str!("../../tests/fixtures/admission-machine-turn-node.v1.json");
const BUSY: &str = "The model is busy. Try again shortly.";
const MACHINES: [&str; 2] = ["qa-m1", "qa-m2"];

/// What the machines and the registry are, as a schedule says (the recorder's `world`).
#[derive(Default)]
struct World {
    /// The registry's `chatTarget` answer: an object, null, or `"throw"` (it cannot be read).
    target: Mutex<Value>,
    answers: Mutex<Map<String, Value>>,
    fetched: Mutex<Vec<String>>,
    waiting: Mutex<Vec<oneshot::Sender<()>>>,
    /// Requests that carried a header: none ever should (no key of this machine is sent).
    with_headers: AtomicUsize,
}

impl World {
    fn open(&self) {
        for go in self.waiting.lock().unwrap().drain(..) {
            let _ = go.send(());
        }
    }

    fn patch(&self, patch: &Value) {
        if let Some(target) = patch.get("target") {
            *self.target.lock().unwrap() = target.clone();
        }
        if let Some(answers) = patch.get("answers").and_then(Value::as_object) {
            let mut mine = self.answers.lock().unwrap();
            for (url, answer) in answers {
                mine.insert(url.clone(), answer.clone());
            }
        }
    }

    /// The registry's state that answers `chatTarget('smart')` with `target`.
    fn state(&self) -> Result<Value, ()> {
        let target = self.target.lock().unwrap().clone();
        if target == "throw" {
            return Err(());
        }
        if target.is_null() {
            return Ok(registry::empty());
        }
        let row = json!({
            "version": 1,
            "machines": [target["machine"]],
            "assignments": { "chatSmart": {
                "machine": target["machine"]["id"], "port": target["port"], "model": target["model"],
            } },
        });
        Ok(registry::state(Some(&row.to_string())))
    }
}

/// The recorder's scripted fetch.
#[derive(Clone)]
struct Scripted(Arc<World>);

impl Fetch for Scripted {
    fn get(
        &self,
        url: &str,
        headers: &[(String, String)],
        _timeout: Duration,
        body_cap: Option<usize>,
    ) -> impl Future<Output = Result<Reply, FetchError>> + Send {
        let (world, url, keyed) = (Arc::clone(&self.0), url.to_owned(), !headers.is_empty());
        async move {
            if keyed {
                world.with_headers.fetch_add(1, Ordering::SeqCst);
            }
            world.fetched.lock().unwrap().push(url.clone());
            let answer = world.answers.lock().unwrap().get(&url).cloned();
            let Some(answer) = answer else {
                return Err(FetchError::Network);
            };
            if answer["wait"] == true {
                let (tx, rx) = oneshot::channel();
                world.waiting.lock().unwrap().push(tx);
                let _ = rx.await;
            }
            match answer["error"].as_str() {
                Some("EPUBLICADDR") => return Err(FetchError::NotOnThisNetwork),
                Some("ECONNREFUSED") => return Err(FetchError::Refused),
                Some("TimeoutError") => return Err(FetchError::Timeout),
                Some("ENOTFOUND") => return Err(FetchError::NotFound),
                Some("redirect") => return Err(FetchError::Redirect),
                Some(_) => return Err(FetchError::Network),
                None => {}
            }
            let status = u16::try_from(answer["status"].as_u64().unwrap()).unwrap();
            let ok = (200..=299).contains(&status);
            Ok(Reply {
                status,
                body: (body_cap.is_some() && ok)
                    .then(|| Ok(answer["body"].as_str().unwrap_or("").to_owned())),
            })
        }
    }
}

/// `authority`: the switch's value (`None`: unset). The front's own latch is on in every case.
fn maint_at(authority: Option<&str>, port: u16) -> Arc<Maint> {
    Arc::new(lookup(&env_with(authority, port)).unwrap())
}

fn env_with(authority: Option<&str>, port: u16) -> Vec<(&'static str, String)> {
    let mut env = vec![
        ("MODEL_MANAGER_KIND", "llamacpp".to_owned()),
        (
            "MODEL_MANAGER_BASE_URL",
            format!("http://127.0.0.1:{port}/v1"),
        ),
        ("NOEVIA_LEGACY_UPSTREAM", format!("http://127.0.0.1:{port}")),
        (
            "NOEVIA_PROJECT_STORE_TOKEN",
            "synthetic-store-token-0123456789abcdef".to_owned(),
        ),
        (crate::config::ADMISSION_LATCH, "rust".to_owned()),
    ];
    if let Some(v) = authority {
        env.push((SWITCH, v.to_owned()));
    }
    env
}

fn lookup(env: &[(&str, String)]) -> Result<Maint, String> {
    let get = |k: &str| env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone());
    let engine = Arc::new(server_stats::Engine::from_lookup(&get).unwrap());
    let sizing = Arc::new(crate::model_sizing::Sizing::from_lookup(
        engine.kind(),
        Arc::clone(&engine),
        &get,
    ));
    Maint::from_lookup(engine.kind(), &engine, sizing, &get)
}

struct Rig {
    world: Arc<World>,
    service: Arc<Service>,
    holds: Arc<NativeHolds>,
    registry: Registry,
}

const EPOCH_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// The production holds over the scripted world, the switch on unless `authority` says otherwise.
fn rig_with(authority: Option<&str>, bound: bool, ttl: Duration, settle: Duration) -> Rig {
    let world = Arc::new(World::default());
    let service = Arc::new(Service::default());
    let reader = Arc::clone(&world);
    let states: States = Arc::new(move || {
        let state = reader.state();
        Box::pin(async move { state })
    });
    let side: Arc<dyn Machines> = Arc::new(MachineSide::new(
        states,
        Scripted(Arc::clone(&world)),
        Arc::clone(&service),
    ));
    let mut holds = NativeHolds::new(maint_at(authority, 9));
    if bound {
        holds = holds.with_machines(side);
    }
    let holds = Arc::new(holds);
    let registry = Registry::with_timing(
        Arc::clone(&holds) as Arc<dyn Holds>,
        ttl,
        settle,
        engine_admission::GATE_WAIT,
    );
    Rig {
        world,
        service,
        holds,
        registry,
    }
}

fn rig() -> Rig {
    let rig = rig_with(
        Some("1"),
        true,
        Duration::from_secs(60),
        Duration::from_secs(5),
    );
    rig.registry.set_session(Some(Session {
        epoch: EPOCH_A.to_owned(),
        incarnation: 1,
    }));
    rig
}

fn fence_a() -> Fence<'static> {
    Fence {
        epoch: Some(EPOCH_A),
        incarnation: Some("1"),
    }
}

fn machine(id: &str, name: &str, address: &str) -> Value {
    json!({ "id": id, "name": name, "address": address })
}

fn target(machine: &Value, model: &str, port: u16) -> Value {
    json!({
        "role": "smart", "service": "chatSmart", "machine": machine, "port": port, "model": model,
        "baseUrl": format!("{}:{port}", machine["address"].as_str().unwrap()),
    })
}

fn t1() -> Value {
    target(
        &machine("qa-m1", "QA Pi", "http://qa-pi.lan"),
        "qa-remote",
        8080,
    )
}

fn t2() -> Value {
    target(
        &machine("qa-m2", "QA Rock", "http://qa-rock.lan"),
        "qa-remote",
        9090,
    )
}

/// The machine at `t` is up and serves its model.
fn serving(t: &Value) -> Value {
    let base = t["baseUrl"].as_str().unwrap();
    let model = t["model"].as_str().unwrap();
    json!({ "answers": {
        format!("{base}/health"): { "status": 200 },
        format!("{base}/v1/models"): { "status": 200, "body": json!({ "data": [{ "id": model }] }).to_string() },
        format!("{base}/props?model={model}"): { "status": 200, "body": "{}" },
    } })
}

fn ask(machine: &str, model: &str) -> Value {
    json!({ "role": "smart", "machine": machine, "model": model })
}

fn turns(service: &Service) -> Value {
    let mut out = Map::new();
    for id in MACHINES {
        let n = service.native_turns(id);
        if n > 0 {
            out.insert(id.to_owned(), json!(n));
        }
    }
    Value::Object(out)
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
    let mut hdr = Map::new();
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

fn session(v: &Value) -> Option<Session> {
    Some(Session {
        epoch: v["epoch"].as_str()?.to_owned(),
        incarnation: v["incarnation"].as_u64()?,
    })
}

async fn replay(fixture: &Value, scenario: &Value) {
    let name = scenario["name"].as_str().unwrap();
    let rig = rig_with(
        Some("1"),
        true,
        Duration::from_millis(fixture["ttlMs"].as_u64().unwrap()),
        Duration::from_millis(fixture["settleMs"].as_u64().unwrap()),
    );
    let (world, service, registry) = (&rig.world, &rig.service, &rig.registry);
    world.patch(&scenario["world"]);
    // The recorder's `beginThrows`: here a measurement on that machine that does not leave, which is
    // what makes the machine service refuse a turn.
    let stuck = |on: bool| {
        if on {
            service.test_measuring("qa-m1");
        } else {
            service.test_idle();
        }
    };
    stuck(scenario["world"]["beginThrows"] == true);
    let schedule = scenario["schedule"].as_array().unwrap();
    let a = &fixture["sessions"]["own"];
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
    let fenced = |v: &Value| {
        (
            v["epoch"].as_str().map(str::to_owned),
            v["incarnation"].as_u64().map(|n| n.to_string()),
        )
    };
    let mut tickets = 0u32;
    let mut leases: Vec<String> = Vec::new();
    let mut fetched = 0usize;
    let never = Cancel::new();
    let lease_at = |leases: &[String], tickets: &mut u32, n: &Value| match n.as_u64() {
        Some(n) => leases[usize::try_from(n).unwrap()].clone(),
        None => ticket(tickets),
    };
    for (i, (step, want)) in schedule
        .iter()
        .zip(scenario["steps"].as_array().unwrap())
        .enumerate()
    {
        let (op, arg, extra) = (step[0].as_str().unwrap(), &step[1], &step[2]);
        let mut got = json!({ "op": op });
        let merge = |got: &mut Value, more: Value| {
            for (k, v) in more.as_object().unwrap() {
                got[k] = v.clone();
            }
        };
        match op {
            "acquire" | "acquire-as" | "reacquire" => {
                let id = if op == "reacquire" {
                    lease_at(&leases, &mut tickets, arg)
                } else {
                    ticket(&mut tickets)
                };
                let (epoch, incarnation) = fenced(if op == "acquire-as" { extra } else { &own });
                let fence = Fence {
                    epoch: epoch.as_deref(),
                    incarnation: incarnation.as_deref(),
                };
                let body = if op == "reacquire" { extra } else { arg };
                let answer = registry.put(&id, fence, body, &never).await.unwrap();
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
                    let (registry, id, body, gone) =
                        (registry.clone(), id.clone(), arg.clone(), gone.clone());
                    async move {
                        let fence = Fence {
                            epoch: epoch.as_deref(),
                            incarnation: incarnation.as_deref(),
                        };
                        registry.put(&id, fence, &body, &gone).await
                    }
                });
                settle(30).await;
                if op == "acquire-abort" {
                    // The asker leaves and its ticket is given back (crates/engine-admission `Pending`).
                    gone.cancel();
                    registry.give_back(&id);
                    settle(30).await;
                    world.open();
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
                    world.open();
                    let answer = asking.await.unwrap().unwrap();
                    merge(&mut got, seen(&answer, &id));
                }
            }
            "renew" => {
                let id = lease_at(&leases, &mut tickets, arg);
                let (epoch, incarnation) = fenced(&own);
                let fence = Fence {
                    epoch: epoch.as_deref(),
                    incarnation: incarnation.as_deref(),
                };
                merge(&mut got, seen(&registry.renew(&id, fence), &id));
            }
            "release" => {
                let id = lease_at(&leases, &mut tickets, arg);
                merge(&mut got, seen(&registry.give_back(&id), &id));
            }
            "session" => registry.set_session(session(arg)),
            "world" => {
                world.patch(arg);
                if let Some(on) = arg.get("beginThrows").and_then(Value::as_bool) {
                    stuck(on);
                }
            }
            "wait" => settle(arg.as_u64().unwrap()).await,
            other => panic!("{name}: unknown step {other}"),
        }
        settle(10).await;
        let all = world.fetched.lock().unwrap().clone();
        got["fetched"] = json!(all[fetched..]);
        fetched = all.len();
        got["turns"] = turns(service);
        got["open"] = json!(registry.size());
        assert_eq!(&got, want, "{name} step {i} ({op})");
    }
    settle(1000).await;
    let all = world.fetched.lock().unwrap().clone();
    let after =
        json!({ "fetched": all[fetched..], "turns": turns(service), "open": registry.size() });
    assert_eq!(after, scenario["after"], "{name}: after");
    assert_eq!(
        world.with_headers.load(Ordering::SeqCst),
        0,
        "{name}: a request to a machine carried a header"
    );
}

fn fixture() -> Value {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    assert_eq!(fixture["version"], 1);
    fixture
}

#[tokio::test(start_paused = true)]
async fn this_fronts_latch_answers_every_recorded_machine_schedule_as_nodes_did() {
    let fixture = fixture();
    let scenarios = fixture["scenarios"].as_array().unwrap();
    assert!(scenarios.len() >= 30, "{}", scenarios.len());
    let mut steps = 0;
    for scenario in scenarios {
        replay(&fixture, scenario).await;
        steps += scenario["steps"].as_array().unwrap().len();
    }
    assert!(steps >= 90, "{steps}");
}

/// The fixture is of the sources it names, and every refusal in it holds nothing.
#[test]
fn the_fixture_is_pinned_and_no_recorded_refusal_counts_a_turn() {
    let fixture = fixture();
    assert_eq!(fixture["sources"].as_object().unwrap().len(), 4);
    assert_eq!(fixture["coreCommit"].as_str().unwrap().len(), 40);
    let (mut grants, mut refusals) = (0, 0);
    for scenario in fixture["scenarios"].as_array().unwrap() {
        let mut open = 0u64;
        for step in scenario["steps"].as_array().unwrap() {
            let counted: u64 = step["turns"]
                .as_object()
                .unwrap()
                .values()
                .map(|n| n.as_u64().unwrap())
                .sum();
            // One turn per latch, never more, at every step of every schedule.
            assert_eq!(counted, step["open"].as_u64().unwrap(), "{scenario}");
            if step["op"].as_str().unwrap().contains("acquire") {
                match step["status"].as_u64() {
                    Some(201) => grants += 1,
                    _ => {
                        refusals += 1;
                        assert_eq!(step["open"].as_u64().unwrap(), open, "{step}");
                    }
                }
            }
            open = step["open"].as_u64().unwrap();
        }
        assert_eq!(scenario["after"]["open"], 0);
        assert_eq!(scenario["after"]["turns"], json!({}));
    }
    assert!(grants >= 20 && refusals >= 40, "{grants} {refusals}");
}

/// The replay can fail: an expectation that differs in one answer is told apart, naming the step.
#[tokio::test(start_paused = true)]
#[should_panic(expected = "registry-unreadable step 0")]
async fn a_latch_that_admitted_an_unreadable_registry_is_caught() {
    let mut fixture = fixture();
    let scenario = fixture["scenarios"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["name"] == "registry-unreadable")
        .unwrap();
    scenario["steps"][0]["status"] = json!(201);
    let scenario = scenario.clone();
    replay(&fixture, &scenario).await;
}

#[test]
fn the_switch_is_strict_and_off_by_default() {
    let read = |v: Option<&str>| lookup(&env_with(v, 9));
    for off in [None, Some(""), Some("0")] {
        assert!(!read(off).unwrap().admission_authority, "{off:?}");
    }
    assert!(read(Some("1")).unwrap().admission_authority);
    // Anything else refuses the start, naming the variable and never the value.
    for bad in [
        "true",
        "rust",
        "on",
        " 1",
        "1 ",
        "01",
        "2",
        "yes-secret-value",
    ] {
        assert_eq!(
            read(Some(bad)).err().unwrap(),
            format!("{SWITCH} must be unset, 0 or 1"),
            "{bad:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn off_or_unbound_these_holds_take_no_machine_turn_and_refuse_one_if_asked() {
    for (authority, bound) in [(None, true), (Some("0"), true), (Some("1"), false)] {
        let rig = rig_with(
            authority,
            bound,
            Duration::from_secs(60),
            Duration::from_secs(5),
        );
        rig.registry.set_session(Some(Session {
            epoch: EPOCH_A.to_owned(),
            incarnation: 1,
        }));
        rig.world.patch(&json!({ "target": t1() }));
        rig.world.patch(&serving(&t1()));
        assert!(!rig.holds.machine_turns(), "{authority:?} {bound}");
        assert!(!rig.registry.machine_turns());
        // Nothing gives these holds a machine's turn then (`Admission::native_for`); if anything
        // did, it is refused before the registry or a machine is asked, and nothing is counted.
        let got = rig
            .registry
            .put(
                &"a".repeat(32),
                fence_a(),
                &ask("qa-m1", "qa-remote"),
                &Cancel::new(),
            )
            .await
            .unwrap();
        assert_eq!(
            (got.status, got.code.as_deref()),
            (503, Some(UNAVAILABLE_CODE))
        );
        assert_eq!(
            got.body.unwrap(),
            json!({ "error": BUSY, "code": UNAVAILABLE_CODE })
        );
        assert_eq!(rig.registry.size(), 0);
        assert_eq!(turns(&rig.service), json!({}));
        assert!(rig.world.fetched.lock().unwrap().is_empty());
    }
}

/// What Node's client accepts as a `chatTarget` answer, and nothing else.
#[test]
fn a_registry_answer_that_is_not_a_target_is_unavailable() {
    assert_eq!(target_of(&Value::Null, "smart"), Ok(None));
    let good = target_of(&t1(), "smart").unwrap().unwrap();
    assert_eq!(
        (good.machine.as_str(), good.model.as_str()),
        ("qa-m1", "qa-remote")
    );
    let place = good.place.unwrap();
    assert_eq!(
        (
            place.role.as_str(),
            place.machine_name.as_str(),
            place.port,
            place.base_url.as_str()
        ),
        ("smart", "QA Pi", 8080, "http://qa-pi.lan:8080")
    );
    let mut bad = Vec::new();
    for (path, value) in [
        ("/machine/id", json!(5)),
        ("/machine", json!(null)),
        ("/baseUrl", json!(null)),
        ("/model", json!(7)),
        ("/port", json!("8080")),
        ("/port", json!(80.5)),
        ("/port", json!(null)),
    ] {
        let mut t = t1();
        *t.pointer_mut(path).unwrap() = value;
        bad.push(t);
    }
    bad.extend([json!({}), json!([]), json!("qa-m1"), json!(true)]);
    for t in bad {
        assert_eq!(target_of(&t, "smart"), Err(unavailable()), "{t}");
    }
}

// ---- through `Admission`, beside a counting fake Node ----

struct Node {
    seen: Mutex<Vec<(String, String, String)>>,
}

impl Node {
    fn puts(&self) -> Vec<(String, String)> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _, _)| m == "PUT")
            .map(|(_, path, body)| (path.clone(), body.clone()))
            .collect()
    }
}

/// A Node that latches every ask (201) and records what it was sent.
async fn node() -> (String, Arc<Node>) {
    use axum::body::Body;
    use axum::http::{Request, Response};
    let node = Arc::new(Node {
        seen: Mutex::new(Vec::new()),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let shared = Arc::clone(&node);
    let app = axum::Router::new().fallback(move |r: Request<Body>| {
        let node = Arc::clone(&shared);
        async move {
            let (method, path) = (r.method().to_string(), r.uri().path().to_owned());
            assert!(r.headers().contains_key("x-noevia-store-token"));
            let body = axum::body::to_bytes(r.into_body(), 4096).await.unwrap();
            let body = String::from_utf8_lossy(&body).into_owned();
            node.seen
                .lock()
                .unwrap()
                .push((method.clone(), path.clone(), body));
            let id = path
                .trim_start_matches("/internal/inference-admission/lease/")
                .trim_end_matches("/renew")
                .to_owned();
            let (status, body) = match method.as_str() {
                "PUT" => (201, json!({ "lease": id, "ttlMs": 60_000 }).to_string()),
                "POST" => (200, json!({ "ttlMs": 60_000 }).to_string()),
                _ => (204, String::new()),
            };
            Response::builder()
                .status(status)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap()
        }
    });
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, node)
}

/// An admission client over `rig`'s registry and a Node at `base` whose start is registered.
fn client(rig: &Rig, base: &str) -> (Arc<Admission>, Authority) {
    let authority = Authority::new();
    authority.node_session("qa-boot", 10).unwrap();
    rig.registry.set_session(Some(Session {
        epoch: authority.epoch().to_owned(),
        incarnation: authority::NATIVE_INCARNATION,
    }));
    let admission = Admission::with_authority(
        base,
        Some("synthetic-store-token-0123456789abcdef"),
        authority.clone(),
    )
    .unwrap()
    .with_latch(rig.registry.clone());
    (Arc::new(admission), authority)
}

const MACHINE: Ask<'static> = Ask::Machine {
    role: "smart",
    machine: "qa-m1",
    model: "qa-remote",
};

fn up(rig: &Rig) {
    rig.world.patch(&json!({ "target": t1() }));
    rig.world.patch(&serving(&t1()));
}

#[tokio::test]
async fn on_and_bound_the_turn_is_latched_here_and_node_is_never_asked() {
    let (base, node) = node().await;
    let rig = rig_with(
        Some("1"),
        true,
        Duration::from_secs(60),
        Duration::from_secs(5),
    );
    up(&rig);
    let (admission, authority) = client(&rig, &base);
    let lease = admission.enter(MACHINE, &Cancel::new()).await.unwrap();
    assert!(lease.headers().is_empty());
    assert!(lease.covered());
    assert_eq!(
        (rig.registry.size(), rig.service.native_turns("qa-m1")),
        (1, 1)
    );
    // Only the registry's own machine was asked, and only its three read paths.
    assert_eq!(
        *rig.world.fetched.lock().unwrap(),
        [
            "http://qa-pi.lan:8080/health",
            "http://qa-pi.lan:8080/v1/models",
            "http://qa-pi.lan:8080/props?model=qa-remote",
        ]
    );
    // A Node that restarts does not end this process's own lease or its turn.
    authority.node_session("qa-boot-2", 20).unwrap();
    assert!(lease.covered());
    assert_eq!(rig.service.native_turns("qa-m1"), 1);
    lease.release().await;
    assert_eq!(
        (rig.registry.size(), rig.service.native_turns("qa-m1")),
        (0, 0)
    );
    assert_eq!(authority.held(), 0);
    assert!(node.seen.lock().unwrap().is_empty(), "Node was asked");
}

#[tokio::test]
async fn on_and_bound_a_refusal_is_final_and_is_not_asked_of_node() {
    let (base, node) = node().await;
    let rig = rig_with(
        Some("1"),
        true,
        Duration::from_secs(60),
        Duration::from_secs(5),
    );
    let (admission, authority) = client(&rig, &base);
    let refused = |r: Result<engine_admission::Lease, engine_admission::Refused>| r.err().unwrap();
    // The role runs here now.
    rig.world.patch(&json!({ "target": null }));
    let r = refused(admission.enter(MACHINE, &Cancel::new()).await);
    assert_eq!((r.status, r.message.as_str(), r.code), (409, BUSY, None));
    // The registry cannot be read.
    rig.world.patch(&json!({ "target": "throw" }));
    let r = refused(admission.enter(MACHINE, &Cancel::new()).await);
    assert_eq!(
        (r.status, r.message.as_str(), r.code.as_deref()),
        (503, BUSY, Some(UNAVAILABLE_CODE))
    );
    // The machine is on another network: nothing is counted, its words say so.
    rig.world.patch(&json!({ "target": t1(), "answers": {
        "http://qa-pi.lan:8080/health": { "error": "EPUBLICADDR" } } }));
    let r = refused(admission.enter(MACHINE, &Cancel::new()).await);
    assert_eq!(
        (r.status, r.code.as_deref()),
        (409, Some("machineUnreachable"))
    );
    assert!(
        r.message.contains("its address is not on this network"),
        "{}",
        r.message
    );
    // A measurement on that machine does not leave: the turn is not counted.
    let rig2 = rig_with(
        Some("1"),
        true,
        Duration::from_secs(60),
        Duration::from_secs(5),
    );
    up(&rig2);
    rig2.service.test_measuring("qa-m1");
    let (admission2, authority2) = client(&rig2, &base);
    let r = refused(admission2.enter(MACHINE, &Cancel::new()).await);
    assert_eq!(
        (r.status, r.message.as_str(), r.code.as_deref()),
        (503, BUSY, Some(UNAVAILABLE_CODE))
    );
    assert_eq!(rig2.service.test_run_state(), json!("interrupted"));
    for (rig, authority) in [(&rig, &authority), (&rig2, &authority2)] {
        assert_eq!((rig.registry.size(), turns(&rig.service)), (0, json!({})));
        assert_eq!(authority.held(), 0);
    }
    assert!(node.seen.lock().unwrap().is_empty(), "Node was asked");
}

#[tokio::test]
async fn off_or_unbound_node_is_asked_exactly_as_before_and_no_node_is_a_refusal() {
    for (authority, bound) in [(None, true), (Some("0"), true), (Some("1"), false)] {
        let (base, node) = node().await;
        let rig = rig_with(
            authority,
            bound,
            Duration::from_secs(60),
            Duration::from_secs(5),
        );
        up(&rig);
        let (admission, _) = client(&rig, &base);
        let lease = admission.enter(MACHINE, &Cancel::new()).await.unwrap();
        let puts = node.puts();
        assert_eq!(puts.len(), 1, "{authority:?} {bound}");
        assert_eq!(
            puts[0].0,
            format!("/internal/inference-admission/lease/{}", lease.id())
        );
        assert_eq!(
            serde_json::from_str::<Value>(&puts[0].1).unwrap(),
            json!({ "role": "smart", "machine": "qa-m1", "model": "qa-remote" })
        );
        // Nothing of this process was asked or counted: the turn is Node's.
        assert_eq!((rig.registry.size(), turns(&rig.service)), (0, json!({})));
        assert!(rig.world.fetched.lock().unwrap().is_empty());
        lease.release().await;
        // No Node: the busy refusal, as before.
        let (dead, _) = client(&rig, "http://127.0.0.1:9");
        let r = dead.enter(MACHINE, &Cancel::new()).await.err().unwrap();
        assert_eq!((r.status, r.message.as_str()), (503, BUSY));
        assert_eq!((rig.registry.size(), turns(&rig.service)), (0, json!({})));
    }
}

#[tokio::test(start_paused = true)]
async fn a_caller_that_goes_away_at_any_point_leaves_no_turn_counted() {
    let rig = rig();
    rig.world.patch(&json!({ "target": t1() }));
    rig.world.patch(&serving(&t1()));
    rig.world.patch(&json!({ "answers": {
        "http://qa-pi.lan:8080/health": { "status": 200, "wait": true } } }));
    // Dropped while the readiness check waits.
    let asking = tokio::spawn({
        let registry = rig.registry.clone();
        async move {
            registry
                .put(
                    &"a".repeat(32),
                    fence_a(),
                    &ask("qa-m1", "qa-remote"),
                    &Cancel::new(),
                )
                .await
        }
    });
    settle(30).await;
    asking.abort();
    let _ = asking.await;
    rig.world.open();
    settle(30).await;
    assert_eq!((rig.registry.size(), turns(&rig.service)), (0, json!({})));
    // Dropped while the turn waits for a measurement to leave: the count it took is given back.
    let rig = rig_with(
        Some("1"),
        true,
        Duration::from_secs(60),
        Duration::from_secs(5),
    );
    rig.registry.set_session(Some(Session {
        epoch: EPOCH_A.to_owned(),
        incarnation: 1,
    }));
    up(&rig);
    rig.service.test_measuring("qa-m1");
    let asking = tokio::spawn({
        let registry = rig.registry.clone();
        async move {
            registry
                .put(
                    &"b".repeat(32),
                    fence_a(),
                    &ask("qa-m1", "qa-remote"),
                    &Cancel::new(),
                )
                .await
        }
    });
    settle(500).await;
    assert_eq!(
        rig.service.native_turns("qa-m1"),
        1,
        "counted while it waits"
    );
    asking.abort();
    let _ = asking.await;
    assert_eq!((rig.registry.size(), turns(&rig.service)), (0, json!({})));
}

/// A small deterministic generator (xorshift64*), so a failure names its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) % below
    }
}

/// Random interleavings of take, renew, give back (own, repeated, foreign), expiry and a session
/// change on two machines: at every step each machine counts exactly the leases that are live on
/// it, a give-back lowers only its own lease's count, a refused ask counts nothing, and at the end
/// nothing is counted.
#[tokio::test(start_paused = true)]
async fn random_schedules_keep_one_turn_per_live_lease_on_its_own_machine() {
    let ttl = Duration::from_millis(200);
    for seed in 1..=300u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let rig = rig_with(Some("1"), true, ttl, Duration::from_millis(50));
        rig.registry.set_session(Some(Session {
            epoch: EPOCH_A.to_owned(),
            incarnation: 1,
        }));
        rig.world.patch(&serving(&t1()));
        rig.world.patch(&serving(&t2()));
        let targets = [t1(), t2()];
        let mut tickets = 0u32;
        // (ticket, machine index) of every live lease, and every ticket ever given back.
        let mut live: Vec<(String, usize)> = Vec::new();
        let mut ended: Vec<String> = Vec::new();
        let never = Cancel::new();
        for step in 0..40 {
            let at = format!("seed {seed} step {step}");
            match rng.next(10) {
                0..=3 => {
                    // A take: the registry names one machine, the ask names one (the same, or not).
                    let (assigned, asked) = (rng.next(3), rng.next(2) as usize);
                    rig.world.patch(&json!({ "target": match assigned {
                        2 => Value::Null,
                        n => targets[n as usize].clone(),
                    } }));
                    let id = ticket(&mut tickets);
                    let got = rig
                        .registry
                        .put(&id, fence_a(), &ask(MACHINES[asked], "qa-remote"), &never)
                        .await
                        .unwrap();
                    if assigned as usize == asked {
                        assert_eq!(got.status, 201, "{at}");
                        live.push((id, asked));
                    } else {
                        assert_eq!(got.status, 409, "{at}");
                    }
                }
                4 | 5 => {
                    // A renewal of a live lease, or of an ended one.
                    if let Some((id, _)) = live.get(rng.next(4) as usize) {
                        assert_eq!(rig.registry.renew(id, fence_a()).status, 200, "{at}");
                    } else if let Some(id) = ended.last() {
                        assert_eq!(rig.registry.renew(id, fence_a()).status, 404, "{at}");
                    }
                }
                6 | 7 => {
                    // A give-back: of a live lease, then of the same one again.
                    if !live.is_empty() {
                        let (id, _) = live.remove(rng.next(live.len() as u64) as usize);
                        assert_eq!(rig.registry.give_back(&id).status, 204, "{at}");
                        assert_eq!(rig.registry.give_back(&id).status, 204, "{at}");
                        ended.push(id);
                    }
                }
                8 => {
                    // A give-back of a ticket nobody was given, and of one that already ended.
                    assert_eq!(rig.registry.give_back(&ticket(&mut tickets)).status, 204);
                    if let Some(id) = ended.first() {
                        assert_eq!(rig.registry.give_back(id).status, 204);
                    }
                }
                _ => {
                    if rng.next(4) == 0 {
                        // Nothing is renewed for longer than the TTL: every lease ends by itself.
                        settle(260).await;
                        ended.extend(live.drain(..).map(|(id, _)| id));
                    } else {
                        // Time passes inside the TTL and every live lease is renewed.
                        settle(60).await;
                        for (id, _) in &live {
                            assert_eq!(rig.registry.renew(id, fence_a()).status, 200, "{at}");
                        }
                    }
                }
            }
            for (m, id) in MACHINES.iter().enumerate() {
                let want = live.iter().filter(|(_, on)| *on == m).count();
                assert_eq!(rig.service.native_turns(id), want, "{at}: {id}");
            }
            assert_eq!(rig.registry.size(), live.len(), "{at}");
        }
        // The session changes (a restarted authority): every lease and its turn end at once.
        rig.registry.set_session(Some(Session {
            epoch: "b".repeat(32),
            incarnation: 1,
        }));
        assert_eq!(
            (rig.registry.size(), turns(&rig.service)),
            (0, json!({})),
            "seed {seed}"
        );
        assert_eq!(rig.world.with_headers.load(Ordering::SeqCst), 0);
    }
}

/// sbstndalton/noevia#3298: Node's `native-machines-client` accepts any finite integer port via
/// `Number.isInteger` and `chatMachines.ready` then refuses out-of-range / negative ports with 409
/// `machineUnreachable` (or 409 BUSY if machine/model mismatched) — never 503 `machinesUnavailable`.
#[tokio::test(start_paused = true)]
async fn out_of_range_and_negative_ports_return_node_409_instead_of_503() {
    for (port, port_text) in [
        (json!(-1), "-1"),
        (json!(-8080), "-8080"),
        (json!(4_294_967_296u64), "4294967296"),
        (json!(9_007_199_254_740_991u64), "9007199254740991"),
    ] {
        let mut t = t1();
        *t.pointer_mut("/port").unwrap() = port.clone();
        *t.pointer_mut("/baseUrl").unwrap() = json!(format!("http://qa-pi.lan:{port_text}"));

        // Unit check on target_of: accepted as a valid target with an unready 409 fault.
        let parsed = target_of(&t, "smart")
            .expect("integer port must not fail with 503 machinesUnavailable")
            .expect("target must be Some");
        assert_eq!(parsed.machine, "qa-m1");
        assert_eq!(parsed.model, "qa-remote");
        assert!(parsed.place.is_none());
        let fault = parsed
            .unready
            .expect("out-of-range port carries unready 409");
        assert_eq!(fault.status, Some(409));
        assert_eq!(fault.code.as_deref(), Some("machineUnreachable"));
        let want_msg = format!(
            "Smart model\u{2019}s machine (QA Pi) is unreachable. Check that it is on and serving qa-remote on port {port_text}, or move the Smart role back to this machine in Settings \u{2192} Inference machines."
        );
        assert_eq!(fault.public.as_deref(), Some(want_msg.as_str()));

        // End-to-end latch check: matching ask -> 409 machineUnreachable; mismatched ask -> 409 BUSY.
        let rig = rig();
        rig.world.patch(&json!({ "target": t }));
        let got = rig
            .registry
            .put(
                &"c".repeat(32),
                fence_a(),
                &ask("qa-m1", "qa-remote"),
                &Cancel::new(),
            )
            .await
            .unwrap();
        assert_eq!(
            (got.status, got.code.as_deref()),
            (409, Some("machineUnreachable")),
            "port {port_text}"
        );
        assert_eq!(
            got.body.unwrap(),
            json!({ "error": want_msg, "code": "machineUnreachable" })
        );

        let mismatch = rig
            .registry
            .put(
                &"d".repeat(32),
                fence_a(),
                &ask("qa-m2", "qa-remote"),
                &Cancel::new(),
            )
            .await
            .unwrap();
        assert_eq!((mismatch.status, mismatch.code.as_deref()), (409, None));
        assert_eq!(mismatch.body.unwrap(), json!({ "error": BUSY }));
        assert_eq!((rig.registry.size(), turns(&rig.service)), (0, json!({})));
        assert!(rig.world.fetched.lock().unwrap().is_empty());
    }
}

/// sbstndalton/noevia#3298: when `NOEVIA_RUST_ADMISSION_AUTHORITY=1` is active and `bind` never
/// ran (no App passed to `machine_service::router`, or project store listener not started), the
/// not-run path logs an explicit notice instead of staying silent.
#[test]
fn unbound_not_run_path_logs_only_when_switch_is_on_and_unbound() {
    let reason = "the project store listener did not start";
    let msg = unbound_notice(reason);
    assert!(msg.contains(SWITCH), "{msg}");
    assert!(msg.contains(reason), "{msg}");
    assert!(msg.contains("Node's latch"), "{msg}");

    assert!(!note_unbound_from_env(None, reason));
    assert!(!note_unbound_from_env(Some(""), reason));
    assert!(!note_unbound_from_env(Some("0"), reason));
    assert!(note_unbound_from_env(Some("1"), reason));

    // App-based path: off -> false; on & unbound -> true; after bind -> false.
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().display().to_string();
    let app_for = |authority: Option<&str>| {
        let mut env = env_with(authority, 9);
        env.push(("UI_DATA_DIR", data_dir.clone()));
        env.push((
            "NOEVIA_START_ID",
            "0123456789abcdef0123456789abcdef".to_owned(),
        ));
        let cfg = crate::config::Config::from_lookup(|k| {
            env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone())
        })
        .unwrap();
        crate::App::new(cfg)
    };
    let off = app_for(None);
    assert!(!note_unbound(&off, reason));

    let on = app_for(Some("1"));
    assert!(note_unbound(&on, reason));
    bind(&on);
    assert!(on.config.maint.machine_side.get().is_some());
    assert!(!note_unbound(&on, reason));
}
