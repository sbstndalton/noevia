//! noevia-rs#933: a request for new writing that only names the Diary (a bracketed tag, a topic) is
//! not forced into a Diary read; real Diary questions still are. noevia-rs#920: a follow-up that
//! asks for Diary content without naming the Diary requires a Diary read where the Diary is offered
//! (the carried Diary), while a follow-up that only reshapes the last answer is left to the model.
//! Through the wasm call's wire (op 1), as the host asks it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use tool_gate::call;

/// The tools a Diary chat offers (the carried Diary box plus a project tool), and the host's boxes.
const TOOLS: &str = r#"[{"name":"diary_read_month","readOnly":true,"description":"Read one month of diary entries. month is YYYY-MM.","own":["month"],"truthy":["month"],"anyProps":true,"required":["month"]},{"name":"diary_read_today","readOnly":true,"description":"Read today's diary entries.","own":[],"truthy":[],"anyProps":false,"required":[]},{"name":"diary_list_months","readOnly":true,"description":"List the months that have diary entries.","own":[],"truthy":[],"anyProps":false,"required":[]},{"name":"project_search","readOnly":true,"description":"Search this project's files.","own":["query"],"truthy":["query"],"anyProps":true,"required":["query"]}]"#;
const BOXES: &str = r#"[["url",["tavily_extract","web_fetch","fetch_url","browse"]],["search",["tavily_search","web_search","wikipedia_search"]],["diary",["diary_read_month","diary_read_today","diary_list_months"]],["drive",["nc_webdav_search_files","drive_search_files","nc_webdav_find_by_name","nc_webdav_list_directory","project_search"]]]"#;
/// 2026-12-04T04:13:11Z, the #933 turn.
const NOW: &str = "1796357591300";

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn rule_of(message: &str) -> String {
    let wire = format!("[{},{TOOLS},{NOW},{BOXES}]", quote(message));
    let mut input = vec![1u8];
    input.extend(wire.as_bytes());
    let (status, reply) = call(&input);
    assert_eq!(status, 0, "{message}");
    String::from_utf8(reply).unwrap()
}

fn diary_required(message: &str) -> bool {
    rule_of(message).starts_with(r#"{"rule":"diary""#)
}

#[test]
fn the_933_creative_prompt_forces_no_diary_read() {
    for m in [
        "QA pb43 r5: write a 400-word story about a lighthouse keeper (Diary)",
        "QA pb42 r5: write a 200-word note about Diary",
        "Write me a poem called Journal",
        "compose a short story set on 3 March 2026 (Diary)",
        "tell me a story about a sailor's diary from 2026-11",
    ] {
        assert_eq!(rule_of(m), r#"{"rule":null}"#, "{m}");
    }
}

#[test]
fn real_diary_questions_still_route_to_the_diary() {
    for m in [
        "What did I write in my diary most recently?",
        "What did I write in my diary last week?",
        "add to my diary",
        "my diary from last week",
        "read my journal",
        "what happened in my diary in September?",
        "Show my diary",
        "diary",
        "What did I do on 2026-11-24?",
        "Write a poem about what I wrote in my diary yesterday",
        "what did I write yesterday?",
        "Tell me about the note on 2026-11-24",
        "summarise my journal for November",
    ] {
        assert!(diary_required(m), "{m}: {}", rule_of(m));
    }
}

#[test]
fn diary_follow_ups_require_a_diary_read() {
    for m in [
        "And what did I write the time before that?",
        "What about the week before?",
        "List the dates you found.",
        "What was the previous entry?",
        "which dates was that on?",
        "Summarise both in one sentence.",
        "Summarize that day in two sentences.",
    ] {
        assert!(diary_required(m), "{m}: {}", rule_of(m));
    }
}

#[test]
fn follow_ups_that_only_reshape_the_answer_are_left_to_the_model() {
    for m in [
        "Summarise that in two sentences.",
        "Make it shorter",
        "Thanks!",
        "Translate that into French",
        "what did I say earlier in this chat?",
        "Did I mention my name earlier?",
        "Repeat what I said above",
    ] {
        assert_eq!(rule_of(m), r#"{"rule":null}"#, "{m}");
    }
}
