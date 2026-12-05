//! noevia-rs#995: "search it up" made the search rule prefetch `web_search` with the query "up". With
//! the turn's Web chip ON (op 1's fifth argument), a follow-up that points back at the conversation, or
//! a derived query with too few topic words, requires the search tool so the model writes the query.
//! With the chip OFF (`false`, or core's four arguments) the rules answer exactly as before.
//! Through the wasm call's wire (op 1), as the hosts ask it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use tool_gate::call;

const TOOLS: &str = r#"[{"name":"web_search","readOnly":true,"description":"Search the web.","own":["query"],"truthy":["query"],"anyProps":true,"required":["query"]},{"name":"current_time","readOnly":true,"description":"The current date and time.","own":[],"truthy":[],"anyProps":false,"required":[]}]"#;
/// What a chip-OFF turn offers: the web search box is gone.
const NO_WEB: &str = r#"[{"name":"current_time","readOnly":true,"description":"The current date and time.","own":[],"truthy":[],"anyProps":false,"required":[]}]"#;
const BOXES: &str = r#"[["url",["tavily_extract","web_fetch","fetch_url","browse"]],["search",["tavily_search","web_search","wikipedia_search"]],["diary",["diary_read_month","diary_read_today","diary_list_months"]],["drive",["nc_webdav_search_files","drive_search_files","nc_webdav_find_by_name","nc_webdav_list_directory","project_search"]]]"#;
const NOW: &str = "1796357591300";
const REQUIRE: &str = r#"{"rule":"search","decision":{"tool":"web_search","mode":"require"}}"#;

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

/// op 1 with `chip`: `None` sends core's four arguments.
fn rule(message: &str, tools: &str, chip: Option<bool>) -> String {
    let extra = chip.map_or(String::new(), |c| format!(",{c}"));
    let wire = format!("[{},{tools},{NOW},{BOXES}{extra}]", quote(message));
    let mut input = vec![1u8];
    input.extend(wire.as_bytes());
    let (status, reply) = call(&input);
    assert_eq!(status, 0, "{message}");
    String::from_utf8(reply).unwrap()
}

#[test]
fn search_it_up_requires_web_search_instead_of_prefetching_up() {
    let got = rule("search it up", TOOLS, Some(true));
    assert_eq!(got, REQUIRE);
    assert!(!got.contains("prefetch"), "{got}");
    assert!(!got.contains(r#""query""#), "{got}");
}

#[test]
fn anaphoric_follow_ups_require_web_search_with_the_chip_on() {
    for m in [
        "search it up",
        "look it up",
        "Look that up please",
        "check that",
        "find out",
        "do your own research",
        "figure it out",
        "and that?",
    ] {
        assert_eq!(rule(m, TOOLS, Some(true)), REQUIRE, "{m}");
    }
}

#[test]
fn a_thin_derived_query_is_left_to_the_model() {
    for m in [
        "search more",
        "search this",
        "google it",
        "look up that one",
    ] {
        assert_eq!(rule(m, TOOLS, Some(true)), REQUIRE, "{m}");
    }
}

#[test]
fn a_full_query_still_prefetches_as_before() {
    for m in [
        "search for the newest llama.cpp release notes",
        "Can you search the web for the latest news on Rust?",
        "Who released Qwen4-35B-A3B? search it",
    ] {
        let on = rule(m, TOOLS, Some(true));
        assert!(on.contains(r#""mode":"prefetch""#), "{m}: {on}");
        // The same prefetch, with the same arguments, as the chip-OFF (core) rules.
        assert_eq!(on, rule(m, TOOLS, None), "{m}");
    }
    assert_eq!(
        rule(
            "search for the newest llama.cpp release notes",
            TOOLS,
            Some(true)
        ),
        r#"{"rule":"search","decision":{"tool":"web_search","mode":"prefetch","args":{"query":"the newest llama.cpp release notes"}}}"#
    );
}

#[test]
fn chip_off_changes_nothing() {
    for m in [
        "search it up",
        "figure it out",
        "do your own research",
        "and that?",
        "search more",
        "What's the weather in Paris?",
    ] {
        // `false` and core's four arguments are the same rules.
        assert_eq!(rule(m, TOOLS, Some(false)), rule(m, TOOLS, None), "{m}");
        // A chip-OFF turn offers no web search tool: nothing on the web is required or prefetched.
        let off = rule(m, NO_WEB, Some(false));
        assert_eq!(off, r#"{"rule":null}"#, "{m}");
    }
    // A follow-up with no search word matches no rule with the chip OFF.
    assert_eq!(
        rule("figure it out", TOOLS, Some(false)),
        r#"{"rule":null}"#
    );
}

#[test]
fn a_fifth_argument_that_is_not_a_boolean_is_refused() {
    let wire = format!("[\"search it up\",{TOOLS},{NOW},{BOXES},1]");
    let mut input = vec![1u8];
    input.extend(wire.as_bytes());
    assert_eq!(call(&input).0, 1);
}
