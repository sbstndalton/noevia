#![allow(clippy::indexing_slicing, clippy::expect_used, clippy::unwrap_used)]

use super::*;
use crate::{embedded, Manifest, PinTable};

const ROUTES: &str = include_str!("../../../contracts/http/routes.toml");
const MANIFEST: &str = include_str!("../fixtures/front-owned-routes.txt");

fn recording(stubs: Vec<serde_json::Value>) -> Recording {
    serde_json::from_value(serde_json::json!({
        "generator": "test",
        "core": "0".repeat(40),
        "methods": METHODS,
        "probes": 1,
        "stubs": stubs,
    }))
    .unwrap()
}

fn refusal(method: &str, path: &str, pattern: &str, status: u16) -> serde_json::Value {
    serde_json::json!({
        "method": method,
        "path": path,
        "pattern": pattern,
        "status": status,
        "headers": {"content-type": "application/json; charset=utf-8"},
        "body_text": "{\"error\":\"owned\"}",
        "body": {"error": "owned"}
    })
}

fn row(pattern: &str, owner: &str, methods: Option<&[&str]>) -> Row {
    Row {
        pattern: pattern.to_string(),
        owner: owner.to_string(),
        methods: methods.map(|l| l.iter().map(|m| m.to_string()).collect()),
        catch_all: false,
    }
}

fn facts(behind: &[(&str, &[&str])], methods: &[(&str, &[&str])]) -> CoreFacts {
    CoreFacts {
        behind: behind
            .iter()
            .map(|(p, h)| (p.to_string(), h.iter().map(|x| x.to_string()).collect()))
            .collect(),
        methods: methods
            .iter()
            .map(|(h, m)| (h.to_string(), m.iter().map(|x| x.to_string()).collect()))
            .collect(),
    }
}

fn table_front(rows: &[Row]) -> impl Fn(&str, &str) -> bool + '_ {
    move |m: &str, p: &str| rows.iter().any(|r| r.pattern == p && r.claims(m))
}

#[test]
fn parses_route_blocks_with_methods_comments_and_unused_keys() {
    let text = "# header\n\n[[route]]\npath = \"/api/a\"\nowner = \"rust\"\n\n[[route]]\npath = \"/api/b/{id}\"\n\
                owner = \"rust\"\nmethods = [\"GET\", \"HEAD\"] # read only\nclient = false\n\n[[route]]\n\
                path = \"/api/c\"\nowner = \"node\"\nexecutor = \"x\"\n\n[[route]]\npath = \"/{*}\"\nowner = \"rust\"\n\
                catch_all = true\n";
    let rows = parse_routes(text).unwrap();
    assert_eq!(
        rows,
        vec![
            row("/api/a", "rust", None),
            row("/api/b/{id}", "rust", Some(&["GET", "HEAD"])),
            row("/api/c", "node", None),
            Row {
                catch_all: true,
                ..row("/{*}", "rust", None)
            },
        ]
    );
    assert!(rows[0].claims("DELETE"));
    assert!(rows[1].claims("HEAD") && !rows[1].claims("POST"));
    assert!(!rows[2].claims("GET"));
}

#[test]
fn a_format_change_is_an_error_not_fewer_rows() {
    let block = |body: &str| format!("[[route]]\n{body}\n");
    for (text, why) in [
        ("path = \"/api/a\"\n".to_string(), "key outside a block"),
        (block("path = \"/api/a\""), "no owner"),
        (block("owner = \"rust\""), "no path"),
        (
            block("path = \"/api/a\"\nowner = \"other\""),
            "unknown owner",
        ),
        (block("path = \"api/a\"\nowner = \"rust\""), "relative path"),
        (
            format!(
                "{}{}",
                block("path = \"/api/a\"\nowner = \"rust\""),
                block("path = \"/api/a\"\nowner = \"node\"")
            ),
            "repeated path",
        ),
        (
            block("path = \"/api/a\"\nowner = \"rust\"\nmethods = [\"GET\",\n\"POST\"]"),
            "multi-line methods",
        ),
        (
            block("path = \"/api/a\"\nowner = \"rust\"\nmethods = [\"FETCH\"]"),
            "unknown method",
        ),
        (
            block("path = \"/api/a\"\nowner = \"rust\"\nmethods = [\"GET\", \"GET\"]"),
            "method twice",
        ),
        (
            block("path = \"/api/a\"\nowner = \"rust\"\nmethods = []"),
            "empty list",
        ),
        (
            block("path = \"/api/a\"\nowner = \"rust\"\nmethods = [\"GET\"]\nmethods = [\"PUT\"]"),
            "methods twice",
        ),
        (
            block("path = \"/api/a\\u0062\"\nowner = \"rust\""),
            "escape",
        ),
        (
            block("path = \"/api/a\"\nowner = \"rust\"\ncatch_all = yes"),
            "catch_all value",
        ),
        (
            block("path = \"/api/a\"\nowner = \"rust\"\nnote = [\"x\","),
            "multi-line other value",
        ),
        (
            format!(
                "{}[web]\nref = \"x\"\n",
                block("path = \"/api/a\"\nowner = \"rust\"")
            ),
            "another table",
        ),
        (
            block("path = \"/api/a\"\nowner = \"rust\"\njunk"),
            "not key = value",
        ),
    ] {
        assert!(parse_routes(&text).is_err(), "{why} must fail: {text:?}");
    }
}

/// The real route table: every block is read, the list rows are the `methods =` lines, one catch-all.
#[test]
fn the_real_route_table_parses_whole() {
    let rows = parse_routes(ROUTES).unwrap();
    let blocks = ROUTES.lines().filter(|l| l.trim() == "[[route]]").count();
    let lists = ROUTES
        .lines()
        .filter(|l| l.trim_start().starts_with("methods ="))
        .count();
    assert_eq!(rows.len(), blocks);
    assert_eq!(rows.iter().filter(|r| r.methods.is_some()).count(), lists);
    assert_eq!(rows.iter().filter(|r| r.catch_all).count(), 1);
    assert!(rows.iter().all(|r| r.pattern.starts_with('/')));
}

/// The route-table test the deletion trains need: the front's manifest never claims a method its row does not list
/// (a native handler can only narrow a row, `owned_routes::HANDLER_FORWARDS`), and names no pattern outside the table.
#[test]
fn the_front_manifest_is_inside_the_route_table() {
    let rows = parse_routes(ROUTES).unwrap();
    let by_pattern: BTreeMap<String, &Row> =
        rows.iter().map(|r| (normalised(&r.pattern), r)).collect();
    let manifest = Manifest::parse(MANIFEST).unwrap();
    let mut outside = Vec::new();
    for line in MANIFEST.lines().filter(|l| !l.is_empty()) {
        let (m, p) = line.split_once(' ').unwrap();
        match by_pattern.get(&normalised(p)) {
            Some(r) if r.claims(m) => {}
            _ => outside.push(line),
        }
    }
    assert!(
        outside.is_empty(),
        "manifest pairs the table does not claim: {outside:?}"
    );
    // The other way round, only the handler-level forwards and route-table rows a default build leaves to Node.
    let narrowed: Vec<(String, String)> = rows
        .iter()
        .filter(|r| !r.catch_all)
        .flat_map(|r| {
            METHODS
                .iter()
                .map(move |m| (m.to_string(), r.pattern.clone()))
        })
        .filter(|(m, p)| by_pattern[&normalised(p)].claims(m) && !manifest.owns(m, p))
        .collect();
    assert!(
        narrowed.contains(&("POST".to_string(), "/api/models/autotune".to_string())),
        "owned_routes::HANDLER_FORWARDS: {narrowed:?}"
    );
    assert!(
        narrowed.len() <= 8,
        "the front narrows more rows than expected: {narrowed:?}"
    );
}

#[test]
fn each_forwarded_method_gets_the_answer_core_gives_it() {
    let rows = vec![
        row("/api/x", "rust", Some(&["GET"])),
        row("/api/all", "rust", None),
        row("/api/node", "node", None),
        Row {
            catch_all: true,
            ..row("/{*}", "rust", Some(&["GET"]))
        },
    ];
    let rec = recording(vec![serde_json::json!({
        "file": "server/rust-x.cjs",
        "fn": "refuseOwned",
        "lines": 20,
        "refusals": [
            refusal("POST", "/api/x", "/api/x", 503),
            refusal("PATCH", "/api/x/", "/api/x", 503),
        ]
    })]);
    let f = facts(
        &[
            (
                "/api/x",
                &[
                    "server/routes/x.cjs:4",
                    "server/routes/x.cjs:9",
                    "server/routes/x.cjs:12",
                ],
            ),
            ("/api/node", &["server/routes/node.cjs:3"]),
        ],
        &[
            ("server/routes/x.cjs:4", &["PUT"]),
            ("server/routes/x.cjs:9", &["GET"]),
        ],
    );
    let front = table_front(&rows);
    let gaps = gaps(&rows, &front, &rec, &f);
    let of = |m: &str, p: &str| {
        gaps.iter()
            .find(|g| g.method == m && g.pattern == p)
            .map(|g| g.answer.clone())
    };
    // The front's own methods and an all-methods row are no gaps; the catch-all is never one.
    assert_eq!(of("GET", "/api/x"), None);
    assert!(gaps
        .iter()
        .all(|g| g.pattern != "/api/all" && g.pattern != "/{*}"));
    assert_eq!(
        of("POST", "/api/x"),
        Some(Answer::Refused {
            stub: "server/rust-x.cjs".to_string(),
            status: 503,
            gated: false,
            late: false,
            // Line 12 reads no method (counts for POST); 4 is PUT's, 9 GET's.
            behind: vec!["server/routes/x.cjs:12".to_string()],
        })
    );
    assert_eq!(
        of("PUT", "/api/x"),
        Some(Answer::Handler {
            lines: vec![
                "server/routes/x.cjs:12".to_string(),
                "server/routes/x.cjs:4".to_string()
            ]
        })
    );
    // HEAD goes through the GET handler; a refusal only on the trailing-slash probe is no plain refusal.
    assert_eq!(
        of("HEAD", "/api/x"),
        Some(Answer::Handler {
            lines: vec![
                "server/routes/x.cjs:12".to_string(),
                "server/routes/x.cjs:9".to_string()
            ]
        })
    );
    assert_eq!(
        of("PATCH", "/api/x"),
        Some(Answer::Handler {
            lines: vec!["server/routes/x.cjs:12".to_string()]
        })
    );
    // A node row forwards every method.
    assert_eq!(gaps.iter().filter(|g| g.pattern == "/api/node").count(), 7);
    let t = totals(&gaps);
    assert_eq!(
        t,
        GapTotals {
            gaps: 13,
            rows: 2,
            pinnable: 1,
            gated: 0,
            handler: 12,
            unnamed: 0
        }
    );
    assert_eq!(
        to_port(&gaps)["/api/x"],
        vec!["HEAD", "PUT", "PATCH", "DELETE", "OPTIONS"]
    );
}

#[test]
fn chain_order_switches_and_late_stubs() {
    let rows = vec![row("/api/y/{id}", "rust", Some(&["GET"]))];
    let rec = recording(vec![
        serde_json::json!({
            "file": "server/rust-gated.cjs",
            "fn": "refuseOwned",
            "lines": 10,
            "env": ["NOEVIA_RUST_Y"],
            "refusals": [refusal("DELETE", "/api/y/qa-1", "/api/y/{id}", 503)]
        }),
        serde_json::json!({
            "file": "server/rust-y.cjs",
            "fn": "refuseOwned",
            "lines": 10,
            "refusals": [
                refusal("DELETE", "/api/y/qa-1", "/api/y/{id}", 405),
                refusal("PUT", "/api/y/qa-1", "/api/y/{yId}", 503),
            ]
        }),
        serde_json::json!({
            "file": "server/rust-late.cjs",
            "fn": "refuseOwnedRoute",
            "pathname_arg": true,
            "lines": 10,
            "refusals": [refusal("POST", "/api/y/qa-1", "/api/y/{id}", 503)]
        }),
        serde_json::json!({
            "file": "server/rust-broken.cjs",
            "fn": "refuseOwned",
            "lines": 10,
            "error": "cannot load",
            "refusals": [refusal("PATCH", "/api/y/qa-1", "/api/y/{id}", 503)]
        }),
    ]);
    let front = table_front(&rows);
    let gaps = gaps(&rows, &front, &rec, &CoreFacts::default());
    let of = |m: &str| {
        gaps.iter()
            .find(|g| g.method == m)
            .map(|g| g.answer.clone())
            .unwrap()
    };
    // The first stub in chain order answers, even a switch-gated one.
    assert!(
        matches!(of("DELETE"), Answer::Refused { ref stub, gated: true, status: 503, .. } if stub == "server/rust-gated.cjs")
    );
    // A parameter spelled differently is the same pattern.
    assert!(
        matches!(of("PUT"), Answer::Refused { ref stub, gated: false, .. } if stub == "server/rust-y.cjs")
    );
    assert!(matches!(of("POST"), Answer::Refused { late: true, .. }));
    // A stub the recorder could not load answers nothing.
    assert_eq!(of("PATCH"), Answer::Unnamed);
    let t = totals(&gaps);
    assert_eq!((t.pinnable, t.gated, t.unnamed), (2, 1, 3));
    let md = report(&gaps, "test");
    assert!(md.starts_with(
        "Front: test. 6 forwarded (method, row) pairs over 1 rows: 2 answered by a refusal stub"
    ));
    assert!(md.contains(
        "| DELETE | `/api/y/{id}` | refusal (switch-gated) | `server/rust-gated.cjs` 503 |"
    ));
    assert!(md.contains(
        "| POST | `/api/y/{id}` | refusal (pinnable) | `server/rust-late.cjs` 503, after sign-in |"
    ));
    assert!(md.contains("- `/api/y/{id}`: HEAD, PATCH, OPTIONS"));
}

#[test]
fn recorded_facts_merge_every_stubs_lines() {
    let rec = recording(vec![
        serde_json::json!({"file": "server/rust-a.cjs", "fn": "refuseOwned", "lines": 1,
            "behind": {"/api/a": ["server/x.cjs:2", "server/x.cjs:1"]},
            "behind_methods": {"server/x.cjs:1": ["GET"]}}),
        serde_json::json!({"file": "server/rust-b.cjs", "fn": "refuseOwned", "lines": 1,
            "behind": {"/api/a": ["server/x.cjs:1"], "/api/b": ["server/y.cjs:5"]}}),
    ]);
    let f = recorded_facts(&rec);
    assert_eq!(f.behind["/api/a"], vec!["server/x.cjs:1", "server/x.cjs:2"]);
    assert_eq!(f.lines_for("POST", "/api/a"), vec!["server/x.cjs:2"]);
    assert_eq!(
        f.lines_for("HEAD", "/api/a"),
        vec!["server/x.cjs:1", "server/x.cjs:2"]
    );
    assert_eq!(f.lines_for("GET", "/api/b"), vec!["server/y.cjs:5"]);
}

/// The embedded recording against the pinned default-build manifest. The counts are an independent Python
/// mirror's over the same three files (tools/route-pins-method-gaps-mirror.py): 777 forwarded pairs over 133 rows,
/// 88 refusals, 0 switch-gated, 230 handler pairs (over-reported: a line naming no method counts for all), 459
/// named nowhere by the recording's own facts (a core tree names more; see route-pins-recheck).
#[test]
fn the_recording_and_the_pinned_manifest_give_the_mirrors_counts() {
    let rec = embedded().unwrap();
    let rows = parse_routes(ROUTES).unwrap();
    let manifest = Manifest::parse(MANIFEST).unwrap();
    let owns = |m: &str, p: &str| manifest.owns(m, p);
    let gaps = gaps(&rows, &owns, &rec, &recorded_facts(&rec));
    assert_eq!(
        totals(&gaps),
        GapTotals {
            gaps: 777,
            rows: 133,
            pinnable: 88,
            gated: 0,
            handler: 230,
            unnamed: 459
        }
    );
    // Every pinnable gap is a PinTable key (or a conflict there): the table the front would answer from covers it.
    let pins = PinTable::leaked(&rec, &manifest.front(&rec));
    for g in &gaps {
        if let Answer::Refused { gated: false, .. } = g.answer {
            let same = |k: &&crate::PinKey| {
                k.0 == g.method && !k.2 && normalised(&k.1) == normalised(&g.pattern)
            };
            assert!(
                pins.keys().any(|k| same(&k)) || pins.conflicts().iter().any(|k| same(&k)),
                "{} {} is pinnable but not in the pin table",
                g.method,
                g.pattern
            );
        }
    }
}
