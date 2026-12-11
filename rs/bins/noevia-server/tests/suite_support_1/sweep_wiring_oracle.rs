//! #3245: Oracle-style test for the Rust throughput-sweep guard wiring
//! (`NOEVIA_RUST_MODEL_MANAGER=rust` + `NOEVIA_RUST_SWEEP_GUARD=rust`).
//!
//! Replays `tests/fixtures/sweep-wiring-node.v1.json` (recorded by `tests/sweep-wiring-oracle.cjs`
//! from core's REAL `server/routes/models.cjs` + `server/benchmark-sweep-guard.cjs`) through the
//! REAL Rust `noevia-server` HTTP front (`model_manager_routes` + `sweep_host` + `Maint::acquire`
//! + `Hold`):
//! - Lease take, hold while active (concurrent sweep 409), progress watch, and lease release once
//!   progress turns terminal (both via the inference gate AND via the maintenance lease authority).
//! - Immediate lease release when the model manager refuses the sweep (409, 400, 500), with no
//!   progress watch started.
//! - Lost reply from the model manager (502): lease stays held and watched until progress ends.
//! - Exact 409 / 503 status and JSON body parity against Node for every `HoldError` refusal variant
//!   (`Busy`, `Gate { status: 409 | 503 | 502 }`, `NeedsGate`, `NodeUnavailable`) — both through the
//!   live HTTP front and via `sweep_host::refusal_of` / `SweepHost::acquire`.
//! - Pre-lease guards (empty aliases, >64 aliases, load refusal) never take a lease.
//!
//! Synthetic QA data only; no live engine or production container is touched.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use super::maint_support;
use maint_support::*;
use noevia_server::model_maint::HoldError;
use noevia_server::sweep_host::{refusal_of, SweepHost, SweepIo};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const FIXTURE: &str = include_str!("../fixtures/sweep-wiring-node.v1.json");
const SWEEP_PATH: &str = "/api/model-manager/benchmark/sweep";
const HOLD_ID: &str = "0123456789abcdef0123456789abcdef";
const LEASE_ID: &str = "fedcba9876543210fedcba9876543210";
const STORE_TOKEN: &str = "synthetic-store-token-0123456789abcdef";
const LOADER_TOKEN: &str = "qa-loader-token";

fn fixture_cases() -> Vec<Value> {
    let doc: Value = serde_json::from_str(FIXTURE).expect("sweep-wiring-node.v1.json parses");
    assert_eq!(doc["version"], 1);
    doc["cases"].as_array().expect("cases array").clone()
}

fn case_by_name<'a>(cases: &'a [Value], name: &str) -> &'a Value {
    cases
        .iter()
        .find(|c| c["name"].as_str() == Some(name))
        .unwrap_or_else(|| panic!("missing oracle case {name}"))
}

fn j(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

fn targets(seen: &Mutex<Vec<Req>>) -> Vec<String> {
    seen.lock()
        .unwrap()
        .iter()
        .map(|r| format!("{} {}", r.method, r.target))
        .collect()
}

fn gate_events(seen: &Mutex<Vec<Req>>) -> Vec<String> {
    targets(seen)
        .into_iter()
        .filter(|t| t.starts_with("POST /gate/") || t.starts_with("DELETE /gate/"))
        .collect()
}

fn lease_events(seen: &Mutex<Vec<Req>>) -> Vec<String> {
    targets(seen)
        .into_iter()
        .filter(|t| {
            t.starts_with("POST /internal/model-maintenance/lease")
                || t.starts_with("DELETE /internal/model-maintenance/lease")
        })
        .collect()
}

fn assert_cache_control(headers: &str, want: Option<&str>, ctx: &str) {
    if let Some(expected) = want {
        let needle = format!("cache-control: {}", expected.to_ascii_lowercase());
        assert!(
            headers.contains(&needle),
            "{ctx}: expected header {needle:?} in:\n{headers}"
        );
    }
}

fn assert_response_matches_oracle(
    status: u16,
    headers: &str,
    body: &str,
    oracle_resp: &Value,
    ctx: &str,
) {
    let want_status = oracle_resp["status"].as_u64().unwrap() as u16;
    assert_eq!(status, want_status, "{ctx}: status mismatch (body={body})");
    assert_eq!(
        j(body),
        oracle_resp["body"],
        "{ctx}: JSON body mismatch vs Node oracle"
    );
    assert_cache_control(headers, oracle_resp["cacheControl"].as_str(), ctx);
}

#[derive(Clone, Copy)]
enum GateMode {
    Grant,
    Refuse(u16),
    NoGate,
}

#[derive(Clone, Copy)]
enum NodeLeaseMode {
    Grant,
    Busy409,
    Unavailable503,
    Dead,
}

fn scripted_router(mode: GateMode) -> Handler {
    Arc::new(
        move |req: &Req| match (req.method.as_str(), req.target.as_str()) {
            ("POST", "/gate/v1/maintenance") => match mode {
                GateMode::Grant => Answer::Reply(
                    201,
                    json!({"hold": HOLD_ID, "idle_ttl_ms": 600_000}).to_string(),
                ),
                GateMode::Refuse(code) => {
                    Answer::Reply(code, json!({"error": "qa gate refused"}).to_string())
                }
                GateMode::NoGate => Answer::Reply(404, r#"{"error":"not found"}"#.into()),
            },
            ("DELETE", t) if t.starts_with("/gate/v1/") => Answer::Reply(204, String::new()),
            ("GET", "/models") | ("GET", "/v1/models") => Answer::Reply(
                200,
                json!({"data": [{"id": "qa-chat", "status": {"value": "unloaded"}}]}).to_string(),
            ),
            _ => Answer::Reply(404, "{}".into()),
        },
    )
}

fn scripted_node(lease_mode: NodeLeaseMode) -> Handler {
    Arc::new(move |req: &Req| {
        match (req.method.as_str(), req.target.as_str()) {
            ("POST", "/internal/auto-roles/invalidate") => Answer::Reply(200, "{}".into()),
            ("POST", "/internal/model-manager-scan/clear") => {
                Answer::Reply(200, r#"{"cleared":true}"#.into())
            }
            ("POST", "/internal/model-maintenance/load-refusal")
                if req.body.contains("qa-big") =>
            {
                Answer::Reply(
                    200,
                    json!({"refusal": {"error": "qa: does not fit", "code": "over_budget", "needGib": 20}})
                        .to_string(),
                )
            }
            ("POST", "/internal/model-maintenance/load-refusal") => {
                Answer::Reply(200, r#"{"refusal":null}"#.into())
            }
            ("POST", "/internal/model-maintenance/lease") => match lease_mode {
                NodeLeaseMode::Grant => Answer::Reply(
                    201,
                    json!({
                        "lease": LEASE_ID,
                        "ttlMs": 180_000,
                        "renewMs": 10_000,
                        "hardMs": 3_600_000,
                        "generation": 1
                    })
                    .to_string(),
                ),
                NodeLeaseMode::Busy409 => Answer::Reply(
                    409,
                    json!({"error": "maintenance held", "code": "maintenance_held"}).to_string(),
                ),
                NodeLeaseMode::Unavailable503 => {
                    Answer::Reply(503, json!({"error": "unavailable"}).to_string())
                }
                NodeLeaseMode::Dead => Answer::Drop,
            },
            ("DELETE", t) if t.starts_with("/internal/model-maintenance/lease") => {
                Answer::Reply(204, String::new())
            }
            _ => Answer::Reply(202, r#"{"relayed":true}"#.into()),
        }
    })
}

fn scripted_loader(answers: Vec<(&'static str, Answer)>) -> Handler {
    let queue = Arc::new(Mutex::new(VecDeque::from(answers)));
    Arc::new(move |req: &Req| {
        let key = format!("{} {}", req.method, req.target);
        let mut q = queue.lock().unwrap();
        match q.iter().position(|(k, _)| *k == key) {
            Some(i) => q.remove(i).unwrap().1,
            None => Answer::Reply(200, r#"{"ok":true}"#.into()),
        }
    })
}

struct OracleRig {
    addr: std::net::SocketAddr,
    _stop: tokio::sync::oneshot::Sender<()>,
    _dir: tempfile::TempDir,
    node: Arc<Mutex<Vec<Req>>>,
    engine: Arc<Mutex<Vec<Req>>>,
    loader: Arc<Mutex<Vec<Req>>>,
}

async fn start_rig(
    gate_mode: GateMode,
    lease_mode: NodeLeaseMode,
    loader_answers: Vec<(&'static str, Answer)>,
) -> OracleRig {
    let d = tempfile::tempdir().unwrap();
    let _db = seed_database(d.path());
    let ini = d.path().join("models.ini");
    std::fs::write(
        &ini,
        "[*]\nctx-size = 4096\n\n[qa-chat]\nmodel = /models/qa-chat.gguf\n",
    )
    .unwrap();
    let models = d.path().join("models");
    std::fs::create_dir_all(&models).unwrap();

    let (node_url, node_seen) = match lease_mode {
        NodeLeaseMode::Dead => (
            "http://127.0.0.1:9".to_string(),
            Arc::new(Mutex::new(Vec::new())),
        ),
        _ => {
            let (p, s) = engine(scripted_node(lease_mode)).await;
            (format!("http://127.0.0.1:{p}"), s)
        }
    };
    let (engine_port, engine_seen) = engine(scripted_router(gate_mode)).await;
    let (loader_port, loader_seen) = engine(scripted_loader(loader_answers)).await;

    let mut env = vec![
        ("NOEVIA_LEGACY_UPSTREAM".into(), node_url),
        ("NOEVIA_PROJECT_STORE_TOKEN".into(), STORE_TOKEN.into()),
        ("MODEL_MANAGER_KIND".into(), "llamacpp".into()),
        (
            "MODEL_MANAGER_BASE_URL".into(),
            format!("http://127.0.0.1:{engine_port}/v1"),
        ),
        ("LLAMACPP_PRESET_PATH".into(), ini.display().to_string()),
        ("LLAMACPP_MODELS_PATH".into(), models.display().to_string()),
        (
            "INFERENCE_GATE_ADMIN_TOKEN".into(),
            "synthetic-admin-token".into(),
        ),
        (
            "MODEL_LOADER_URL".into(),
            format!("http://127.0.0.1:{loader_port}/"),
        ),
        ("MODEL_LOADER_TOKEN".into(), LOADER_TOKEN.into()),
        ("NOEVIA_RUST_MODEL_MANAGER".into(), "rust".into()),
        ("NOEVIA_RUST_SWEEP_GUARD".into(), "rust".into()),
    ];
    if matches!(lease_mode, NodeLeaseMode::Dead) {
        // With Node stopped, run load_refusal natively so the request reaches sweep_hold -> 503.
        env.push(("NOEVIA_RUST_LOAD_REFUSAL".into(), "rust".into()));
        env.push(("NOEVIA_RUST_INFERENCE_BUDGET".into(), "1".into()));
    }
    let (addr, stop) = start(d.path(), &env).await;
    OracleRig {
        addr,
        _stop: stop,
        _dir: d,
        node: node_seen,
        engine: engine_seen,
        loader: loader_seen,
    }
}

async fn wait_for_target(seen: &Mutex<Vec<Req>>, target: &str) -> bool {
    for _ in 0..200 {
        if targets(seen).iter().any(|t| t == target) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

/// Direct `sweep_host::refusal_of` + `SweepHost::acquire` parity against EVERY recorded refusal
/// case in `sweep-wiring-node.v1.json`.
#[tokio::test]
async fn refusal_of_and_sweep_host_acquire_match_node_oracle_409_503_mapping() {
    struct RejectIo(HoldError);
    impl SweepIo for RejectIo {
        type Held = ();
        type Bar = ();
        fn progress(
            &self,
        ) -> futures_util::future::BoxFuture<'static, model_manager_proxy::sweep_guard::Answer>
        {
            Box::pin(async { model_manager_proxy::sweep_guard::Answer::Threw })
        }
        fn hold(
            &self,
            _recovery: bool,
        ) -> futures_util::future::BoxFuture<
            'static,
            Result<(), model_manager_proxy::sweep_guard::Refusal>,
        > {
            let r = refusal_of(&self.0);
            Box::pin(async move { Err(r) })
        }
        fn lost(&self, _held: &()) -> bool {
            false
        }
        fn on_lost(&self, _held: &()) -> Option<futures_util::future::BoxFuture<'static, ()>> {
            None
        }
        fn release(&self, _held: ()) -> futures_util::future::BoxFuture<'static, ()> {
            Box::pin(async {})
        }
        fn barrier(&self) {}
        fn lift(&self, _bar: ()) {}
        fn log(&self, _line: &str) {}
    }

    let cases = fixture_cases();
    let mut checked = 0;
    for case in &cases {
        if case["kind"].as_str() != Some("hold_refusal") {
            continue;
        }
        let name = case["name"].as_str().unwrap();
        let hold_err = match case["rustVariant"].as_str().unwrap() {
            "Busy" => HoldError::Busy,
            "Gate409" => HoldError::Gate {
                status: 409,
                message: "gate busy".into(),
            },
            "Gate503" => HoldError::Gate {
                status: 503,
                message: "gate 503".into(),
            },
            "Gate502" => HoldError::Gate {
                status: 502,
                message: "gate 502".into(),
            },
            "NeedsGate" => HoldError::NeedsGate,
            "NodeUnavailable" => HoldError::NodeUnavailable,
            other => panic!("unexpected rustVariant {other}"),
        };
        let host = SweepHost::new(RejectIo(hold_err), Default::default());
        let failure = host.acquire().await.expect_err(name);
        let want_resp = &case["response"];
        let want_status = want_resp["status"].as_u64().unwrap() as u16;
        assert_eq!(failure.status, want_status, "{name}: failure status");
        assert_eq!(
            failure.public_message,
            want_resp["body"]["error"].as_str().unwrap(),
            "{name}: failure error text"
        );
        if want_status == 503 {
            assert_eq!(
                failure.code,
                Some(want_resp["body"]["code"].as_str().unwrap()),
                "{name}: 503 code"
            );
            assert!(failure.unavailable, "{name}: unavailable flag");
        } else {
            assert_eq!(failure.code, None, "{name}: 409 has no code");
            assert!(!failure.unavailable, "{name}: 409 not unavailable");
        }
        checked += 1;
    }
    assert_eq!(
        checked, 6,
        "all 6 HoldError refusal variants must be checked"
    );
}

/// Live Rust HTTP wiring parity for all synchronous cases: loader refusals (409/400/500),
/// hold refusals (409 busy/gate-409/gate-503/gate-502, 503 authority unavailable), and pre-lease
/// guards (empty aliases, >64 aliases, load refusal).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_wiring_refusals_and_pre_lease_guards_match_node_oracle() {
    let cases = fixture_cases();
    let sweep_body = br#"{"aliases":["qa-chat"]}"#;

    // 1. Loader refusals (409, 400, 500): lease taken then released immediately, no watch.
    for case in cases
        .iter()
        .filter(|c| c["kind"].as_str() == Some("loader_refused"))
    {
        let name = case["name"].as_str().unwrap();
        let status_code = case["loaderStatus"].as_u64().unwrap() as u16;
        let body_str = case["loaderBody"].to_string();

        // Test via inference gate AND via Node maintenance lease authority!
        for via_gate in [true, false] {
            let rig = start_rig(
                if via_gate {
                    GateMode::Grant
                } else {
                    GateMode::NoGate
                },
                NodeLeaseMode::Grant,
                vec![(
                    "POST /api/v1/benchmark/sweep",
                    Answer::Reply(status_code, body_str.clone()),
                )],
            )
            .await;
            let ctx = format!("{name} (via_gate={via_gate})");
            let (status, headers, body) =
                call(rig.addr, "POST", SWEEP_PATH, Some(ADMIN), sweep_body).await;
            assert_response_matches_oracle(status, &headers, &body, &case["response"], &ctx);
            let want_loader: Vec<String> = case["loaderCalls"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect();
            assert_eq!(targets(&rig.loader), want_loader, "{ctx}: loader calls");
            if via_gate {
                assert_eq!(
                    gate_events(&rig.engine),
                    vec![
                        "POST /gate/v1/maintenance".to_string(),
                        format!("DELETE /gate/v1/maintenance/{HOLD_ID}"),
                    ],
                    "{ctx}: gate hold must be taken and released immediately"
                );
            } else {
                assert_eq!(
                    lease_events(&rig.node),
                    vec![
                        "POST /internal/model-maintenance/lease".to_string(),
                        format!("DELETE /internal/model-maintenance/lease/{LEASE_ID}"),
                    ],
                    "{ctx}: lease must be taken and released immediately"
                );
            }
        }
    }

    // 2. HTTP hold refusals: gate 409, gate 503, gate 502, Node lease busy 409, Node lease 503, Node dead 503.
    let http_refusals: &[(&str, GateMode, NodeLeaseMode)] = &[
        (
            "hold_refused_gate_409",
            GateMode::Refuse(409),
            NodeLeaseMode::Grant,
        ),
        (
            "hold_refused_gate_503_maps_to_409",
            GateMode::Refuse(503),
            NodeLeaseMode::Grant,
        ),
        (
            "hold_refused_gate_502_maps_to_409",
            GateMode::Refuse(502),
            NodeLeaseMode::Grant,
        ),
        (
            "hold_refused_busy_authority_409",
            GateMode::NoGate,
            NodeLeaseMode::Busy409,
        ),
        (
            "hold_refused_authority_unavailable_503",
            GateMode::NoGate,
            NodeLeaseMode::Unavailable503,
        ),
        (
            "hold_refused_authority_unavailable_503",
            GateMode::NoGate,
            NodeLeaseMode::Dead,
        ),
    ];
    for &(name, gate_mode, lease_mode) in http_refusals {
        let case = case_by_name(&cases, name);
        let rig = start_rig(
            gate_mode,
            lease_mode,
            vec![(
                "POST /api/v1/benchmark/sweep",
                Answer::Reply(202, r#"{"started":true}"#.into()),
            )],
        )
        .await;
        let (status, headers, body) =
            call(rig.addr, "POST", SWEEP_PATH, Some(ADMIN), sweep_body).await;
        assert_response_matches_oracle(status, &headers, &body, &case["response"], name);
        assert!(
            targets(&rig.loader).is_empty(),
            "{name}: loader must NOT be called when lease acquisition is refused"
        );
    }

    // 3. Pre-lease guards: empty aliases, >64 aliases, loadRefusal — none may take a lease.
    for case in cases
        .iter()
        .filter(|c| c["kind"].as_str() == Some("pre_lease"))
    {
        let name = case["name"].as_str().unwrap();
        let payload = case["payload"].to_string();
        let rig = start_rig(
            GateMode::Grant,
            NodeLeaseMode::Grant,
            vec![(
                "POST /api/v1/benchmark/sweep",
                Answer::Reply(200, r#"{"empty":true}"#.into()),
            )],
        )
        .await;
        let (status, headers, body) = call(
            rig.addr,
            "POST",
            SWEEP_PATH,
            Some(ADMIN),
            payload.as_bytes(),
        )
        .await;
        assert_response_matches_oracle(status, &headers, &body, &case["response"], name);
        assert!(
            gate_events(&rig.engine).is_empty(),
            "{name}: gate must NOT be touched"
        );
        assert!(
            lease_events(&rig.node).is_empty(),
            "{name}: lease must NOT be touched"
        );
        let want_loader: Vec<String> = case["loaderCalls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(targets(&rig.loader), want_loader, "{name}: loader calls");
    }
}

/// Live Rust HTTP wiring parity for the two watch lifecycles (accepted 202 and lost-reply 502),
/// run concurrently so the two 5 s progress polls finish in ~10 s wall time.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_wiring_watch_lifecycles_match_node_oracle() {
    let cases = fixture_cases();
    let accepted = case_by_name(&cases, "accepted_sweep_holds_until_progress_ends").clone();
    let lost = case_by_name(&cases, "lost_reply_502_keeps_lease_until_progress_ends").clone();

    let running = r#"{"job":{"active":true,"unit":"models","total":1}}"#;
    let over = r#"{"job":{"active":false,"unit":"models","total":1}}"#;
    let sweep_body = br#"{"aliases":["qa-chat"]}"#;

    let fut_accepted = async move {
        // Test watch lifecycle via Node maintenance lease authority (NoGate + NodeLeaseMode::Grant).
        let rig = start_rig(
            GateMode::NoGate,
            NodeLeaseMode::Grant,
            vec![
                (
                    "POST /api/v1/benchmark/sweep",
                    Answer::Reply(202, r#"{"started":true}"#.into()),
                ),
                (
                    "GET /api/v1/benchmark/progress",
                    Answer::Reply(200, running.into()),
                ),
                (
                    "GET /api/v1/benchmark/progress",
                    Answer::Reply(200, over.into()),
                ),
            ],
        )
        .await;

        let (s1, h1, b1) = call(rig.addr, "POST", SWEEP_PATH, Some(ADMIN), sweep_body).await;
        assert_response_matches_oracle(s1, &h1, &b1, &accepted["first"], "accepted:first");
        assert_eq!(
            lease_events(&rig.node),
            vec!["POST /internal/model-maintenance/lease".to_string()],
            "accepted: lease taken and still held"
        );

        // Concurrent sweep while held must match Node oracle's 409 exactly.
        let (s2, h2, b2) = call(rig.addr, "POST", SWEEP_PATH, Some(ADMIN), sweep_body).await;
        assert_response_matches_oracle(
            s2,
            &h2,
            &b2,
            &accepted["secondWhileHeld"],
            "accepted:secondWhileHeld",
        );

        let release_target = format!("DELETE /internal/model-maintenance/lease/{LEASE_ID}");
        assert!(wait_for_target(&rig.loader, "GET /api/v1/benchmark/progress").await);
        assert!(
            !targets(&rig.node).contains(&release_target),
            "accepted: lease must stay held after active progress poll"
        );
        assert!(
            wait_for_target(&rig.node, &release_target).await,
            "accepted: lease must release once progress turns inactive: {:?}",
            lease_events(&rig.node)
        );
        let want_loader: Vec<String> = accepted["loaderCalls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(targets(&rig.loader), want_loader, "accepted: loader calls");
    };

    let fut_lost = async move {
        // Lost reply (connection dropped -> 502): lease stays held and watched via inference gate.
        let rig = start_rig(
            GateMode::Grant,
            NodeLeaseMode::Grant,
            vec![
                ("POST /api/v1/benchmark/sweep", Answer::Drop),
                (
                    "GET /api/v1/benchmark/progress",
                    Answer::Reply(200, running.into()),
                ),
                (
                    "GET /api/v1/benchmark/progress",
                    Answer::Reply(200, over.into()),
                ),
            ],
        )
        .await;

        let (status, headers, body) =
            call(rig.addr, "POST", SWEEP_PATH, Some(ADMIN), sweep_body).await;
        assert_response_matches_oracle(status, &headers, &body, &lost["response"], "lost_reply");
        let release_target = format!("DELETE /gate/v1/maintenance/{HOLD_ID}");
        assert_eq!(
            gate_events(&rig.engine),
            vec!["POST /gate/v1/maintenance".to_string()],
            "lost_reply: hold must NOT be released immediately on 502"
        );
        assert!(wait_for_target(&rig.loader, "GET /api/v1/benchmark/progress").await);
        assert!(
            !targets(&rig.engine).contains(&release_target),
            "lost_reply: hold must stay held while progress is active"
        );
        assert!(
            wait_for_target(&rig.engine, &release_target).await,
            "lost_reply: hold must release once progress turns inactive: {:?}",
            gate_events(&rig.engine)
        );
        let want_loader: Vec<String> = lost["loaderCalls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            targets(&rig.loader),
            want_loader,
            "lost_reply: loader calls"
        );
    };

    tokio::join!(fut_accepted, fut_lost);
}
