//! The auto-roles snapshot state built by the front (src/auto_roles_state.rs, `NOEVIA_RUST_AUTO_ROLES_STATE`):
//! - every case of tests/fixtures/auto-roles-state-cases.json against core's own `autoRolesState` over
//!   core's own `createChatMachines` (tests/auto-roles-state-oracle.cjs, run with `node` when
//!   `NOEVIA_CORE_CHECKOUT` names a core checkout; `AUTO_ROLES_STATE_ORACLE_REQUIRED=1` makes a skip fail),
//!   byte for byte as core would publish it;
//! - expected answers read off core's code for the cases that decide behaviour (so the replay is not the only
//!   proof);
//! - the state read through the reader of core's file gives what core's file would give;
//! - through the real front with the switch on: the catalogue from the front's installed list, the roles on
//!   machines from the registry row, no demand marker, no snapshot needed; and with it off, today's read.
//!
//! Synthetic accounts, machines and model names only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
#[path = "mcp_support/mod.rs"]
mod support;

use js_json::{wtf16, JValue};
use noevia_server::auto_roles_routes;
use noevia_server::auto_roles_state::{self, Answer, Unavailable};
use serde_json::Value;
use support::*;

const CASES: &str = include_str!("fixtures/auto-roles-state-cases.json");
const CORE_REF: &str = include_str!("fixtures/auto-roles-state-oracle.core-ref");

struct Case {
    name: String,
    catalogue: Option<Vec<JValue>>,
    targets: Value,
}

fn cases() -> Vec<Case> {
    let doc: Value = serde_json::from_str(CASES).unwrap();
    doc["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let catalogue = match &c["catalogue"] {
                Value::Null => None,
                rows => {
                    let text = serde_json::to_string(rows).unwrap();
                    match wtf16::parse(&text).unwrap() {
                        JValue::Arr(rows) => Some(rows),
                        other => panic!("catalogue of {:?} is {other:?}", c["name"]),
                    }
                }
            };
            Case {
                name: c["name"].as_str().unwrap().to_owned(),
                catalogue,
                targets: c["targets"].clone(),
            }
        })
        .collect()
}

/// The registry as the case scripts it (the oracle's `machinesFor`).
fn answer(targets: &Value, role: &str) -> Answer {
    match targets.get(role) {
        None => Answer::Target(Value::Null),
        Some(a) => match a.get("throw") {
            Some(code) => Answer::Refused(code.as_str().unwrap_or_default().to_owned()),
            None => Answer::Target(a["target"].clone()),
        },
    }
}

fn run(c: &Case) -> Result<JValue, Unavailable> {
    let targets = c.targets.clone();
    auto_roles_state::state(c.catalogue.as_deref(), &move |role| answer(&targets, role))
}

fn text(c: &Case) -> Result<String, Unavailable> {
    run(c).map(|s| wtf16::stringify(&s).unwrap())
}

fn case(name: &str) -> Case {
    cases()
        .into_iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no case {name:?}"))
}

const EMPTY: &str = r#"{"catalogue":null,"machineRoles":[],"machineModels":[]}"#;

#[test]
fn the_switch_is_exactly_one_or_shadow() {
    use auto_roles_state::{mode_of, Mode};
    assert_eq!(mode_of(Some("1")), Mode::On);
    assert_eq!(mode_of(Some("shadow")), Mode::Shadow);
    for off in [
        None,
        Some(""),
        Some("0"),
        Some("true"),
        Some(" 1"),
        Some("1 "),
        Some("on"),
        Some("Shadow"),
        Some("shadow "),
    ] {
        assert_eq!(mode_of(off), Mode::Off, "{off:?}");
    }
    assert_eq!(auto_roles_state::SWITCH, "NOEVIA_RUST_AUTO_ROLES_STATE");
    assert_eq!(
        auto_roles_state::CHAT_ROLES,
        ["fast", "smart", "code", "creative", "vision"]
    );
}

#[test]
fn cores_answers_for_the_cases_that_decide_behaviour() {
    let want = [
        ("nothing anywhere", EMPTY),
        (
            "empty catalogue",
            r#"{"catalogue":[],"machineRoles":[],"machineModels":[]}"#,
        ),
        (
            "catalogue rows kept in order",
            r#"{"catalogue":[{"name":"alpha","missingFile":false},{"name":"beta","missingFile":false},{"name":"ghost","missingFile":true}],"machineRoles":[],"machineModels":[]}"#,
        ),
        (
            "missingFile truthiness",
            r#"{"catalogue":[{"name":"a","missingFile":true},{"name":"b","missingFile":false},{"name":"c","missingFile":false},{"name":"d","missingFile":true},{"name":"e","missingFile":false},{"name":"f","missingFile":true},{"name":"g","missingFile":true}],"machineRoles":[],"machineModels":[]}"#,
        ),
        (
            "rows without a string name are left out",
            r#"{"catalogue":[{"name":"","missingFile":false},{"name":"kept","missingFile":false}],"machineRoles":[],"machineModels":[]}"#,
        ),
        (
            "two roles share one machine and model",
            r#"{"catalogue":[{"name":"alpha","missingFile":false}],"machineRoles":["fast","smart"],"machineModels":[{"model":"qa-shared","machine":{"id":"m1","name":"Rock"},"roles":["fast","smart"]}]}"#,
        ),
        (
            "same model on two machines is two rows",
            r#"{"catalogue":[],"machineRoles":["fast","code","vision"],"machineModels":[{"model":"qa-same","machine":{"id":"m1","name":"Rock"},"roles":["fast","vision"]},{"model":"qa-same","machine":{"id":"m2","name":"Pi"},"roles":["code"]}]}"#,
        ),
        (
            "every role remote, roles in CHAT_ROLES order",
            r#"{"catalogue":null,"machineRoles":["fast","smart","code","creative","vision"],"machineModels":[{"model":"qa-f","machine":{"id":"m2","name":"C"},"roles":["fast"]},{"model":"qa-k","machine":{"id":"m1","name":"K"},"roles":["smart","code"]},{"model":"qa-c","machine":{"id":"m2","name":"C"},"roles":["creative"]},{"model":"qa-v","machine":{"id":"m3","name":"V"},"roles":["vision"]}]}"#,
        ),
        (
            "a machine model the catalogue lists is left out",
            r#"{"catalogue":[{"name":"qa-listed","missingFile":false},{"name":"beta","missingFile":false}],"machineRoles":["fast","smart"],"machineModels":[{"model":"qa-not-listed","machine":{"id":"m1","name":"Rock"},"roles":["smart"]}]}"#,
        ),
        (
            "a missing-file row still hides the machine model (#1855 uses every row)",
            r#"{"catalogue":[{"name":"qa-gone","missingFile":true}],"machineRoles":["smart"],"machineModels":[]}"#,
        ),
        (
            "a row with a non-string name does not hide anything but is not in the catalogue",
            r#"{"catalogue":[{"name":"beta","missingFile":false}],"machineRoles":["smart"],"machineModels":[{"model":"7","machine":{"id":"m1","name":"Rock"},"roles":["smart"]}]}"#,
        ),
        (
            "falsy targets run here",
            r#"{"catalogue":[],"machineRoles":["vision"],"machineModels":[{"model":"qa-v","machine":{"id":"m1","name":"Rock"},"roles":["vision"]}]}"#,
        ),
        (
            "another refusal code: no machine roles, no machine models",
            r#"{"catalogue":[{"name":"alpha","missingFile":false}],"machineRoles":[],"machineModels":[]}"#,
        ),
        (
            "an error without a code: no machine roles",
            r#"{"catalogue":[],"machineRoles":[],"machineModels":[]}"#,
        ),
        (
            "a target without a machine: roles kept, machine models empty",
            r#"{"catalogue":[],"machineRoles":["fast","smart"],"machineModels":[]}"#,
        ),
        (
            "targets without a model group on undefined",
            r#"{"catalogue":[],"machineRoles":["fast","smart"],"machineModels":[{"machine":{"id":"m1","name":"Rock"},"roles":["fast","smart"]}]}"#,
        ),
        (
            "a model-less target is hidden by a name-less catalogue row (Set has undefined)",
            r#"{"catalogue":[{"name":"alpha","missingFile":false}],"machineRoles":["fast"],"machineModels":[]}"#,
        ),
        (
            "numeric models and ids compare strictly",
            r#"{"catalogue":[],"machineRoles":["fast","smart","code","creative"],"machineModels":[{"model":5,"machine":{"id":1,"name":"One"},"roles":["fast","code"]},{"model":5,"machine":{"id":"1","name":"One"},"roles":["smart"]},{"model":"5","machine":{"id":1,"name":"One"},"roles":["creative"]}]}"#,
        ),
        (
            "object models never group",
            r#"{"catalogue":[],"machineRoles":["fast","smart"],"machineModels":[{"model":{"x":1},"machine":{"id":"m1","name":"Rock"},"roles":["fast"]},{"model":{"x":1},"machine":{"id":"m1","name":"Rock"},"roles":["smart"]}]}"#,
        ),
        (
            "machine name of the first role names the row",
            r#"{"catalogue":[],"machineRoles":["fast","smart"],"machineModels":[{"model":"qa-a","machine":{"id":"m1","name":"First"},"roles":["fast","smart"]}]}"#,
        ),
        (
            "machine extra fields are dropped",
            r#"{"catalogue":[],"machineRoles":["fast"],"machineModels":[{"model":"qa-a","machine":{"id":"m1","name":"Rock"},"roles":["fast"]}]}"#,
        ),
        (
            "unknown roles in the targets are never asked",
            r#"{"catalogue":[],"machineRoles":[],"machineModels":[]}"#,
        ),
    ];
    for (name, expected) in want {
        assert_eq!(text(&case(name)).as_deref(), Ok(expected), "{name}");
    }
    for name in [
        "registry unavailable fails the build",
        "registry unavailable on a later role fails the build",
    ] {
        assert_eq!(text(&case(name)), Err(Unavailable), "{name}");
    }
}

/// What core's file with this state says, read by the route's own reader.
fn through_cores_file(state: &JValue) -> Option<auto_roles_routes::Published> {
    let dir = tempfile::tempdir().unwrap();
    let now = noevia_server::identity::now_ms();
    let JValue::Obj(items) = state else {
        panic!("state is not an object")
    };
    let mut envelope = vec![
        ("version".to_owned(), JValue::Num(1.0)),
        ("kind".to_owned(), JValue::from("auto-roles")),
        ("writtenAt".to_owned(), JValue::Num(now as f64)),
        ("everyMs".to_owned(), JValue::Num(15000.0)),
    ];
    envelope.extend(items.iter().cloned());
    std::fs::write(
        dir.path().join(auto_roles_routes::SNAPSHOT_FILE),
        wtf16::stringify(&JValue::Obj(envelope)).unwrap(),
    )
    .unwrap();
    auto_roles_routes::published_checked(dir.path(), now)
}

#[test]
fn the_built_state_reads_as_cores_file_with_it_reads() {
    let mut read = 0;
    for c in cases() {
        let Ok(state) = run(&c) else { continue };
        let direct = auto_roles_routes::from_state(&state);
        assert!(direct.is_some(), "{}: the state must be readable", c.name);
        assert_eq!(direct, through_cores_file(&state), "{}", c.name);
        read += 1;
    }
    assert_eq!(read, 30, "every case but the two unavailable ones");
}

#[test]
fn what_the_route_answers_from_a_built_state() {
    // A role on a machine is not checked against this catalogue; a role whose model has no file is missing.
    let c = Case {
        name: "route".into(),
        catalogue: Some(vec![
            wtf16::parse(r#"{"name":"alpha"}"#).unwrap(),
            wtf16::parse(r#"{"name":"ghost","missingFile":true}"#).unwrap(),
        ]),
        targets: serde_json::json!({"smart":{"target":{"machine":{"id":"m1","name":"Rock"},"model":"qa-remote"}}}),
    };
    let published = auto_roles_routes::from_state(&run(&c).unwrap()).unwrap();
    let roles = wtf16::parse(r#"{"fast":"alpha","smart":"qa-remote","vision":"ghost"}"#).unwrap();
    assert_eq!(
        auto_roles_routes::answer(roles, &published),
        r#"{"configured":true,"roles":{"fast":"alpha","smart":"qa-remote","vision":"ghost"},"missing":[{"role":"vision","model":"ghost"}],"machineModels":[{"model":"qa-remote","machine":{"id":"m1","name":"Rock"},"roles":["smart"]}]}"#
    );
}

#[test]
fn the_shadow_names_the_fields_that_differ_and_nothing_else() {
    use auto_roles_routes::Published;
    use auto_roles_state::{differences, shadow_line};
    let core = Published {
        catalogue: Some(vec!["qa-alpha".into()]),
        machine_roles: vec!["smart".into()],
        machine_models: vec![wtf16::parse(
            r#"{"model":"qa-remote","machine":{"id":"m1","name":"Rock"},"roles":["smart"]}"#,
        )
        .unwrap()],
    };
    assert!(differences(&core, &core).is_empty());
    assert_eq!(shadow_line(Some(&core), Some(&core)), None);
    // Core's file unusable or stale: nothing to compare.
    assert_eq!(shadow_line(Some(&core), None), None);
    assert_eq!(shadow_line(None, None), None);
    assert_eq!(
        shadow_line(None, Some(&core)).as_deref(),
        Some("auto-roles state shadow: unavailable here, core's file usable")
    );
    let mut native = core.clone();
    native.catalogue = None;
    native.machine_models.clear();
    assert_eq!(differences(&native, &core), ["catalogue", "machineModels"]);
    let line = shadow_line(Some(&native), Some(&core)).unwrap();
    assert_eq!(
        line,
        "auto-roles state shadow: differs in catalogue, machineModels"
    );
    // Field names only: no model or machine name reaches the log.
    for private in ["qa-alpha", "qa-remote", "Rock", "m1"] {
        assert!(!line.contains(private), "{line}");
    }
    let mut native = core.clone();
    native.machine_roles = vec!["fast".into(), "smart".into()];
    assert_eq!(differences(&native, &core), ["machineRoles"]);
}

#[test]
fn cores_own_build_gives_the_same_state_for_every_case() {
    let required = std::env::var("AUTO_ROLES_STATE_ORACLE_REQUIRED").is_ok_and(|v| v == "1");
    let skip = |why: &str| {
        assert!(!required, "AUTO_ROLES_STATE_ORACLE_REQUIRED=1 but {why}");
        eprintln!("skipped: {why}");
    };
    let Some(core) = std::env::var_os("NOEVIA_CORE_CHECKOUT") else {
        return skip("NOEVIA_CORE_CHECKOUT is not set");
    };
    let core = std::path::PathBuf::from(core);
    if !core.join("server/rust-auto-roles.cjs").is_file() {
        return skip("the core checkout has no server/rust-auto-roles.cjs");
    }
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let out = match std::process::Command::new("node")
        .arg(here.join("auto-roles-state-oracle.cjs"))
        .arg(&core)
        .arg(here.join("fixtures/auto-roles-state-cases.json"))
        .output()
    {
        Ok(out) => out,
        Err(e) => return skip(&format!("node could not be run: {e}")),
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let results = doc["results"].as_array().unwrap();
    let all = cases();
    assert_eq!(results.len(), all.len());
    for (c, node) in all.iter().zip(results) {
        assert_eq!(node["name"], c.name.as_str());
        match (text(c), node.get("state"), node.get("threw")) {
            (Ok(mine), Some(Value::String(theirs)), None) => {
                assert_eq!(&mine, theirs, "{}", c.name)
            }
            (Err(Unavailable), None, Some(code)) => {
                assert_eq!(code, "machinesUnavailable", "{}", c.name)
            }
            (mine, state, threw) => panic!(
                "{}: front {mine:?}, core state {state:?} threw {threw:?}",
                c.name
            ),
        }
    }
    eprintln!(
        "{} cases equal to core {} (pinned ref {})",
        results.len(),
        doc["core"].as_str().unwrap_or_default(),
        CORE_REF.trim()
    );
}

// ── Through the real front ───────────────────────────────────────────────────────────────────────

const MACHINES: &str = r#"{"version":1,"machines":[{"id":"m1","name":"Rock","address":"http://rock.lan"}],"assignments":{"chatSmart":{"machine":"m1","port":8080,"model":"qa-remote-smart"},"chatFast":{"machine":"gone","port":1,"model":"qa-x"}}}"#;
const ROLES: &str = r#"{"fast":"qa-alpha","smart":"qa-remote-smart","vision":"qa-ghost"}"#;
const CHILD: &str = "AUTO_ROLES_STATE_CHILD";

/// A seeded data directory, the engine's listing (qa-alpha with its file, qa-ghost without) and core's
/// facts bridge, and the front over them with `extra`.
async fn rig(extra: &[(&str, String)]) -> (tempfile::TempDir, Front, Upstream, Upstream) {
    let dir = tempfile::tempdir().unwrap();
    let db = seed(dir.path());
    db.execute(
        "INSERT INTO settings(key,value) VALUES('inference:machines',?1)",
        [MACHINES],
    )
    .unwrap();
    std::fs::write(
        dir.path().join("users").join(A).join("auto-roles.json"),
        ROLES,
    )
    .unwrap();
    let engine = upstream().await;
    engine.set(|request| {
        if request.path == "/models" {
            reply("200 OK", r#"{"data":[{"id":"qa-alpha","source":"preset","status":{"value":"unloaded"}},{"id":"qa-ghost","source":"preset","status":{"value":"unloaded"}}]}"#)
        } else {
            reply("404 Not Found", "{}")
        }
    });
    let facts = upstream().await;
    facts.set(|request| {
        if request.path == "/internal/models/facts"
            && request.header("x-noevia-store-token").as_deref() == Some(STORE_TOKEN)
            && j(&request.body)["want"] == "installed"
        {
            reply("200 OK", r#"{"sidecarNames":[],"sidecarLoaded":[],"scan":[{"modelId":"qa-alpha","sections":["qa-alpha"],"bytes":1}]}"#)
        } else {
            reply("404 Not Found", "{}")
        }
    });
    let mut env = vec![
        ("MODEL_MANAGER_KIND", "llamacpp".to_owned()),
        ("MODEL_MANAGER_BASE_URL", engine.base()),
        ("NOEVIA_LEGACY_UPSTREAM", facts.base()),
        ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.to_owned()),
    ];
    env.extend(extra.iter().map(|(k, v)| (*k, v.clone())));
    let front = front_env(dir.path(), true, &env).await;
    (dir, front, engine, facts)
}

/// Runs in a child process with the switch set (it is read once per process).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn child_switch_on_builds_the_state_here() {
    if std::env::var_os(CHILD).is_none() {
        return; // only as the child of the next test
    }
    assert!(auto_roles_state::enabled());
    let (dir, front, _engine, facts) = rig(&[]).await;
    let (status, body) = get(front.addr, auto_roles_routes::PATH, ADMIN).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        serde_json::json!({
            "configured": true,
            "roles": {"fast":"qa-alpha","smart":"qa-remote-smart","vision":"qa-ghost"},
            "missing": [{"role":"vision","model":"qa-ghost"}],
            "machineModels": [{"model":"qa-remote-smart","machine":{"id":"m1","name":"Rock"},"roles":["smart"]}],
        })
    );
    // Node was not asked to publish, and no snapshot was needed.
    assert!(!dir
        .path()
        .join(noevia_server::snapshot::DEMAND_FILE)
        .exists());
    assert!(!dir.path().join(auto_roles_routes::SNAPSHOT_FILE).exists());
    assert!(facts.count("/internal/models/facts") >= 1);
    // A registry change shows at the next read (no cache).
    let db = server_store::rusqlite::Connection::open(dir.path().join("cowork.db")).unwrap();
    db.execute(
        "UPDATE settings SET value='{\"version\":1,\"machines\":[],\"assignments\":{}}' WHERE key='inference:machines'",
        [],
    )
    .unwrap();
    let (_, body) = get(front.addr, auto_roles_routes::PATH, ADMIN).await;
    assert_eq!(
        body["missing"],
        serde_json::json!([{"role":"smart","model":"qa-remote-smart"},{"role":"vision","model":"qa-ghost"}])
    );
    assert!(body.get("machineModels").is_none(), "{body}");
    // Core's facts gone: the catalogue is unknown (nothing missing), the machine roles still known.
    db.execute(
        "INSERT OR REPLACE INTO settings(key,value) VALUES('inference:machines',?1)",
        [MACHINES],
    )
    .unwrap();
    facts.set(|_| reply("503 Service Unavailable", "{}"));
    let (status, body) = get(front.addr, auto_roles_routes::PATH, ADMIN).await;
    assert_eq!(status, 200);
    assert_eq!(body["missing"], serde_json::json!([]));
    assert_eq!(
        body["machineModels"],
        serde_json::json!([{"model":"qa-remote-smart","machine":{"id":"m1","name":"Rock"},"roles":["smart"]}])
    );
}

#[test]
fn with_the_switch_on_the_front_builds_the_state_itself() {
    if std::env::var_os(CHILD).is_some() {
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "child_switch_on_builds_the_state_here",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .env(auto_roles_state::SWITCH, "1")
        .output()
        .unwrap();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{log}");
    assert!(log.contains("1 passed"), "the child ran no test: {log}");
}

/// Runs in a child process with the switch at `shadow`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn child_shadow_answers_from_cores_file_and_compares() {
    if std::env::var_os(CHILD).is_none() {
        return; // only as the child of the next test
    }
    assert_eq!(auto_roles_state::mode(), auto_roles_state::Mode::Shadow);
    let (dir, front, _engine, facts) = rig(&[]).await;
    // Core's file: another catalogue, the same machine roles and models as the registry gives.
    let models =
        r#"[{"model":"qa-remote-smart","machine":{"id":"m1","name":"Rock"},"roles":["smart"]}]"#;
    std::fs::write(
        dir.path().join(auto_roles_routes::SNAPSHOT_FILE),
        format!(
            r#"{{"version":1,"kind":"auto-roles","writtenAt":{},"everyMs":15000,"catalogue":[{{"name":"qa-other","missingFile":false}}],"machineRoles":["smart"],"machineModels":{models}}}"#,
            noevia_server::identity::now_ms()
        ),
    )
    .unwrap();
    let (status, body) = get(front.addr, auto_roles_routes::PATH, ADMIN).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["missing"],
        serde_json::json!([{"role":"fast","model":"qa-alpha"},{"role":"vision","model":"qa-ghost"}]),
        "core's file answers"
    );
    assert_eq!(body["machineModels"], j(models));
    assert!(dir
        .path()
        .join(noevia_server::snapshot::DEMAND_FILE)
        .exists());
    // The comparison runs off the request path: wait (bounded) for its engine read, then for its line.
    for _ in 0..100 {
        if facts.count("/internal/models/facts") >= 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
}

#[test]
fn with_the_switch_at_shadow_cores_file_answers_and_the_difference_is_logged() {
    if std::env::var_os(CHILD).is_some() {
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "child_shadow_answers_from_cores_file_and_compares",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .env(auto_roles_state::SWITCH, "shadow")
        .output()
        .unwrap();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{log}");
    assert!(log.contains("1 passed"), "the child ran no test: {log}");
    assert!(
        log.contains("auto-roles state shadow: differs in catalogue\n"),
        "only the catalogue differs: {log}"
    );
    assert!(
        !log.contains("qa-other") && !log.contains("qa-alpha"),
        "{log}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_switch_off_the_route_still_reads_cores_file() {
    if std::env::var_os(CHILD).is_some() {
        return;
    }
    assert!(
        !auto_roles_state::enabled(),
        "{} is set in this environment",
        auto_roles_state::SWITCH
    );
    let (dir, front, _engine, _facts) = rig(&[]).await;
    // No core publishes: after the wait the catalogue is unknown and nothing is on machines.
    let (status, body) = get(front.addr, auto_roles_routes::PATH, ADMIN).await;
    assert_eq!(status, 200);
    assert_eq!(body["missing"], serde_json::json!([]));
    assert!(body.get("machineModels").is_none(), "{body}");
    assert!(
        dir.path()
            .join(noevia_server::snapshot::DEMAND_FILE)
            .exists(),
        "core was asked to publish"
    );
}
