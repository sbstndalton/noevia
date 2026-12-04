//! noevia-rs#965: a reply the server records itself (the client left, or asked the front to keep it)
//! keeps `public: true` on each tool call whose `tool_result` the server marked public, as the web
//! client's `finishedToolCall` saves it, so a reopened chat still lists its Sources. A call that is
//! not public, or was an applied write, declined or skipped, saves no `public` key.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use chat_turn::record::TurnRecord;
use js_json::{wtf16, JValue};

fn replay(events: &[&str]) -> TurnRecord {
    let mut record = TurnRecord::at(0);
    for e in events {
        record.observe(&wtf16::parse(e).unwrap());
    }
    record
}

/// The entry's saved tool calls.
fn calls(entry: &JValue) -> Vec<JValue> {
    match entry.get("toolCalls") {
        JValue::Arr(list) => list.clone(),
        other => panic!("no toolCalls: {other:?}"),
    }
}

fn bytes(v: Option<JValue>) -> String {
    wtf16::stringify(&v.expect("an entry")).unwrap()
}

const SEARCH: &str = r#"{"type":"tool","index":0,"name":"web_search","args":"{\"query\":\"qa\"}"}"#;
const ANSWER: &str = r#"{"type":"delta","text":"QA answer"}"#;

/// The model's own call (gate.rs): `public` comes after the result's index, name and text.
#[test]
fn a_public_model_call_saves_public_true() {
    let record = replay(&[
        SEARCH,
        r#"{"type":"tool_result","index":0,"name":"web_search","text":"QA https://example.test/a","public":true}"#,
        ANSWER,
    ]);
    let call = r#"{"name":"web_search","args":"{\"query\":\"qa\"}","result":"QA https://example.test/a","status":"done","public":true}"#;
    assert_eq!(
        bytes(record.assistant_entry()),
        format!(r#"{{"role":"assistant","content":"QA answer","toolCalls":[{call}]}}"#)
    );
    assert_eq!(
        bytes(record.partial_entry()),
        format!(
            r#"{{"role":"assistant","content":"QA answer","toolCalls":[{call}],"interrupted":true}}"#
        )
    );
}

/// The gate's prefetch (native/mod.rs `prefetch()`): a status, the tool and its public result, before
/// any answer; the client left before the model wrote anything.
#[test]
fn a_public_prefetch_saves_public_true() {
    let record = replay(&[
        r#"{"type":"status","text":"Searching…","phase":"searching"}"#,
        SEARCH,
        r#"{"type":"tool_result","index":0,"name":"web_search","text":"QA result","public":true}"#,
    ]);
    let saved = calls(&record.partial_entry().expect("a partial"));
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].get("public"), &JValue::Bool(true));
    assert_eq!(saved[0].get("status").as_str(), Some("done"));
    // Found by name when the result has no index.
    let record = replay(&[
        SEARCH,
        r#"{"type":"tool_result","name":"web_search","text":"QA result","public":true}"#,
        ANSWER,
    ]);
    let saved = calls(&record.assistant_entry().unwrap());
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].get("public"), &JValue::Bool(true));
}

/// No `public` key unless the server said exactly `public: true` for a call that ran and wrote nothing.
#[test]
fn a_call_that_is_not_public_saves_no_public_key() {
    for result in [
        r#"{"type":"tool_result","index":0,"name":"web_search","text":"QA"}"#,
        r#"{"type":"tool_result","index":0,"name":"web_search","text":"QA","public":false}"#,
        r#"{"type":"tool_result","index":0,"name":"web_search","text":"QA","public":"true"}"#,
        r#"{"type":"tool_result","index":0,"name":"web_search","text":"QA","public":1}"#,
        r#"{"type":"tool_result","index":0,"name":"web_search","text":"QA","applied":true,"public":true}"#,
        r#"{"type":"tool_result","index":0,"name":"web_search","text":"QA","declined":true,"public":true}"#,
        r#"{"type":"tool_result","index":0,"name":"web_search","text":"QA","notRun":true,"public":true}"#,
    ] {
        let record = replay(&[SEARCH, result, ANSWER]);
        for entry in [record.assistant_entry(), record.partial_entry()] {
            let text = bytes(entry);
            assert!(!text.contains("public"), "{result}: {text}");
        }
    }
    // A call still running when the client left was never marked.
    let record = replay(&[SEARCH, ANSWER]);
    assert!(!bytes(record.partial_entry()).contains("public"));
}

/// Two calls: only the public one is marked.
#[test]
fn only_the_public_call_is_marked() {
    let record = replay(&[
        SEARCH,
        r#"{"type":"tool_result","index":0,"name":"web_search","text":"QA","public":true}"#,
        r#"{"type":"tool","index":1,"name":"read_project_file","args":"{}"}"#,
        r#"{"type":"tool_result","index":1,"name":"read_project_file","text":"QA private"}"#,
        ANSWER,
    ]);
    let saved = calls(&record.assistant_entry().unwrap());
    assert_eq!(saved[0].get("public"), &JValue::Bool(true));
    assert_eq!(saved[1].get("public"), &JValue::Undefined);
}
