#![allow(clippy::indexing_slicing, clippy::expect_used, clippy::unwrap_used)]
use super::*;

fn code_text(text: &str) -> String {
    let l = lex(text);
    text.bytes()
        .enumerate()
        .map(|(i, b)| {
            if l.is_code(i) || b == b'\n' {
                b as char
            } else {
                '_'
            }
        })
        .collect()
}

#[test]
fn strings_comments_and_templates_are_not_code() {
    let t = "const a = 'x{'; // y(\nconst b = \"}\" /* ( */ + `t${ c({}) }u{`;\n";
    assert_eq!(
        code_text(t),
        "const a = ____; _____\nconst b = ___ _______ + ____ c({}) ____;\n"
    );
    let l = lex(t);
    assert_eq!(l.broken, None);
    assert_eq!(l.line_depth, vec![0, 0]);
    assert_eq!(l.line_end_depth, vec![0, 0]);
}

#[test]
fn regex_literals_are_skipped_where_an_operand_is_expected() {
    // A `/` after `(`, `=`, `return` or at the start is a regex; after a name or `)` it divides.
    let t = "const r = /[/{]+/g;\nif (x.match(/\\/(/)) return /}/;\nconst d = a / b / (c);\n";
    let l = lex(t);
    assert_eq!(l.broken, None);
    assert_eq!(
        code_text(t),
        "const r = ________;\nif (x.match(_____)) return ___;\nconst d = a / b / (c);\n"
    );
}

#[test]
fn depth_per_line_and_template_lines() {
    let t = "function f(a) {\n  return `x\n${a}\ny`;\n}\nf(1);\n";
    let l = lex(t);
    assert_eq!(l.broken, None);
    assert_eq!(l.lines(), 6);
    assert_eq!(l.line_depth, vec![0, 1, 2, 2, 1, 0]);
    assert_eq!(l.line_end_depth, vec![1, 2, 2, 1, 0, 0]);
    assert_eq!(l.statements(t), vec![(0, 4), (5, 5)]);
}

#[test]
fn statements_skip_comments_and_keep_blocks_whole() {
    let t = concat!(
        "'use strict';\n",
        "// a comment (\n",
        "/**\n",
        " * doc {\n",
        " */\n",
        "test('one', () => {\n",
        "  assert.ok(1);\n",
        "});\n",
        "\n",
        "const x = {\n",
        "  a: 1,\n",
        "};\n",
        "module.exports = { x };\n",
    );
    let l = lex(t);
    assert_eq!(l.broken, None);
    assert_eq!(l.statements(t), vec![(0, 0), (5, 7), (9, 11), (12, 12)]);
}

#[test]
fn matching_brace_ignores_brackets_in_literals() {
    let t = "function f() { const s = '}'; if (x) { return /}/; } }\nf();\n";
    let l = lex(t);
    let open = t.find('{').unwrap();
    let close = l.matching(t, open).unwrap();
    assert_eq!(close, t.find("}\n").unwrap());
    // Not a bracket, or a bracket inside a string: none.
    assert_eq!(l.matching(t, 0), None);
    assert_eq!(l.matching(t, t.find("'}'").unwrap() + 1), None);
}

#[test]
fn broken_texts_are_named() {
    for (t, want) in [
        ("const a = 'x;\n", "unterminated string"),
        ("/* open\n", "unterminated comment"),
        ("const a = `x\n", "unterminated template"),
        ("f());\n", "unbalanced `)`"),
        ("f(\n", "left open"),
        ("const r = /x\n", "unterminated regular expression"),
        ("const a = 'x\\\ny';\n", "line continuation"),
        ("f(]\n", "unbalanced `]`"),
    ] {
        let b = lex(t).broken.unwrap_or_default();
        assert!(b.contains(want), "{t:?}: {b:?}");
    }
}

#[test]
fn code_words_are_whole_identifiers_outside_literals() {
    let t = "refuseOwned(a);\nx.refuseOwned(b);\nrefuseOwnedRoute(c);\n'refuseOwned';\n// refuseOwned\nconst { refuseOwned } = y;\n";
    let l = lex(t);
    let hits: Vec<bool> = (0..l.lines())
        .map(|i| l.code_word_on_line(t, i, "refuseOwned"))
        .collect();
    assert_eq!(hits, vec![true, false, false, false, false, true]);
    assert_eq!(word_positions(t, 0, t.len(), "refuseOwned", true).len(), 5);
}

#[test]
fn line_of_maps_bytes_to_lines() {
    let t = "a\nbc\n\nd";
    let l = lex(t);
    assert_eq!(l.lines(), 4);
    assert_eq!(l.line_of(0), 0);
    assert_eq!(l.line_of(2), 1);
    assert_eq!(l.line_of(3), 1);
    assert_eq!(l.line_of(5), 2);
    assert_eq!(l.line_of(6), 3);
}
