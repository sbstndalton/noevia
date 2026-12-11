//! noevia#3243: the in-app MCP server's `project_search` word-for-word pass (`fixtures/node-inapp-literal.v1.json`,
//! recorded by `record_inapp_literal.cjs` through core's own `createHandler` and `createInternalTools`), replayed
//! through `server_projects::inapp_search` `begin`, `literal_matches` and `finish_with`: every answer must be core's
//! JSON-RPC result byte for byte.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use js_json::{wtf16, JValue};
use server_projects::inapp_search::{begin, finish_with, literal_matches, Step};
use std::path::Path;

const FIXTURE: &str = include_str!("../fixtures/node-inapp-literal.v1.json");

fn s(v: &JValue) -> &str {
    v.as_str().expect("a string")
}

#[test]
fn every_recorded_word_for_word_search_is_cores_answer() {
    let f = wtf16::parse(FIXTURE).expect("the fixture is JSON");
    assert_eq!(f.get("version"), &JValue::Num(1.0));
    let JValue::Arr(cases) = f.get("cases") else {
        panic!("no cases")
    };
    assert!(cases.len() >= 20, "{} cases", cases.len());
    // Every text in the fixture is a file's own content: no account directory is read.
    let dir = Path::new("/qa-nonexistent-inapp-literal");
    let mut found = 0;
    for c in cases {
        let note = s(c.get("note"));
        let project = c.get("project");
        let arguments = js_json::parse(s(c.get("arguments"))).expect("arguments JSON");
        let hits: Vec<(String, String)> = match c.get("hits") {
            JValue::Arr(items) => items
                .iter()
                .map(|h| match h {
                    JValue::Arr(p) => (s(&p[0]).to_string(), s(&p[1]).to_string()),
                    _ => panic!("{note}: a hit pair"),
                })
                .collect(),
            _ => panic!("{note}: hits"),
        };
        let Step::Search { query } = begin(Some(project), &arguments) else {
            panic!("{note}: core searched")
        };
        let words = literal_matches(dir, project, &query).expect("inline texts only");
        found += usize::from(!words.is_empty());
        let got = finish_with(project, &query, &words, &hits, false).expect("answered here");
        assert_eq!(
            wtf16::stringify(&got).unwrap(),
            wtf16::stringify(c.get("result")).unwrap(),
            "{note}"
        );
    }
    assert!(
        found >= 12,
        "most cases find the text word for word ({found})"
    );
}
