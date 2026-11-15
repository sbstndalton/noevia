#![allow(clippy::indexing_slicing, clippy::expect_used)]

use super::*;
use crate::{Refusal, Stub, METHODS};

/// Core main 6454900's `server/rust-residual-fallbacks.cjs`, verbatim: the stub whose `owned()` exempts
/// `POST /api/models/pull` and `GET /api/models/mtp-artifact` (#2929).
const RESIDUAL: &str = include_str!("../fixtures/residual-fallbacks-core-6454900.cjs.txt");
/// Core main 6454900's `server/rust-mcp-directory.cjs`, verbatim: refuses every `[^/]+` id (path-independent).
const MCP_DIRECTORY: &str = include_str!("../fixtures/mcp-directory-core-6454900.cjs.txt");

const ROUTES_TOML: &str = include_str!("../../../contracts/http/routes.toml");
const BODY: &str = r#"{"error":"Residual route responses are owned by the Rust front.","code":"RUST_RESIDUAL_FALLBACKS_OWNED"}"#;

fn refusal(method: &str, path: &str, pattern: &str) -> Refusal {
    Refusal {
        method: method.to_string(),
        path: path.to_string(),
        pattern: Some(pattern.to_string()),
        status: 503,
        headers: [("content-type", "application/json")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        body_text: Some(BODY.to_string()),
        body: serde_json::from_str(BODY).unwrap_or(serde_json::Value::Null),
        error: None,
    }
}

fn stub(file: &str, refusals: Vec<Refusal>) -> Stub {
    Stub {
        file: file.to_string(),
        function: "refuseOwned".to_string(),
        pathname_arg: false,
        lines: 10,
        env: vec![],
        importers: vec!["server/index.cjs".to_string()],
        string_refs: vec![],
        mentions: vec![],
        index_uses: vec!["refuseOwned".to_string()],
        pairing: vec![],
        refusals,
        switched: vec![],
        owned_routes: None,
        behind: BTreeMap::new(),
        behind_methods: BTreeMap::new(),
        error: None,
    }
}

fn recording(stubs: Vec<Stub>, fills: &[&str]) -> Recording {
    Recording {
        generator: "test".to_string(),
        core: "0123456789abcdef".to_string(),
        noevia: "fedcba9876543210".to_string(),
        methods: METHODS.iter().map(|m| m.to_string()).collect(),
        routes_toml_sha256: None,
        fills: fills.iter().map(|f| f.to_string()).collect(),
        probes: 1,
        stubs,
    }
}

fn tree(files: &[(&str, &str)]) -> Tree {
    files
        .iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect()
}

fn none(_: &str, _: &str) -> bool {
    false
}

#[test]
fn literal_paths_reads_quoted_request_paths_only() {
    let text = "const a = '/api/models/pull';\n\
                if (p === \"/api/models/mtp-artifact\" && x === `/internal/chat/turn`) {}\n\
                const t = `/api/chats/${id}`; const q = '/api/x?y=1'; const r = /^\\/api\\/x$/;\n\
                const n = '/apix'; const s = 'see /api/notes'; const e = '';\n\
                const two = ['/api/a/b', '/api/c/'];";
    let got = literal_paths(text);
    assert_eq!(
        got,
        vec![
            (1, "/api/models/pull".to_string()),
            (2, "/api/models/mtp-artifact".to_string()),
            (2, "/internal/chat/turn".to_string()),
            (5, "/api/a/b".to_string()),
            (5, "/api/c/".to_string()),
        ]
    );
    // An unclosed quote is no literal; an apostrophe before a literal does not hide it.
    assert!(literal_paths("const a = '/api/open").is_empty());
    assert_eq!(
        literal_paths("// don't route '/api/models/pull' here"),
        vec![(1, "/api/models/pull".to_string())]
    );
}

#[test]
fn covers_follows_the_front_s_matcher() {
    // `{*}` is one segment (noevia-server routes::pattern_matches), so the recorder's two-segment probe under
    // `/api/models/{*}` never resolved to that row in the front.
    assert_eq!(covers("/api/models/{*}", "/api/models/pull"), Some(3));
    assert_eq!(
        covers("/api/models/{*}", "/api/models/qa-seg/qa-rest"),
        None
    );
    assert_eq!(covers("/api/models/{*}", "/api/models/"), None);
    assert_eq!(covers("/api/models/{*}", "/api/models/pull/"), Some(3));
    // `{*?}` is an optional tail.
    assert_eq!(
        covers("/api/p/{id}/models{*?}", "/api/p/qa-1/models"),
        Some(4)
    );
    // A literal row scores higher than a parameter row for its own path.
    assert_eq!(
        covers("/api/models/estimate", "/api/models/estimate"),
        Some(4)
    );
    assert_eq!(covers("/api/a/{id}/keys", "/api/a/custom/keys"), Some(4));
    assert_eq!(covers("/api/a/{id}/keys", "/api/a/custom/other"), None);
}

#[test]
fn a_wildcard_pin_over_core_s_residual_stub_shadows_pull_and_mtp_artifact() {
    // The p32 table (leaked keeps wildcard keys) over the verbatim residual stub: the literals its owned() exempts are
    // reported for the methods that pin the wildcard; the recorded probe and the rows routes.toml lists are not.
    let rec = recording(
        vec![stub(
            "server/rust-residual-fallbacks.cjs",
            ["POST", "GET"]
                .iter()
                .map(|m| refusal(m, "/api/models/qa-seg", "/api/models/{*}"))
                .collect(),
        )],
        &["qa-1"],
    );
    let pins = PinTable::leaked(&rec, &none);
    assert_eq!(pins.len(), 2);
    let core = tree(&[
        ("server/rust-residual-fallbacks.cjs", RESIDUAL),
        (
            "server/rust-residual-fallbacks.test.cjs",
            "x('/api/models/test-only');",
        ),
    ]);
    let routes = vec![
        "/api/models/{*}".to_string(),
        "/api/models/estimate".to_string(),
        "/api/models/load".to_string(),
    ];
    let hits = shadowed(&pins, &rec, &core, &routes);
    let got: BTreeSet<(String, String)> = hits
        .iter()
        .map(|s| (s.key.0.clone(), s.literal.clone()))
        .collect();
    for m in ["POST", "GET"] {
        for lit in [
            "/api/models/pull",
            "/api/models/mtp-artifact",
            "/api/models/unload",
        ] {
            assert!(got.contains(&(m.to_string(), lit.to_string())), "{m} {lit}");
        }
        // Listed rows take their own paths in the front; the test file and the probe are no handlers.
        for lit in [
            "/api/models/estimate",
            "/api/models/load",
            "/api/models/test-only",
            "/api/models/qa-seg",
        ] {
            assert!(
                !got.contains(&(m.to_string(), lit.to_string())),
                "{m} {lit}"
            );
        }
    }
    let pull = hits
        .iter()
        .find(|s| s.literal == "/api/models/pull")
        .expect("pull is reported");
    assert!(pull
        .at
        .iter()
        .all(|a| a.starts_with("server/rust-residual-fallbacks.cjs:")));
    assert!(report(&hits).contains("| POST | `/api/models/{*}` | `/api/models/pull` |"));
}

#[test]
fn the_early_table_has_no_wildcard_left_to_shadow() {
    // The p33 rule (#2929): the same recording gives no wildcard pin under early, so nothing is reported.
    let rec = recording(
        vec![stub(
            "server/rust-residual-fallbacks.cjs",
            vec![refusal("POST", "/api/models/qa-seg", "/api/models/{*}")],
        )],
        &["qa-1"],
    );
    let core = tree(&[("server/rust-residual-fallbacks.cjs", RESIDUAL)]);
    let hits = shadowed(&PinTable::early(&rec, &none), &rec, &core, &[]);
    assert!(hits.is_empty(), "{hits:?}");
    assert!(report(&hits).contains("None:"));
}

#[test]
fn an_id_pin_is_shadowed_by_a_literal_core_handler_and_not_by_a_path_independent_stub() {
    let uuid = "00000000-0000-4000-8000-000000000001";
    let rec = recording(
        vec![
            stub(
                "server/rust-s.cjs",
                vec![
                    refusal("GET", "/api/s/qa-1", "/api/s/{id}"),
                    refusal("GET", &format!("/api/s/{uuid}"), "/api/s/{id}"),
                ],
            ),
            stub(
                "server/rust-mcp-directory.cjs",
                vec![
                    refusal(
                        "PUT",
                        "/api/admin/mcp-directory/qa-1/oauth-client",
                        "/api/admin/mcp-directory/{id}/oauth-client",
                    ),
                    refusal(
                        "PUT",
                        &format!("/api/admin/mcp-directory/{uuid}/oauth-client"),
                        "/api/admin/mcp-directory/{id}/oauth-client",
                    ),
                ],
            ),
        ],
        &["qa-1", uuid],
    );
    let pins = PinTable::early(&rec, &none);
    assert_eq!(pins.len(), 2);
    let core = tree(&[
        // A Node handler for a literal under the id row, and one with a trailing slash (another key).
        (
            "server/routes/s.cjs",
            "if (path === '/api/s/search') {}\nif (path === '/api/s/recent/') {}",
        ),
        ("server/rust-mcp-directory.cjs", MCP_DIRECTORY),
    ]);
    let hits = shadowed(&pins, &rec, &core, &[]);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].literal, "/api/s/search");
    assert_eq!(hits[0].at, ["server/routes/s.cjs:1"]);
    // A more specific routes.toml row for the literal takes it away from the pin.
    let routes = vec!["/api/s/{id}".to_string(), "/api/s/search".to_string()];
    assert!(shadowed(&pins, &rec, &core, &routes).is_empty());
}

#[test]
fn the_compiled_in_recording_s_early_pins_have_no_parameter_key_core_s_stubs_shadow() {
    // Over the two verbatim stubs of core main 6454900 that own the recording's parameter rows near #2929.
    let rec = crate::embedded().expect("the compiled-in recording parses");
    let pins = PinTable::early(&rec, &none);
    assert!(pins.keys().all(|k| !k.1.contains("{*")));
    let core = tree(&[
        ("server/rust-residual-fallbacks.cjs", RESIDUAL),
        ("server/rust-mcp-directory.cjs", MCP_DIRECTORY),
    ]);
    let rows = crate::method_gaps::parse_routes(ROUTES_TOML).expect("routes.toml parses");
    let hits = shadowed(&pins, &rec, &core, &crate::method_gaps::patterns(&rows));
    assert!(hits.is_empty(), "{}", report(&hits));
}
