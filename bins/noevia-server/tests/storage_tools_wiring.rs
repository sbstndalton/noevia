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

mod rate_limit {
    //! The front's own storage answers are never read as the in-process server's rate limit (its
    //! back-off key is shared by every account); another in-app tool's answer still is, as today.
    use js_json::JValue;
    use noevia_server::mcp_call::{execute, Backend, Credential, Failed, Request, Session};
    use noevia_server::mcp_discovery_actor::ServerSpec;
    use std::sync::Mutex;
    use tool_rate_limit::RateLimit;

    const EXISTS: &str = r#"{"content":[{"type":"text","text":"ERROR: \"Rate limit notes.md\" already exists; nothing was overwritten."}],"isError":true}"#;

    struct Fake;

    impl Backend for Fake {
        fn now_ms(&self) -> f64 {
            1_700_000_000_000.0
        }
        async fn servers(&self) -> Vec<ServerSpec> {
            vec![ServerSpec {
                id: "noevia".to_owned(),
                url: "http://127.0.0.1:9/noevia".to_owned(),
                auth: "internal".to_owned(),
                directory: false,
                title: None,
                added_by: None,
                token_env: None,
            }]
        }
        async fn key_headers(&self, _: &str, _: &str) -> Credential<Vec<(String, String)>> {
            Credential::Absent
        }
        async fn oauth_session(&self, _: &str, _: &str, _: Option<&str>) -> Credential<Session> {
            Credential::Absent
        }
        async fn reject(&self, _: &str, _: &str, _: &str) {}
        async fn directory_headers(&self, _: &str) -> Vec<(String, String)> {
            Vec::new()
        }
        fn static_token(&self, _: &str) -> Option<String> {
            None
        }
        fn internal_token(
            &self,
            _: Option<&str>,
            _: Option<&str>,
            _: bool,
            _: Option<&str>,
        ) -> Option<String> {
            Some("qa-synthetic-token".into())
        }
        async fn url_public(&self, _: &str) -> bool {
            true
        }
        async fn inapp_write(
            &self,
            _: &str,
            _: Option<&str>,
            _: &str,
            _: &JValue,
            _: Option<&str>,
            _: bool,
        ) -> Option<JValue> {
            js_json::parse(EXISTS).ok()
        }
        async fn call(
            &self,
            _: &ServerSpec,
            _: &[(String, String)],
            _: &str,
            _: &JValue,
        ) -> Result<JValue, Failed> {
            panic!("the in-process server is not called");
        }
    }

    fn request(user: &str, name: &str) -> Request {
        Request {
            user: user.into(),
            workspace_user: Some(user.into()),
            server: "noevia".into(),
            name: name.into(),
            arguments: js_json::parse(r#"{"path":"QA/Rate limit notes.md"}"#).unwrap(),
            project: None,
            edit_target: None,
            write: true,
            nextcloud: None,
        }
    }

    const QA_A: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    const QA_B: &str = "bbbbbbbb-cccc-4ddd-8eee-ffffffffffff";

    #[tokio::test]
    async fn a_storage_answer_naming_a_rate_limit_starts_no_back_off() {
        let limits = Mutex::new(RateLimit::default());
        let first = execute(&Fake, &limits, &request(QA_A, "storage_write_file")).await;
        assert!(first.text.contains("already exists"), "{}", first.text);
        // Another account's next call to the in-process server is not cooling down.
        let next = execute(&Fake, &limits, &request(QA_B, "storage_read_file")).await;
        assert!(next.text.contains("already exists"), "{}", next.text);
        assert!(!next.text.contains("rate limiting"), "{}", next.text);
    }

    #[tokio::test]
    async fn another_in_app_answer_naming_a_rate_limit_still_does() {
        let limits = Mutex::new(RateLimit::default());
        let first = execute(&Fake, &limits, &request(QA_A, "project_create_file")).await;
        assert!(
            first.text.contains("rate limited by its provider"),
            "{}",
            first.text
        );
        let next = execute(&Fake, &limits, &request(QA_B, "storage_read_file")).await;
        assert!(next.text.contains("rate limiting"), "{}", next.text);
    }
}
