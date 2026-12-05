//! noevia-rs#920 (review round 1): a local turn that carries the Diary (#894) gets one system line,
//! [`offer::DIARY_GROUNDING`], unless a Diary tool runs on it; never on a cloud route. The forced read covers
//! only the follow-ups the tool gate recognises; this line covers the rest ("And the one after that?").
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use chat_prepare::offer::{self, OfferInput, ToolTurn, DIARY_GROUNDING};
use chat_prepare::toolboxes::{Toolbox, Writes};
use chat_prepare::Entry;
use js_json::JValue;

const Q1: &str = "What did I write in my diary most recently? Give the date and one detail.";

fn mk_box(id: &str, tool: &str) -> Toolbox {
    Toolbox {
        id: id.to_string(),
        label: id.to_string(),
        source: "builtin".to_string(),
        in_app: true,
        server: None,
        tools: vec![JValue::obj([(
            "function",
            JValue::obj([("name", JValue::Str(tool.to_string()))]),
        )])],
        reads: vec![tool.to_string()],
    }
}

fn entry(role: &str, content: &str) -> Entry {
    Entry {
        role: role.to_string(),
        content: content.to_string(),
        ..Entry::default()
    }
}

/// The history the web client sends for Q2: Q1 and its answer, no tool entries (#1700).
fn live_history() -> Vec<Entry> {
    vec![
        entry("user", Q1),
        entry(
            "assistant",
            "Your recent diary entries (synthetic QA): November 16 - Chat memory 9% full.",
        ),
    ]
}

fn grounding(message: &str, history: &[Entry], local: bool, cloud_ungranted: bool) -> bool {
    let boxes = vec![
        mk_box("core", "current_time"),
        mk_box("web-search", "web_search"),
        mk_box("diary", "diary_read_month"),
    ];
    let project = JValue::obj([
        ("id", JValue::Str("qa-894".to_string())),
        ("toolsMode", JValue::Str("auto".to_string())),
        (
            "toolboxes",
            JValue::Arr(vec![JValue::Str("core".to_string())]),
        ),
    ]);
    let writes = Writes::new(&boxes, &|_| false);
    let ready = |_: &Toolbox| true;
    let account_ready = |_: &str| true;
    let connected: Vec<String> = Vec::new();
    let oauth_ids: Vec<String> = Vec::new();
    let turn = ToolTurn {
        project: &project,
        diary_extras_id: None,
        message,
        history,
        turn_toolboxes: &JValue::Null,
        web_chip: None,
        compact_only: false,
        boxes: &boxes,
        connected: &connected,
        diary_enabled: true,
        oauth_ids: &oauth_ids,
        account_ready: &account_ready,
        automatic_ready: &ready,
        writes: &writes,
        local,
        strip_private: false,
        cloud_ungranted,
    };
    let sel = offer::select(&turn);
    let policy_blocks = |_: &str, _: bool| false;
    let prefill = |_: &str, _: Option<&str>| Some(100_000.0);
    let offered = offer::offer(
        &turn,
        &sel,
        OfferInput {
            ranked: Some(vec!["core".to_string()]),
            model: if local { "local-model" } else { "cloud-model" },
            prefill: &prefill,
            machine_scope: None,
            policy_blocks: &policy_blocks,
            template_gate: false,
        },
    )
    .unwrap();
    offered.diary_grounding(&turn)
}

const FOLLOW_UPS: [&str; 4] = [
    "And the one after that?",
    "Anything else that month?",
    "How was my mood then?",
    "Summarise that in two sentences.",
];

#[test]
fn a_carried_diary_follow_up_gets_the_grounding_line_when_no_diary_tool_runs() {
    for q in FOLLOW_UPS {
        assert!(grounding(q, &live_history(), true, false), "{q}");
        // The gate picked nothing, or a tool that is not a Diary read: the line is in the route note.
        for gate_tool in [None, Some("get_current_time")] {
            let note = offer::grounded_route_note(String::new(), true, gate_tool);
            assert_eq!(note, DIARY_GROUNDING, "{q}");
        }
        let note = offer::grounded_route_note("Other note.".into(), true, None);
        assert_eq!(note, format!("Other note. {DIARY_GROUNDING}"));
    }
}

#[test]
fn the_line_is_absent_once_a_diary_tool_runs_on_the_turn() {
    // The gate prefetches (the result is in the turn before the model) or requires a Diary read.
    for tool in ["diary_read_month", "diary_list_months", "diary_read_today"] {
        assert_eq!(
            offer::grounded_route_note("Other note.".into(), true, Some(tool)),
            "Other note."
        );
    }
}

#[test]
fn the_line_never_appears_on_a_cloud_route() {
    for q in FOLLOW_UPS {
        for cloud_ungranted in [false, true] {
            assert!(
                !grounding(q, &live_history(), false, cloud_ungranted),
                "{q}"
            );
        }
    }
    assert_eq!(
        offer::grounded_route_note(String::new(), false, None),
        String::new()
    );
}

#[test]
fn no_line_without_a_carried_diary() {
    // A first turn that routes the Diary itself (the gate rule requires a read), and a chat with no Diary turn.
    assert!(!grounding(Q1, &[], true, false));
    assert!(!grounding("And the one after that?", &[], true, false));
}
