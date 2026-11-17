#![allow(clippy::indexing_slicing, clippy::expect_used, clippy::unwrap_used)]
use super::*;
use crate::{Assessment, Verdict};

fn tree(files: &[(&str, &str)]) -> Tree {
    files
        .iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect()
}

fn verdict(file: &str, function: &str) -> Assessment {
    Assessment {
        file: file.to_string(),
        function: function.to_string(),
        lines: 0,
        refusals: 1,
        pairing: Vec::new(),
        mentions: Vec::new(),
        verdict: Verdict::DeleteFunction {
            other_importers: vec!["server/connectors.cjs".to_string()],
        },
    }
}

const STUB: &str = "server/rust-files-x.cjs";
const TEST: &str = "server/rust-files-x.test.cjs";

const STUB_TEXT: &str = concat!(
    "'use strict';\n",
    "// The front owns the writes.\n",
    "const ROUTES = Object.freeze({\n",
    "  '/api/x/connect': 'POST',\n",
    "});\n",
    "const ROUTE_REFUSAL = Object.freeze({ error: 'X is owned by the Rust front.', code: 'RUST_X_OWNED' });\n",
    "const TABLE = 'tool_policies';\n",
    "\n",
    "/** Whether `method` on the exact `pathname` is the front's. */\n",
    "function owned(method, pathname) {\n",
    "  return Object.hasOwn(ROUTES, pathname) && ROUTES[pathname] === method;\n",
    "}\n",
    "\n",
    "function refuseOwned(req, res, { parseRequestUrl, json }) {\n",
    "  const url = parseRequestUrl(req, `http://${req.headers.host || 'localhost'}`) || parseRequestUrl(req);\n",
    "  if (!url || !owned(req.method, url.pathname)) return false;\n",
    "  json(res, 503, ROUTE_REFUSAL);\n",
    "  return true;\n",
    "}\n",
    "\n",
    "module.exports = { ROUTES, ROUTE_REFUSAL, TABLE, owned, refuseOwned };\n",
);

const STUB_AFTER: &str = concat!(
    "'use strict';\n",
    "// The front owns the writes.\n",
    "const ROUTES = Object.freeze({\n",
    "  '/api/x/connect': 'POST',\n",
    "});\n",
    "const ROUTE_REFUSAL = Object.freeze({ error: 'X is owned by the Rust front.', code: 'RUST_X_OWNED' });\n",
    "const TABLE = 'tool_policies';\n",
    "\n",
    "/** Whether `method` on the exact `pathname` is the front's. */\n",
    "function owned(method, pathname) {\n",
    "  return Object.hasOwn(ROUTES, pathname) && ROUTES[pathname] === method;\n",
    "}\n",
    "\n",
    "module.exports = { ROUTES, ROUTE_REFUSAL, TABLE, owned };\n",
);

const INDEX_TEXT: &str = concat!(
    "'use strict';\n",
    "const connectors = require('./connectors.cjs');\n",
    "async function handleRequestInner(req, res) {\n",
    "  if (require('./rust-files-x.cjs').refuseOwned(req, res, { parseRequestUrl, json })) return;\n",
    "  if (require('./rust-other.cjs').refuseOwned(req, res, { parseRequestUrl, json })) return;\n",
    "  return connectors.handle(req, res);\n",
    "}\n",
);

const INDEX_AFTER: &str = concat!(
    "'use strict';\n",
    "const connectors = require('./connectors.cjs');\n",
    "async function handleRequestInner(req, res) {\n",
    "  if (require('./rust-other.cjs').refuseOwned(req, res, { parseRequestUrl, json })) return;\n",
    "  return connectors.handle(req, res);\n",
    "}\n",
);

const CONNECTORS: &str = concat!(
    "'use strict';\n",
    "const { TABLE } = require('./rust-files-x.cjs');\n",
    "function handle() { return TABLE; }\n",
    "module.exports = { handle };\n",
);

const TEST_TEXT: &str = concat!(
    "'use strict';\n",
    "const test = require('node:test');\n",
    "const assert = require('node:assert');\n",
    "const { ROUTES, ROUTE_REFUSAL, TABLE, owned, refuseOwned } = require('./rust-files-x.cjs');\n",
    "\n",
    "test('the table name', () => {\n",
    "  assert.equal(TABLE, 'tool_policies');\n",
    "});\n",
    "\n",
    "test('refuses the owned writes before auth', () => {\n",
    "  const res = {};\n",
    "  assert.equal(refuseOwned({ method: 'POST', headers: {} }, res, { parseRequestUrl: () => ({ pathname: '/api/x/connect' }), json: (r, s, b) => { r.s = s; r.b = b; } }), true);\n",
    "  assert.deepEqual(res.b, ROUTE_REFUSAL);\n",
    "});\n",
    "\n",
    "// The guard sits before authentication.\n",
    "test('index refuses it early', () => {\n",
    "  const src = require('node:fs').readFileSync(require.resolve('./index.cjs'), 'utf8');\n",
    "  assert.ok(src.indexOf(\"require('./rust-files-x.cjs').refuseOwned(\") > 0);\n",
    "});\n",
    "\n",
    "test('routes', () => {\n",
    "  assert.ok(owned('POST', '/api/x/connect'));\n",
    "  assert.ok(ROUTES);\n",
    "});\n",
);

const TEST_AFTER: &str = concat!(
    "'use strict';\n",
    "const test = require('node:test');\n",
    "const assert = require('node:assert');\n",
    "const { ROUTES, TABLE, owned } = require('./rust-files-x.cjs');\n",
    "\n",
    "test('the table name', () => {\n",
    "  assert.equal(TABLE, 'tool_policies');\n",
    "});\n",
    "\n",
    "test('routes', () => {\n",
    "  assert.ok(owned('POST', '/api/x/connect'));\n",
    "  assert.ok(ROUTES);\n",
    "});\n",
);

fn base() -> Tree {
    tree(&[
        (STUB, STUB_TEXT),
        (TEST, TEST_TEXT),
        (INDEX, INDEX_TEXT),
        ("server/connectors.cjs", CONNECTORS),
        (
            "server/rust-other.cjs",
            "'use strict';\nmodule.exports = { refuseOwned() { return false; } };\n",
        ),
    ])
}

fn one(t: &Tree) -> FnPlan {
    let plans = plan_functions(t, &[verdict(STUB, "refuseOwned")]);
    assert_eq!(plans.len(), 1);
    plans.into_iter().next().unwrap()
}

#[test]
fn plain_shape_plans_every_edit_and_applies_byte_exact() {
    let t = base();
    let p = one(&t);
    assert_eq!(p.manual, Vec::<String>::new());
    assert_eq!(p.stage, Stage::EditTests);
    assert!(p.mechanical());
    assert_eq!(p.dead_with_function, vec!["ROUTE_REFUSAL", "owned"]);
    // Only the guard named the stub in index.cjs: the pairing probe would read Node as the owner.
    assert!(!p.index_marker_kept);
    let shape: Vec<(&str, &str, usize, usize, usize)> = p
        .edits
        .iter()
        .map(|e| {
            (
                e.what,
                e.path.as_str(),
                e.start,
                e.before.len(),
                e.after.len(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        vec![
            ("definition", STUB, 14, 7, 0),
            ("export", STUB, 21, 1, 1),
            ("guard", INDEX, 4, 1, 0),
            ("test", TEST, 10, 12, 0),
            ("import", TEST, 4, 1, 1),
        ]
    );
    let after = apply_functions(&t, std::slice::from_ref(&p), &[Stage::EditTests]).unwrap();
    assert_eq!(after[STUB], STUB_AFTER);
    assert_eq!(after[INDEX], INDEX_AFTER);
    assert_eq!(after[TEST], TEST_AFTER);
    assert_eq!(after["server/connectors.cjs"], CONNECTORS);
    assert_eq!(
        check_functions(&t, &after, std::slice::from_ref(&p)),
        Vec::new()
    );
    // Another stage: nothing changes.
    assert_eq!(apply_functions(&t, &[p], &[Stage::Plain]).unwrap(), t);
}

#[test]
fn check_names_what_is_left() {
    let t = base();
    let p = one(&t);
    let problems = check_functions(&t, &t, &[p]);
    assert_eq!(
        problems,
        vec![
            FnProblem::StillInStub {
                file: STUB.into(),
                function: "refuseOwned".into(),
                line: 14
            },
            FnProblem::StillInStub {
                file: STUB.into(),
                function: "refuseOwned".into(),
                line: 21
            },
            FnProblem::StillCalled {
                file: STUB.into(),
                function: "refuseOwned".into(),
                at: format!("{INDEX}:4")
            },
            FnProblem::TestStillNames {
                file: STUB.into(),
                function: "refuseOwned".into(),
                test: TEST.into()
            },
        ]
    );
}

#[test]
fn no_test_edits_is_stage_one() {
    let mut t = base();
    t.remove(TEST);
    let p = one(&t);
    assert_eq!(p.stage, Stage::Plain);
    assert!(p.mechanical());
    let after = apply_functions(&t, std::slice::from_ref(&p), &[Stage::Plain]).unwrap();
    assert_eq!(after[STUB], STUB_AFTER);
    assert_eq!(check_functions(&t, &after, &[p]), Vec::new());
}

#[test]
fn removing_the_guard_alone_would_strand_the_stub() {
    // Nothing else requires the stub: the post-check names it (classify would not have said "delete function").
    let mut t = base();
    t.insert(
        "server/connectors.cjs".into(),
        "'use strict';\nmodule.exports = { handle() {} };\n".into(),
    );
    let p = one(&t);
    let after = apply_functions(&t, std::slice::from_ref(&p), &[Stage::EditTests]).unwrap();
    assert!(check_functions(&t, &after, &[p]).contains(&FnProblem::Stranded { file: STUB.into() }));
}

fn manual_of(t: &Tree) -> Vec<String> {
    one(t).manual
}

#[test]
fn uses_that_stay_make_it_manual() {
    // Code inside the stub that stays calls it.
    let mut t = base();
    t.insert(
        STUB.into(),
        STUB_TEXT.replace(
            "module.exports",
            "function wrap(req, res, deps) { return refuseOwned(req, res, deps); }\nmodule.exports",
        ),
    );
    assert_eq!(
        manual_of(&t),
        vec![format!("{STUB}:21: refuseOwned is used by code that stays")]
    );
    // Another production file calls it through a binding.
    let mut t = base();
    t.insert(
        "server/connectors.cjs".into(),
        format!("{CONNECTORS}const stub = require('./rust-files-x.cjs');\nfunction pre(q, s, d) {{ return stub.refuseOwned(q, s, d); }}\n"),
    );
    assert_eq!(
        manual_of(&t),
        vec!["server/connectors.cjs:6: calls refuseOwned through `stub`".to_string()]
    );
    // A destructured import of it, or a guard of another shape.
    let mut t = base();
    t.insert(
        "server/connectors.cjs".into(),
        CONNECTORS.replace("{ TABLE }", "{ TABLE, refuseOwned }"),
    );
    assert_eq!(
        manual_of(&t),
        vec!["server/connectors.cjs:2: names refuseOwned with the stub".to_string()]
    );
    let mut t = base();
    t.insert(
        INDEX.into(),
        INDEX_TEXT.replace(
            "if (require('./rust-files-x.cjs').refuseOwned(req, res, { parseRequestUrl, json })) return;",
            "if (require(\"./rust-files-x.cjs\").refuseOwned(req, res, { parseRequestUrl, json })) return;",
        ),
    );
    let m = manual_of(&t);
    assert_eq!(
        m,
        vec![format!("{INDEX}:4: names refuseOwned with the stub")]
    );
    assert!(!one(&t).mechanical());
}

#[test]
fn exports_that_are_not_plain_make_it_manual() {
    let mut t = base();
    t.insert(
        STUB.into(),
        STUB_TEXT.replace(
            "module.exports = { ROUTES, ROUTE_REFUSAL, TABLE, owned, refuseOwned };",
            "module.exports = { refuseOwned: (a, b, c) => refuseOwned(a, b, c), TABLE };",
        ),
    );
    assert_eq!(
        manual_of(&t),
        vec![format!(
            "{STUB}:21: the export of refuseOwned is not a plain entry (or the only one)"
        )]
    );
    let mut t = base();
    t.insert(
        STUB.into(),
        STUB_TEXT.replace(
            "{ ROUTES, ROUTE_REFUSAL, TABLE, owned, refuseOwned }",
            "{ refuseOwned }",
        ),
    );
    assert_eq!(
        manual_of(&t),
        vec![format!(
            "{STUB}:21: the export of refuseOwned is not a plain entry (or the only one)"
        )]
    );
    // Not exported at all, or declared twice.
    let mut t = base();
    t.insert(STUB.into(), STUB_TEXT.replace(", refuseOwned }", " }"));
    assert_eq!(
        manual_of(&t),
        vec![format!("{STUB}: no export of refuseOwned found")]
    );
    let mut t = base();
    t.insert(
        STUB.into(),
        format!("{STUB_TEXT}function refuseOwned() {{}}\n"),
    );
    assert_eq!(
        manual_of(&t)[0],
        format!("{STUB}: 2 top-level declarations of refuseOwned")
    );
}

#[test]
fn multi_line_exports_and_member_exports() {
    let multi = STUB_TEXT.replace(
        "module.exports = { ROUTES, ROUTE_REFUSAL, TABLE, owned, refuseOwned };\n",
        "module.exports = {\n  ROUTES,\n  refuseOwned,\n  TABLE,\n};\n",
    );
    let mut t = base();
    t.insert(STUB.into(), multi);
    let p = one(&t);
    let e = p.edits.iter().find(|e| e.what == "export").unwrap();
    assert_eq!(
        e.after,
        vec!["module.exports = {", "  ROUTES,", "  TABLE,", "};"]
    );
    let member = STUB_TEXT.replace(
        "module.exports = { ROUTES, ROUTE_REFUSAL, TABLE, owned, refuseOwned };\n",
        "module.exports = { ROUTES, TABLE };\nmodule.exports.refuseOwned = refuseOwned;\n",
    );
    let mut t = base();
    t.insert(STUB.into(), member);
    let p = one(&t);
    let e = p.edits.iter().find(|e| e.what == "export").unwrap();
    assert_eq!((e.start, e.after.len()), (22, 0));
}

#[test]
fn arrow_definitions_and_comment_blocks_go_with_it() {
    let text = concat!(
        "'use strict';\n",
        "const PATH = '/api/x';\n",
        "\n",
        "/**\n",
        " * Runs before authentication (index.cjs).\n",
        " */\n",
        "const refuseOwned = (req, res, { json }) => {\n",
        "  if (req.url !== PATH) return false;\n",
        "  json(res, 503, { error: '}' });\n",
        "  return true;\n",
        "};\n",
        "\n",
        "module.exports = { PATH, refuseOwned };\n",
    );
    let mut t = base();
    t.insert(STUB.into(), text.into());
    t.remove(TEST);
    let p = one(&t);
    assert_eq!(p.manual, Vec::<String>::new());
    let d = p.edits.iter().find(|e| e.what == "definition").unwrap();
    assert_eq!((d.start, d.end()), (4, 12));
    let after = apply_functions(&t, &[p], &[Stage::Plain]).unwrap();
    assert_eq!(
        after[STUB],
        "'use strict';\nconst PATH = '/api/x';\n\nmodule.exports = { PATH };\n"
    );
}

#[test]
fn test_statements_that_cover_more_stay_manual() {
    // A test block naming another stub, and one using an export that stays.
    let mut t = base();
    t.insert(
        TEST.into(),
        TEST_TEXT.replace(
            "require('./rust-files-x.cjs').refuseOwned(\") > 0);",
            "require('./rust-files-x.cjs').refuseOwned(\") < src.indexOf(\"require('./rust-other.cjs')\"));",
        ),
    );
    assert_eq!(
        manual_of(&t),
        vec![format!("{TEST}:17: also covers rust-other.cjs")]
    );
    let mut t = base();
    t.insert(
        TEST.into(),
        TEST_TEXT.replace(
            "assert.deepEqual(res.b, ROUTE_REFUSAL);",
            "assert.ok(ROUTES[1] || TABLE);",
        ),
    );
    assert_eq!(
        manual_of(&t),
        vec![format!("{TEST}:10: also covers ROUTES, TABLE")]
    );
    // A top-level statement that is neither a test nor a helper.
    let mut t = base();
    t.insert(
        TEST.into(),
        format!("{TEST_TEXT}assert.equal(typeof refuseOwned, 'function');\n"),
    );
    assert_eq!(
        manual_of(&t),
        vec![format!(
            "{TEST}:26: a statement naming refuseOwned that is not a test or helper"
        )]
    );
}

#[test]
fn a_test_file_left_empty_is_manual() {
    let mut t = base();
    t.insert(
        TEST.into(),
        "'use strict';\nconst { refuseOwned } = require('./rust-files-x.cjs');\ntest('x', () => { refuseOwned(); });\n".into(),
    );
    assert_eq!(
        manual_of(&t),
        vec![format!(
            "{TEST}: the edit would leave no test (delete the file by hand)"
        )]
    );
}

#[test]
fn helpers_pull_in_their_users_and_bindings_stay_while_used() {
    let text = concat!(
        "'use strict';\n",
        "const test = require('node:test');\n",
        "const stub = require('./rust-files-x.cjs');\n",
        "const refuse = (method) => { const res = {}; return stub.refuseOwned({ method }, res, {}) ? res : null; };\n",
        "\n",
        "test('refused', () => {\n",
        "  refuse('POST');\n",
        "});\n",
        "\n",
        "test('table', () => {\n",
        "  test.ok(stub.TABLE);\n",
        "});\n",
    );
    let mut t = base();
    t.insert(TEST.into(), text.into());
    let p = one(&t);
    assert_eq!(p.manual, Vec::<String>::new());
    let after = apply_functions(&t, std::slice::from_ref(&p), &[Stage::EditTests]).unwrap();
    assert_eq!(
        after[TEST],
        concat!(
            "'use strict';\n",
            "const test = require('node:test');\n",
            "const stub = require('./rust-files-x.cjs');\n",
            "\n",
            "test('table', () => {\n",
            "  test.ok(stub.TABLE);\n",
            "});\n",
        )
    );
    assert_eq!(check_functions(&t, &after, &[p]), Vec::new());
}

#[test]
fn apply_refuses_stale_overlapping_and_manual_plans() {
    let t = base();
    let p = one(&t);
    // Another SHA: the guard line moved.
    let mut moved = t.clone();
    moved.insert(INDEX.into(), format!("// header\n{INDEX_TEXT}"));
    let e = apply_functions(&moved, std::slice::from_ref(&p), &[Stage::EditTests]).unwrap_err();
    assert!(
        e.contains("server/index.cjs:4 does not read as planned (guard)"),
        "{e}"
    );
    // Two plans editing the same lines.
    let e = apply_functions(&t, &[p.clone(), p.clone()], &[Stage::EditTests]).unwrap_err();
    assert!(e.contains("overlaps another edit"), "{e}");
    // A plan with a manual line.
    let mut m = p.clone();
    m.manual.push("x".into());
    assert!(apply_functions(&t, &[m], &[Stage::EditTests])
        .unwrap_err()
        .contains("not mechanical"));
    // Held plans never apply, even when asked for.
    let mut h = p;
    h.stage = Stage::Held("Diary");
    assert!(!h.mechanical());
}

#[test]
fn diary_stubs_are_held_and_broken_texts_manual() {
    let mut t = base();
    let diary = "server/rust-diary.cjs";
    t.insert(diary.into(), STUB_TEXT.into());
    let plans = plan_functions(&t, &[verdict(diary, "refuseOwned")]);
    assert!(matches!(plans[0].stage, Stage::Held(_)));
    assert!(!plans[0].mechanical());
    let mut t = base();
    t.insert(STUB.into(), format!("{STUB_TEXT}const broken = 'x;\n"));
    let m = manual_of(&t);
    assert_eq!(m.len(), 1);
    assert!(
        m[0].starts_with(&format!("{STUB}: does not lex: unterminated string")),
        "{m:?}"
    );
    // Other verdicts are not planned.
    let mut v = verdict(STUB, "refuseOwned");
    v.verdict = Verdict::DeleteFile;
    assert!(plan_functions(&base(), &[v]).is_empty());
}

#[test]
fn crlf_files_keep_their_line_ends() {
    let mut t = base();
    t.remove(TEST);
    t.insert(STUB.into(), STUB_TEXT.replace('\n', "\r\n"));
    let p = one(&t);
    let after = apply_functions(&t, &[p], &[Stage::Plain]).unwrap();
    assert_eq!(after[STUB], STUB_AFTER.replace('\n', "\r\n"));
}

#[test]
fn report_rows_and_details() {
    let t = base();
    let p = one(&t);
    let r = report(&[p]);
    assert!(r.contains("| `server/rust-files-x.cjs` | `refuseOwned` | 2 (edit tests) | yes | 5 | 0 | ROUTE_REFUSAL, owned | gone: retired line needed |"), "{r}");
    assert!(
        r.contains("- definition `server/rust-files-x.cjs`:14-20 (7 -> 0 lines)"),
        "{r}"
    );
    assert!(
        r.contains("- guard `server/index.cjs`:4-4 (1 -> 0 lines)"),
        "{r}"
    );
}

/// Core main 55e007d's real stub, its index.cjs require/guard shapes, a router naming it, and its test's imports,
/// refusal test and one bridge test, verbatim: the refusal test also covers the stub's route set (OWNED_ROUTES), so
/// the plan is manual on exactly that line and the rest is planned.
#[test]
fn real_shape_core_55e007d() {
    let stub = include_str!("../fixtures/fn-stub-core-55e007d.cjs.txt");
    let test_text = include_str!("../fixtures/fn-stub-test-core-55e007d.cjs.txt");
    let file = "server/rust-chat-framing-suggest.cjs";
    let index = concat!(
        "'use strict';\n",
        "const chatFramingSuggestBridge = require('./rust-chat-framing-suggest.cjs').createSuggestBridge({\n",
        "  secret, asUser, framing, workspace, json, readJson,\n",
        "});\n",
        "async function handleRequestInner(req, res) {\n",
        "  if (require('./routes/chat-framing.cjs').refuseOwnedPreferences(req, res, { parseRequestUrl, json })) return;\n",
        "  // And the framing suggestion's POST (chat port S4), with the front's loopback call for the lists and the decision.\n",
        "  if (require('./rust-chat-framing-suggest.cjs').refuseOwned(req, res, { parseRequestUrl, json })) return;\n",
        "  if (await chatFramingSuggestBridge(req, res)) return;\n",
        "}\n",
    );
    let router = "      if (req.method === 'POST') return json(res, 503, require('../rust-chat-framing-suggest.cjs').ROUTE_REFUSAL), true;\n";
    let t = tree(&[
        (file, stub),
        ("server/rust-chat-framing-suggest.test.cjs", test_text),
        (INDEX, index),
        ("server/routes/chat-framing.cjs", router),
    ]);
    let plans = plan_functions(&t, &[verdict(file, "refuseOwned")]);
    let p = &plans[0];
    assert_eq!(
        p.manual,
        vec!["server/rust-chat-framing-suggest.test.cjs:13: also covers OWNED_ROUTES".to_string()]
    );
    assert!(!p.mechanical());
    let d = p.edits.iter().find(|e| e.what == "definition").unwrap();
    assert_eq!((d.start, d.end()), (45, 52));
    assert!(d.before[0].starts_with("/** Runs before authentication"));
    let x = p.edits.iter().find(|e| e.what == "export").unwrap();
    assert_eq!(x.start, 87);
    assert_eq!(
        x.after,
        vec!["module.exports = { OWNED_ROUTES, ROUTE_REFUSAL, PATH, BRIDGE_PATH, MESSAGE_CAP, USER_CAP, PUBLIC_BODY_LIMIT, BRIDGE_BODY_LIMIT, owned, createSuggestBridge };"]
    );
    let g = p.edits.iter().find(|e| e.what == "guard").unwrap();
    assert_eq!(g.start, 8);
    // The bridge's require (line 2) keeps the assembler's index.cjs probe true after the guard goes.
    assert!(p.index_marker_kept);
    assert_eq!(p.dead_with_function, vec!["ROUTE_REFUSAL", "owned"]);
    // Splitting the refusal test by hand is the train's step; apply refuses until then.
    assert!(apply_functions(&t, &plans, &[Stage::Plain]).is_err());
}

/// Core has `server/chat-framing.cjs` and `server/routes/chat-framing.cjs`: a test of the other file with the same
/// name, even one naming a function of the same name, is not the stub's test.
#[test]
fn a_file_with_the_same_name_elsewhere_is_not_the_stub() {
    let stub = "server/routes/files-y.cjs";
    let other_test = concat!(
        "'use strict';\n",
        "const { refuseOwned, other } = require('./files-y.cjs');\n",
        "test('the other module', () => {\n",
        "  refuseOwned();\n",
        "});\n",
        "test('more', () => { other(); });\n",
    );
    let index = "'use strict';\nconst c = require('./connectors.cjs');\nfunction h(req, res) {\n  if (require('./routes/files-y.cjs').refuseOwned(req, res, { parseRequestUrl, json })) return;\n}\n";
    let t = tree(&[
        (stub, STUB_TEXT),
        (
            "server/files-y.cjs",
            "module.exports = { refuseOwned() {}, other() {} };\n",
        ),
        ("server/files-y.test.cjs", other_test),
        (INDEX, index),
        (
            "server/connectors.cjs",
            "const { TABLE } = require('./routes/files-y.cjs');\n",
        ),
    ]);
    let plans = plan_functions(&t, &[verdict(stub, "refuseOwned")]);
    let p = &plans[0];
    assert_eq!(p.manual, Vec::<String>::new());
    assert!(
        p.edits.iter().all(|e| e.path != "server/files-y.test.cjs"),
        "{:?}",
        p.edits
    );
    assert_eq!(p.stage, Stage::Plain);
    let after = apply_functions(&t, &plans, &[Stage::Plain]).unwrap();
    assert_eq!(after["server/files-y.test.cjs"], other_test);
    assert_eq!(check_functions(&t, &after, &plans), Vec::new());
}

#[test]
fn statements_split_by_depth_alone_and_non_plain_imports_are_manual() {
    // A declaration whose body is on the next line: editing only line 1 would leave broken JavaScript.
    let mut t = base();
    t.insert(
        STUB.into(),
        STUB_TEXT
            .replace(
                "function refuseOwned(req, res, { parseRequestUrl, json }) {\n",
                "const refuseOwned = (req, res, { parseRequestUrl, json }) =>\n  (() => {\n",
            )
            .replace(
                "  return true;\n}\n\nmodule",
                "  return true;\n  })();\n\nmodule",
            ),
    );
    let m = manual_of(&t);
    assert_eq!(
        m[0],
        format!("{STUB}: line 14: the declaration of refuseOwned does not end on its last line")
    );
    // A renamed entry in the test's import of the stub: never the whole import.
    let mut t = base();
    t.insert(
        TEST.into(),
        TEST_TEXT.replace(
            "const { ROUTES, ROUTE_REFUSAL, TABLE, owned, refuseOwned } = require",
            "const { TABLE: table, refuseOwned: refuse } = require",
        ),
    );
    assert_eq!(
        manual_of(&t),
        vec![format!(
            "{TEST}:4: the import of refuseOwned is not a plain entry"
        )]
    );
}

#[test]
fn check_names_an_edit_that_breaks_the_file() {
    let t = base();
    let mut after = t.clone();
    after.insert(
        STUB.into(),
        STUB_AFTER.replace("module.exports = {", "module.exports = {{"),
    );
    let p = one(&t);
    assert!(check_functions(&t, &after, &[p])
        .iter()
        .any(|x| matches!(x, FnProblem::Broken { path, .. } if path == STUB)));
}
