//! noevia#2858: the in-app storage file tools' definitions and box, as the front offers them.
//!
//! `tests/fixtures/storage-tools.v1.json` holds the six tools as core's in-app server lists them
//! (`catalogueOf`: name, description, inputSchema, readOnlyHint) and the `storage-files` box line;
//! noevia-core's copy of the same file pins core's listing and its manifest builder. Here the crate's
//! tool table and box line must equal it, and the front's manifest carries the box (after the project
//! documents box) only when it is offered.
#![cfg(feature = "rust-storage-browse")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use noevia_server::mcp_manifest;
use serde_json::{json, Value};

const FIXTURE: &str = include_str!("fixtures/storage-tools.v1.json");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
}

fn plain(v: &js_json::JValue) -> Value {
    serde_json::from_str(&js_json::stringify(v).unwrap()).unwrap()
}

#[test]
fn the_crate_lists_the_tools_core_lists() {
    let ours: Vec<Value> = storage_tools::TOOLS
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": serde_json::from_str::<Value>(t.input_schema).unwrap(),
                "annotations": { "readOnlyHint": !t.write },
            })
        })
        .collect();
    assert_eq!(Value::Array(ours), fixture()["tools"]);
}

#[test]
fn the_box_line_is_core_s() {
    let line: Value = serde_json::from_str(&storage_tools::manifest_line()).unwrap();
    assert_eq!(line, fixture()["box"]);
    // Every write is outside `reads`, so core's isWriteTool stops each one at the approval card.
    let reads = line["reads"].as_array().unwrap();
    for t in storage_tools::TOOLS {
        assert_eq!(reads.contains(&json!(t.name)), !t.write, "{}", t.name);
    }
}

#[test]
fn the_box_follows_the_project_documents_box_only_when_offered() {
    let ids = |boxes: &[js_json::JValue]| -> Vec<String> {
        boxes
            .iter()
            .map(|b| b.get("id").as_str().unwrap_or_default().to_owned())
            .collect()
    };
    for diary in [false, true] {
        let off = mcp_manifest::manifest_with(diary, false);
        let on = mcp_manifest::manifest_with(diary, true);
        // Unset switches (this test's environment): exactly today's manifest.
        assert_eq!(
            off.iter().map(plain).collect::<Vec<_>>(),
            mcp_manifest::manifest(diary)
                .iter()
                .map(plain)
                .collect::<Vec<_>>()
        );
        assert!(!ids(&off).contains(&"storage-files".to_owned()));
        let (off_ids, on_ids) = (ids(&off), ids(&on));
        let docs = off_ids.iter().position(|id| id == "project-docs").unwrap();
        let mut expected = off_ids.clone();
        expected.insert(docs + 1, "storage-files".to_owned());
        assert_eq!(on_ids, expected);
        assert_eq!(plain(&on[docs + 1]), fixture()["box"]);
    }
}
