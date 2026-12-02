#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use js_json::wtf16;
use server_specialists::events::LiveTranslator;

#[test]
fn interrupt_closes_open_tool_and_pending_approval_before_run_finished() {
    // Open tool (no tool_result yet) -> INTERRUPT(not_run) before RUN_FINISHED.
    let mut tr = LiveTranslator::new("spec-1", "run-1");
    let tool = wtf16::parse(r#"{"type":"tool","index":0,"name":"read","args":{"a":1}}"#).unwrap();
    assert!(!tr.push(&tool).is_empty());
    let out = tr.interrupt();
    let types: Vec<String> = out
        .iter()
        .map(|e| {
            serde_json::to_value(e).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(types, vec!["INTERRUPT", "RUN_FINISHED"]);
    let int_v = serde_json::to_value(&out[0]).unwrap();
    assert_eq!(int_v["reason"], "not_run");
    assert_eq!(int_v["toolCallId"], "run-1-call-0");

    // Tool awaiting approval (tool + tool_pending) -> INTERRUPT(not_run) before RUN_FINISHED.
    let mut tr2 = LiveTranslator::new("spec-1", "run-2");
    let tool2 =
        wtf16::parse(r#"{"type":"tool","index":0,"name":"space_page_save","args":{"a":1}}"#)
            .unwrap();
    let pending2 =
        wtf16::parse(r#"{"type":"tool_pending","id":"q-1","index":0,"name":"space_page_save"}"#)
            .unwrap();
    assert!(!tr2.push(&tool2).is_empty());
    assert!(!tr2.push(&pending2).is_empty());
    let out2 = tr2.interrupt();
    let types2: Vec<String> = out2
        .iter()
        .map(|e| {
            serde_json::to_value(e).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(types2, vec!["INTERRUPT", "RUN_FINISHED"]);
    let int_v2 = serde_json::to_value(&out2[0]).unwrap();
    assert_eq!(int_v2["reason"], "not_run");
    assert_eq!(int_v2["toolCallId"], "run-2-call-0");
}

#[test]
fn interrupt_dedups_multi_fragment_streamed_tool_call() {
    let mut tr = LiveTranslator::new("spec-1", "run-1");
    for frag in [
        r#"{"type":"tool","index":0,"name":"space","args":"{\"spaceId\":"}"#,
        r#"{"type":"tool","index":0,"name":"space_page_save","args":"\"s1\"}"}"#,
        r#"{"type":"tool","index":0,"name":"space_page_save","args":""}"#,
    ] {
        let ev = wtf16::parse(frag).unwrap();
        assert!(!tr.push(&ev).is_empty());
    }
    let out = tr.interrupt();
    let types: Vec<String> = out
        .iter()
        .map(|e| {
            serde_json::to_value(e).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(types, vec!["INTERRUPT", "RUN_FINISHED"]);
    let int_v = serde_json::to_value(&out[0]).unwrap();
    assert_eq!(int_v["reason"], "not_run");
    assert_eq!(int_v["toolCallId"], "run-1-call-0");
    assert_eq!(int_v["toolCallName"], "space_page_save");
}
