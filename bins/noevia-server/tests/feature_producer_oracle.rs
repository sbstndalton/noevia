//! Replays `tests/fixtures/feature-producer-node.v1.json` through the front's feature producer
//! (feature_producer.rs `boot_facts` and `snapshot`). The fixture is written by
//! `tests/feature-producer-oracle.cjs` from core's REAL features.cjs `createReadOnlyFeatures`,
//! decision-settings.cjs `unavailable` and system-one-router.cjs `configuration` (the sha256 of
//! every core file it loaded is in the fixture):
//!
//!   node bins/noevia-server/tests/feature-producer-oracle.cjs <core> bins/noevia-server/tests/fixtures/feature-producer-node.v1.json
//!
//! Without the fixture the test is skipped, unless `FEATURE_PRODUCER_ORACLE_REQUIRED=1`, which
//! fails it (CI sets it once the recorder runs there). The browser fact is compared only where
//! the front owns Browser tasks (`NOEVIA_RUST_BROWSER=1`): otherwise core answers from its own
//! Playwright probe, which a front alone replaces by design (feature_producer.rs module notes).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use noevia_server::feature_producer::{boot_facts, snapshot, Settings};
use serde_json::Value;
use server_account::feature_context::{BrowserFact, ChoiceReason};
use server_features::Feature;
use server_store::{db_path, rusqlite::Connection, RustAuth, Writer};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/feature-producer-node.v1.json"
);
const KEYS: [&str; 4] = [
    "feature:kiwix",
    "feature:diaryMcpWrite",
    "decision:configuration",
    "inference:machines",
];

fn browser_name(fact: BrowserFact) -> &'static str {
    match fact {
        BrowserFact::Available => "available",
        BrowserFact::MissingPlaywright => "playwright",
        BrowserFact::MissingChromium => "chromium",
    }
}

fn env_of(case: &Value) -> Vec<(String, String)> {
    case["env"]
        .as_object()
        .expect("env")
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().expect("env value").to_string()))
        .collect()
}

#[test]
fn producer_facts_match_core() {
    let text = match std::fs::read_to_string(FIXTURE) {
        Ok(text) => text,
        Err(_) if std::env::var("FEATURE_PRODUCER_ORACLE_REQUIRED").as_deref() == Ok("1") => {
            panic!("{FIXTURE} is missing and FEATURE_PRODUCER_ORACLE_REQUIRED=1")
        }
        Err(_) => {
            eprintln!("feature producer oracle: no fixture (record it with tests/feature-producer-oracle.cjs)");
            return;
        }
    };
    let fixture: Value = serde_json::from_str(&text).expect("fixture JSON");
    assert_eq!(fixture["version"], 1);
    let cases = fixture["cases"].as_array().expect("cases");
    assert!(cases.len() >= 400, "{} cases", cases.len());

    let dir = tempfile::tempdir().expect("dir");
    let db = Connection::open(db_path(dir.path())).expect("db");
    db.execute_batch(include_str!(
        "../../../crates/server-store/tests/fixtures/node-schema.sql"
    ))
    .expect("schema");
    for key in KEYS {
        let n: i64 = db
            .query_row("SELECT count(*) FROM settings WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .expect("count");
        assert_eq!(n, 0, "the schema fixture carries no {key} row");
    }
    let writer = Writer::open(dir.path(), RustAuth::owned()).expect("writer");

    let (mut errors, mut browsers) = (0, 0);
    for (index, case) in cases.iter().enumerate() {
        for key in KEYS {
            db.execute("DELETE FROM settings WHERE key=?1", [key])
                .expect("delete");
        }
        for row in case["rows"].as_array().expect("rows") {
            let key = row[0].as_str().expect("key");
            let value = row[1].as_str().expect("value");
            db.execute(
                "INSERT INTO settings(key,value) VALUES(?1,?2)",
                [key, value],
            )
            .expect("insert");
        }
        let vars = env_of(case);
        let get = |name: &str| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        let label = format!("case {index}: {}", case);

        // The availability facts never depend on the env choices.
        let settings = Settings::from_lookup(&get, [None; 23]);
        let snap = writer.read(|r| snapshot(&settings, r)).expect("snapshot");
        let choice = match snap.choice {
            None => Value::Null,
            Some(ChoiceReason::Unconfigured) => Value::from("unconfigured"),
            Some(ChoiceReason::Unsupported) => Value::from("unsupported"),
        };
        assert_eq!(choice, case["choice"], "choice, {label}");
        let system_one = if snap.system_one_unconfigured {
            Value::from("unconfigured")
        } else {
            Value::Null
        };
        assert_eq!(system_one, case["systemOne"], "system one, {label}");

        // config.rs parses every catalog env choice as features.cjs parseEnv; one invalid value
        // refuses the front's start where core's construction threw.
        let mut env = [None; 23];
        let mut invalid = false;
        for (feature, slot) in Feature::ALL.into_iter().zip(&mut env) {
            match server_features::parse_env(get(server_features::spec(feature).env).as_deref()) {
                Ok(value) => *slot = value,
                Err(_) => invalid = true,
            }
        }
        assert_eq!(Value::Bool(invalid), case["error"], "construction, {label}");
        if invalid {
            errors += 1;
            continue;
        }
        let settings = Settings::from_lookup(&get, env);
        let facts = writer.read(|r| boot_facts(&settings, r)).expect("facts");
        let node = &case["bootFacts"];
        let env_json: Vec<Value> = facts
            .env
            .iter()
            .map(|v| v.map_or(Value::Null, Value::Bool))
            .collect();
        assert_eq!(Value::Array(env_json), node["env"], "env, {label}");
        assert_eq!(
            Value::Array(facts.restart.iter().map(|b| Value::Bool(*b)).collect()),
            node["restart"],
            "restart, {label}"
        );
        assert_eq!(Value::Bool(facts.code), node["code"], "code, {label}");
        assert_eq!(
            Value::Bool(facts.trust_proxy),
            node["trustProxy"],
            "trustProxy, {label}"
        );
        if get("NOEVIA_RUST_BROWSER").as_deref() == Some("1") {
            browsers += 1;
            assert_eq!(
                Value::from(browser_name(facts.browser)),
                node["browser"],
                "browser, {label}"
            );
        }
    }
    // The generator covers both kinds of case.
    assert!(
        errors > 0 && errors < cases.len(),
        "{errors} construction errors"
    );
    assert!(browsers > 0, "no front-owned browser case");
}
