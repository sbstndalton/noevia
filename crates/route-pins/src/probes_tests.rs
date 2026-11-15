#![allow(
    clippy::indexing_slicing,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic
)]
use super::*;

fn tree(files: &[(&str, &str)]) -> Tree {
    files
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn known(p: &Probe) -> (&str, Filter, &Test) {
    match &p.kind {
        ProbeKind::Known {
            file,
            filter,
            test,
            ..
        } => (file.as_str(), *filter, test),
        other => panic!("not known: {other:?} at {}", p.text),
    }
}

fn grep(syntax: Syntax, pattern: &str) -> Test {
    Test::Grep {
        syntax,
        pattern: pattern.into(),
        whole_line: false,
        invert: false,
    }
}

/// noevia df816a8a deploy/tools/assemble-release.sh: the helpers and the framing-suggest pairing block, verbatim
/// (lines 53, 651-662, 1756-1781 with the routes.toml half elided), plus the explicit-owner lines 1934/1956/2011.
const ASSEMBLER: &str = r#"code_lines() { grep -vE '^[[:space:]]*(//|/\*|\*|#)' "$1" 2>/dev/null || true; }
code_has() {
  [ -f "$1" ] || return 1
  local code
  code="$(awk '
    block { if (index($0, "*/")) block = 0; next }
    { line = $0; sub(/^[ \t]+/, "", line) }
    line ~ /^\/\// { next }
    line ~ /^\/\*/ { if (!index(line, "*/")) block = 1; next }
    { print }
  ' "$1")" || return 2
  grep -qE -e "$2" <<<"$code"
}
fs_core_owner=""; fs_rs_owner=""
grep -qF "require('./rust-chat-framing-suggest.cjs')" "$tree/core/server/index.cjs" 2>/dev/null && fs_core_owner=rust
if [ "$fs_rs_owner" = rust ]; then
  code_has "$tree/core/server/rust-chat-framing-suggest.cjs" "^const OWNED_ROUTES = Object[.]freeze[(]new Set[(][[]'POST /api/chat-framing/suggest'[]][)][)];$" \
    || die "framing suggestion ownership pairing: Core must refuse exactly this POST"
  ! code_has "$tree/core/server/routes/chat-framing.cjs" 'framing[.]suggest[(]' \
    || die "framing suggestion ownership pairing: Core still carries the public suggestion handler"
  fs_index="$(code_lines "$tree/core/server/index.cjs")"
  grep -qE 'chatFramingSuggestBridge\(req, res\)' <<<"$fs_index" || die "framing suggestion ownership pairing: missing bridge mount"
fi
ex_core="$tree/core/server"
  ce_loaded="$(core_requires "$ex_core/index.cjs" ./rust-chat-native.cjs)"
  code_has "$ex_core/index.cjs" 'codeEngineBridge[(]req, res[)]' \
  route_at="$(code_lines "$index" | grep -n 'await importRoutes(' | head -1 | cut -d: -f1)"
grep -rqsF --include='*.rs' -e '"noevia-chat-delete-store/1"' "$tree/rs/crates/server-projects/src"
"#;

/// noevia df816a8a build/web-supervisor.sh lines 105 and 160 (a loop over its pairing table), verbatim.
const SUPERVISOR: &str = r#"grep -qF "require('./rust-diary.cjs')" "$PWD/server/index.cjs" 2>/dev/null && diary_core_owner=rust
  grep -qF "require('./$2')" <<<"$code"
"#;

#[test]
fn shell_words() {
    let t = tokens(r#"grep -qF "a \"b\" \$c $x${y}" 'q $z' 2>/dev/null && x=1; # c"#);
    assert_eq!(
        t,
        vec![
            Tok::Word(vec![Part::Lit("grep".into())]),
            Tok::Word(vec![Part::Lit("-qF".into())]),
            Tok::Word(vec![
                Part::Lit("a \"b\" $c ".into()),
                Part::Var("x".into()),
                Part::Var("y".into())
            ]),
            Tok::Word(vec![Part::Lit("q $z".into())]),
            Tok::Op(">".into()),
            Tok::Word(vec![Part::Lit("/dev/null".into())]),
            Tok::Op("&&".into()),
            Tok::Word(vec![Part::Lit("x=1".into())]),
            Tok::Op(";".into()),
        ]
    );
    let t = tokens(r#"x <<<"$(code_lines "$tree/core/a b")" | y"#);
    assert_eq!(t[1], Tok::Op("<<<".into()));
    assert_eq!(
        t[2],
        Tok::Word(vec![
            Part::Lit(String::new()),
            Part::Subst(r#"code_lines "$tree/core/a b""#.into())
        ])
    );
    assert_eq!(t[3], Tok::Op("|".into()));
}

#[test]
fn assignments_resolve_once_and_refuse_two_values() {
    let vars =
        assignments("a=\"$tree/core\"\nb=\"$a/server\"\nlocal c=1\nc=2\nif x; then d=3; fi\n");
    let ctx = Ctx { vars: &vars };
    assert_eq!(
        ctx.text(&[Part::Var("b".into())], 0).as_deref(),
        Some("$tree/core/server")
    );
    assert_eq!(vars.get("c"), Some(&None));
    assert!(vars.get("d").is_some_and(Option::is_some));
    assert_eq!(ctx.text(&[Part::Var("nope".into())], 0), None);
}

#[test]
fn scan_reads_the_assembler_block() {
    let probes = scan("assemble-release.sh", ASSEMBLER);
    let lines: Vec<usize> = probes.iter().map(|p| p.line).collect();
    // The helpers' own bodies (lines 1, 2, 12) are not probes of core; `code_lines "$index" | grep` (27) reads a
    // helper's argument and names no core path; the rs grep (28) is elsewhere.
    assert_eq!(lines, vec![15, 17, 19, 22, 25, 26], "{probes:#?}");
    assert_eq!(
        known(&probes[0]),
        (
            "server/index.cjs",
            Filter::Raw,
            &grep(Syntax::Fixed, "require('./rust-chat-framing-suggest.cjs')")
        )
    );
    assert_eq!(
        known(&probes[1]),
        (
            "server/rust-chat-framing-suggest.cjs",
            Filter::CodeHas,
            &grep(
                Syntax::Extended,
                "^const OWNED_ROUTES = Object[.]freeze[(]new Set[(][[]'POST /api/chat-framing/suggest'[]][)][)];$"
            )
        )
    );
    assert_eq!(
        known(&probes[2]),
        (
            "server/routes/chat-framing.cjs",
            Filter::CodeHas,
            &grep(Syntax::Extended, "framing[.]suggest[(]")
        )
    );
    // The here-string reads a variable holding $(code_lines F).
    assert_eq!(
        known(&probes[3]),
        (
            "server/index.cjs",
            Filter::CodeLines,
            &grep(Syntax::Extended, "chatFramingSuggestBridge\\(req, res\\)")
        )
    );
    assert_eq!(
        known(&probes[4]),
        (
            "server/index.cjs",
            Filter::Raw,
            &Test::Requires {
                module: "./rust-chat-native.cjs".into()
            }
        )
    );
    assert_eq!(
        known(&probes[5]),
        (
            "server/index.cjs",
            Filter::CodeHas,
            &grep(Syntax::Extended, "codeEngineBridge[(]req, res[)]")
        )
    );
}

#[test]
fn scan_reads_the_supervisor() {
    let probes = scan("web-supervisor.sh", SUPERVISOR);
    assert_eq!(
        probes.len(),
        1,
        "the table loop's here-string of a local is not a core file: {probes:#?}"
    );
    assert_eq!(
        known(&probes[0]),
        (
            "server/index.cjs",
            Filter::Raw,
            &grep(Syntax::Fixed, "require('./rust-diary.cjs')")
        )
    );
}

#[test]
fn every_recorded_code_has_line_is_known() {
    let fixture = include_str!("../fixtures/noevia-core-probes-df816a8a.txt");
    let (mut n, mut computed) = (0, 0);
    for row in fixture.lines().filter(|l| !l.starts_with('#')) {
        let (_, text) = row.split_once('\t').expect("path:line<TAB>text");
        if !text.contains("code_has \"$tree/core/") {
            continue;
        }
        n += 1;
        let probes = scan("f", text);
        assert!(
            probes.iter().all(|p| p.file().is_some()),
            "{text}: {probes:#?}"
        );
        if !probes.iter().any(|p| {
            matches!(
                &p.kind,
                ProbeKind::Known {
                    filter: Filter::CodeHas,
                    ..
                }
            )
        }) {
            // Only a loop variable in the pattern (models.cjs "$primitive", project-store-client.cjs "$op").
            assert!(
                probes.iter().any(
                    |p| matches!(&p.kind, ProbeKind::Dynamic { why, .. } if why.contains("pattern"))
                ),
                "{text}"
            );
            computed += 1;
        }
    }
    assert_eq!(
        (n, computed),
        (86, 2),
        "the assembler's code_has probes of core at df816a8a"
    );
}

#[test]
fn filters_match_the_scripts() {
    let text =
        "a\n  // c1\n/* b1\n still\n*/ after\n  /* one */ x\n * star\n# hash\n\tcode\r\nlast";
    assert_eq!(filtered(text, Filter::Raw).len(), 10);
    // code_has: the block runs to the line holding */ (that line is dropped too); a one-line block is dropped.
    assert_eq!(
        filtered(text, Filter::CodeHas),
        vec!["a", " * star", "# hash", "\tcode\r", "last"]
    );
    // code_lines: drops // /* * # lines only (block bodies stay).
    assert_eq!(
        filtered(text, Filter::CodeLines),
        vec!["a", " still", "\tcode\r", "last"]
    );
    assert_eq!(filtered("x\n", Filter::Raw), vec!["x"]);
    assert!(filtered("", Filter::Raw).is_empty());
}

#[test]
fn answers_as_core_main_gives_them() {
    // Shapes of core 55e007d (bash on MS02 with the assembler's own helpers: A=0 B=1 C=0 D=0).
    let core = tree(&[
        (
            "server/rust-chat-framing-suggest.cjs",
            "// owned\nconst OWNED_ROUTES = Object.freeze(new Set(['POST /api/chat-framing/suggest']));\n",
        ),
        ("server/routes/chat-framing.cjs", "// framing.suggest( was here\nmodule.exports = {};\n"),
        (
            "server/index.cjs",
            "const x = require('./rust-chat-framing-suggest.cjs');\n  if (await chatFramingSuggestBridge(req, res)) return;\n",
        ),
    ]);
    let probes = scan("assemble-release.sh", ASSEMBLER);
    let got: Vec<Answer> = probes
        .iter()
        .take(4)
        .map(|p| answer(p, &core).unwrap())
        .collect();
    assert_eq!(
        got,
        vec![
            Answer::Match(true),
            Answer::Match(true),
            Answer::Match(false),
            Answer::Match(true)
        ]
    );
    assert_eq!(answer(&probes[4], &core), Some(Answer::Requires("no")));
    assert_eq!(answer(&probes[1], &Tree::new()), Some(Answer::Missing));
}

#[test]
fn requires_is_tokenized() {
    let m = "./m.cjs";
    for (text, want) in [
        ("const a = require('./m.cjs');", "yes"),
        ("const a = require ( \"./m.cjs\" );", "yes"),
        ("const a = require(`./m.cjs`);", "yes"),
        ("// require('./m.cjs')", "no"),
        ("const s = \"require('./m.cjs')\";", "no"),
        ("x.require('./m.cjs')", "no"),
        ("require(`./${m}.cjs`)", "no"),
        ("require('./m.cjs' + x)", "no"),
        ("require('./other.cjs')", "no"),
        ("const s = 'unterminated", "invalid"),
    ] {
        assert_eq!(requires_answer(text, m), Answer::Requires(want), "{text}");
    }
    assert!(matches!(
        requires_answer("require('.\\/m.cjs')", m),
        Answer::Unchecked(_)
    ));
}

#[test]
fn flips_name_the_probe_an_edit_changes() {
    let before = tree(&[
        (
            "server/rust-chat-framing-suggest.cjs",
            "const OWNED_ROUTES = Object.freeze(new Set(['POST /api/chat-framing/suggest']));\n",
        ),
        ("server/routes/chat-framing.cjs", "module.exports = {};\n"),
        (
            "server/index.cjs",
            "require('./rust-chat-framing-suggest.cjs');\nchatFramingSuggestBridge(req, res);\n",
        ),
    ]);
    let probes = scan("assemble-release.sh", ASSEMBLER);
    assert_eq!(flips(&probes, &before, &before), Effect::default());

    // A function train that also took the OWNED_ROUTES line and the bridge mount.
    let mut after = before.clone();
    after.insert(
        "server/rust-chat-framing-suggest.cjs".into(),
        "module.exports = {};\n".into(),
    );
    after.insert(
        "server/index.cjs".into(),
        "require('./rust-chat-framing-suggest.cjs');\n".into(),
    );
    let e = flips(&probes, &before, &after);
    let at: Vec<(usize, Answer, Answer)> = e
        .flips
        .iter()
        .map(|f| (f.probe.line, f.before.clone(), f.after.clone()))
        .collect();
    assert_eq!(
        at,
        vec![
            (17, Answer::Match(true), Answer::Match(false)),
            (22, Answer::Match(true), Answer::Match(false))
        ]
    );
    assert!(e.unchecked.is_empty() && !e.clean());
    let md = report(&e);
    assert!(md.contains("| assemble-release.sh:17 | `server/rust-chat-framing-suggest.cjs` | match | no match |"), "{md}");

    // An edit the probes do not see (a comment line) is clean; a negated probe starting to match is a flip.
    let mut quiet = before.clone();
    quiet.insert(
        "server/index.cjs".into(),
        "require('./rust-chat-framing-suggest.cjs');\n// x\nchatFramingSuggestBridge(req, res);\n"
            .into(),
    );
    assert!(flips(&probes, &before, &quiet).clean());
    let mut handler = before.clone();
    handler.insert(
        "server/routes/chat-framing.cjs".into(),
        "const r = framing.suggest(x);\n".into(),
    );
    let e = flips(&probes, &before, &handler);
    assert_eq!(e.flips.len(), 1);
    assert_eq!(e.flips[0].probe.line, 19);
    // Deleting the stub file: the probe reads no file.
    let mut gone = before.clone();
    gone.remove("server/rust-chat-framing-suggest.cjs");
    assert_eq!(
        flips(&probes, &before, &gone).flips[0].after,
        Answer::Missing
    );
}

#[test]
fn undecided_and_computed_probes() {
    let script = "code_has \"$tree/core/a.cjs\" '\\bword'\ngrep -qF \"$marker\" \"$tree/core/a.cjs\"\ngrep -qi x \"$tree/core/a.cjs\"\n";
    let probes = scan("s", script);
    assert_eq!(probes.len(), 3);
    let before = tree(&[("a.cjs", "word\n")]);
    let after = tree(&[("a.cjs", "other\n")]);
    let e = flips(&probes, &before, &after);
    assert!(e.flips.is_empty());
    assert_eq!(
        e.unchecked.len(),
        1,
        "an unsupported pattern on a changed file blocks"
    );
    assert_eq!(
        e.dynamic.iter().map(|p| p.line).collect::<Vec<_>>(),
        vec![2, 3]
    );
    assert!(!e.clean());
    // Unchanged file: nothing is read.
    assert_eq!(flips(&probes, &before, &before), Effect::default());
    let md = report(&e);
    assert!(md.contains("- UNCHECKED s:1"), "{md}");
    assert!(
        md.contains("- COMPUTED (blocks; check by hand) s:3 (grep option -i)"),
        "{md}"
    );
}

#[test]
fn grep_flags() {
    let t = tree(&[("a", "abc\nxyz\n")]);
    let one = |line: &str| scan("s", line).remove(0);
    assert_eq!(
        answer(&one("grep -qx 'abc' \"$tree/core/a\""), &t),
        Some(Answer::Match(true))
    );
    assert_eq!(
        answer(&one("grep -qx 'ab' \"$tree/core/a\""), &t),
        Some(Answer::Match(false))
    );
    assert_eq!(
        answer(&one("grep -qxF 'xyz' \"$tree/core/a\""), &t),
        Some(Answer::Match(true))
    );
    assert_eq!(
        answer(&one("grep -qv 'abc' \"$tree/core/a\""), &t),
        Some(Answer::Match(true))
    );
    assert_eq!(
        answer(&one("grep -q -e 'b.c' \"$tree/core/a\""), &t),
        Some(Answer::Match(true))
    );
    assert_eq!(
        answer(&one("grep -q 'a\\|q' \"$tree/core/a\""), &t),
        Some(Answer::Match(true))
    );
    assert_eq!(
        answer(&one("grep -qE 'a|q' \"$tree/core/a\""), &t),
        Some(Answer::Match(true))
    );
    assert_eq!(
        answer(&one("grep -q 'a|q' \"$tree/core/a\""), &t),
        Some(Answer::Match(false))
    );
    assert_eq!(
        answer(&one("code_lines \"$tree/core/a\" | grep -q 'xyz'"), &t),
        Some(Answer::Match(true))
    );
}

#[test]
fn scan_noevia_reads_both_scripts() {
    let n = tree(&[
        (SCRIPTS[0], ASSEMBLER),
        (SCRIPTS[1], SUPERVISOR),
        ("other.sh", "grep -q x \"$tree/core/a\"\n"),
    ]);
    let probes = scan_noevia(&n);
    assert_eq!(probes.len(), 7);
    assert!(probes.iter().all(|p| SCRIPTS.contains(&p.script.as_str())));
}

#[test]
fn code_body_and_evaluated_modules() {
    // noevia df816a8a assemble-release.sh:2121 (the embedding admin guard probe) and an evaluator helper, verbatim
    // but for the leading `{ [ … ] &&` of the first.
    let script = "ex_core=\"$tree/core/server\"\n    grep -qF \"require('./rust-embedding-admin.cjs').refuseOwned(req, res\" <<<\"$(code_body \"$ex_core/index.cjs\")\"; } \\\nlv=\"$(lease_core_version \"$tree/core/server/model-lease.cjs\")\"\n";
    let probes = scan("assemble-release.sh", script);
    assert_eq!(probes.len(), 2, "{probes:#?}");
    assert_eq!(
        known(&probes[0]),
        (
            "server/index.cjs",
            Filter::CodeBody,
            &grep(
                Syntax::Fixed,
                "require('./rust-embedding-admin.cjs').refuseOwned(req, res"
            )
        )
    );
    assert_eq!(
        known(&probes[1]),
        (
            "server/model-lease.cjs",
            Filter::Raw,
            &Test::Evaluated {
                helper: "lease_core_version".into()
            }
        )
    );
    // Removing the guard flips the code_body probe; any edit of an evaluated module is undecided (blocks).
    let before = tree(&[
        (
            "server/index.cjs",
            "  if (require('./rust-embedding-admin.cjs').refuseOwned(req, res, x)) return;\n",
        ),
        ("server/model-lease.cjs", "module.exports = { V: 1 };\n"),
    ]);
    let mut after = before.clone();
    after.insert("server/index.cjs".into(), "\n".into());
    after.insert(
        "server/model-lease.cjs".into(),
        "module.exports = { V: 2 };\n".into(),
    );
    let e = flips(&probes, &before, &after);
    assert_eq!(e.flips.len(), 1);
    assert_eq!(e.flips[0].probe.line, 2);
    assert_eq!(e.unchecked.len(), 1);
    assert!(e.unchecked[0].1.contains("lease_core_version"));
}

#[test]
fn code_body_stops_at_a_rust_test_module() {
    let text = "a\n// c\n#[cfg(test)]\n#[allow(x)]\n\npub(crate) mod tests {\nb\n";
    assert_eq!(filtered(text, Filter::CodeBody), vec!["a"]);
    // #[cfg(test)] before something else: that line is kept and output goes on.
    let text = "a\n#[cfg(test)]\nfn f() {}\nb\n";
    assert_eq!(
        filtered(text, Filter::CodeBody),
        vec!["a", "fn f() {}", "b"]
    );
    assert_eq!(
        filtered(text, Filter::CodeHas),
        vec!["a", "#[cfg(test)]", "fn f() {}", "b"]
    );
    for (l, want) in [
        ("mod x", true),
        ("pub mod x", true),
        ("pub(crate) mod\tx", true),
        ("pub(Crate) mod x", false),
        ("module x", false),
        ("pubmod x", false),
    ] {
        assert_eq!(is_mod_line(l), want, "{l}");
    }
    assert!(
        is_evaluator("auto_roles_core_owner")
            && is_evaluator("project_routes_core")
            && !is_evaluator("code_has")
    );
}

#[test]
fn review_fixes_continuations_patterns_helpers() {
    // A trailing `\` (the assembler's continued `grep … FILE \`) leaves one known probe, not "several files".
    let p = scan("s", "grep -qF 'x' \"$tree/core/a\" 2>/dev/null \\");
    assert_eq!(known(&p[0]), ("a", Filter::Raw, &grep(Syntax::Fixed, "x")));
    // Several -e patterns: any of them.
    let p = scan("s", "grep -qF -e 'A' -e 'B' \"$tree/core/a\"");
    assert_eq!(known(&p[0]).2, &grep(Syntax::Fixed, "A\nB"));
    assert_eq!(
        answer(&p[0], &tree(&[("a", "xBx\n")])),
        Some(Answer::Match(true))
    );
    // move_capability of a core module is evaluated (blocks on an edit); of rs it is elsewhere.
    let p = scan("s", "move_capability \"$tree/core/server/rust-diary.cjs\" X y\nmove_capability \"$tree/rs/x.rs\" F y\n");
    assert_eq!(p.len(), 1);
    assert_eq!(
        known(&p[0]).2,
        &Test::Evaluated {
            helper: "move_capability".into()
        }
    );
    // A probe of no known file is listed when anything changed, without blocking.
    let p = scan(
        "s",
        "for f in x; do code_has \"$f\" 'y' && echo core; done\n",
    );
    assert_eq!(p.len(), 1);
    let (b, a) = (tree(&[("a", "1\n")]), tree(&[("a", "2\n")]));
    let e = flips(&p, &b, &a);
    assert_eq!((e.unresolved.len(), e.clean()), (1, true));
    assert!(report(&e).contains("- no known file (read with the pairing block) s:1"));
    assert_eq!(flips(&p, &b, &b), Effect::default());
}

/// Review G of p20: bash's here-string of a command substitution. Checked with bash 5.3.9 and GNU grep 3.12 on MS02
/// (each probe of this test too, over the same file):
/// `grep -qv x <<<"$(printf '')"` is 0 (one empty line), `grep -qv x "$empty_file"` is 1 (no line),
/// `grep -c '' <<<"$(printf 'a\n\n\n')"` is 1 (trailing empty lines gone), `printf 'a\n\n\n' | grep -c ''` is 3.
#[test]
fn here_strings_drop_trailing_empty_lines_and_never_read_nothing() {
    assert_eq!(here_lines(vec![]), vec![""]);
    assert_eq!(here_lines(vec!["", ""]), vec![""]);
    assert_eq!(here_lines(vec!["a", "", ""]), vec!["a"]);
    assert_eq!(here_lines(vec!["", "a"]), vec!["", "a"]);
    let script = "grep -qv 'x' <<<\"$(code_lines \"$tree/core/a\")\"\n\
                  grep -qv 'x' \"$tree/core/a\"\n\
                  code_lines \"$tree/core/a\" | grep -qv 'x'\n\
                  code_has \"$tree/core/a\" '^$'\n\
                  grep -qx '' <<<\"$(cat \"$tree/core/a\")\"\n";
    let p = scan("s", script);
    assert_eq!(p.len(), 5);
    let here: Vec<bool> = p
        .iter()
        .map(|p| matches!(p.kind, ProbeKind::Known { here: true, .. }))
        .collect();
    assert_eq!(here, vec![true, false, false, true, true]);
    // Only comment lines: code_lines keeps nothing.
    let comments = tree(&[("a", "// one\n// two\n")]);
    let got: Vec<Option<Answer>> = p.iter().map(|p| answer(p, &comments)).collect();
    assert_eq!(
        got,
        vec![
            Some(Answer::Match(true)),  // one empty line, not x
            Some(Answer::Match(true)),  // the raw comment lines hold no x
            Some(Answer::Match(false)), // the pipe carries no line
            Some(Answer::Match(true)),  // code_has' awk printed nothing: one empty line matches ^$
            Some(Answer::Match(false)), // cat keeps the comment lines: none is empty
        ]
    );
}

/// noevia df816a8a build/web-supervisor.sh, verbatim: line 318 (a one-line marker read), 326-332 + 348-352 (a
/// helper whose program reads "$1", and its caller), 423-433 (a program spanning lines that reads its argument) and
/// 529-530 (the argument through a variable).
const SUPERVISOR_NODE: &str = r###"machines_core_owner="$(node -e "try { const m = require('./server/rust-inference-machines.cjs'); if (m.MACHINES_CLIENT_MARKER === 'noevia-inference-machines-client/1') process.stdout.write('rust'); } catch {}" 2>/dev/null || true)"
auto_roles_core_owner() {
  [ -f "$1" ] || { echo none; return; }
  command -v node >/dev/null 2>&1 || { echo invalid; return; }
  local auto_roles_bound="timeout -k 2 10"
  command -v timeout >/dev/null 2>&1 || { echo invalid; return; }
  $auto_roles_bound node -e '
    const fs = require("node:fs"), vm = require("node:vm");
    process.stdout.write(value === "rust-auto-roles-write" && markers.length === 1 ? "rust" : "invalid");
  ' "$1" 2>/dev/null || echo invalid
}
auto_roles_write_owner="$(auto_roles_core_owner "$PWD/server/rust-auto-roles-write.cjs")"
auto_roles_write_front=none
source_startup_core=none
if [ -f "$PWD/server/rust-source-startup.cjs" ]; then
  source_startup_core="$(timeout -k 2 10 node -e '
    const fs=require("node:fs"),vm=require("node:vm");
    try {
      const src=fs.readFileSync(process.argv[1],"utf8");
      const value=vm.runInNewContext("const module={exports:{}};"+src+"\nmodule.exports.RUST_SOURCE_STARTUP_OWNED",{}, {timeout:2000});
      process.stdout.write(value === "rust-source-startup-v1" ? "v1" : "invalid");
    } catch { process.stdout.write("invalid"); }
  ' "$PWD/server/rust-source-startup.cjs" 2>/dev/null)" || source_startup_core=invalid
fi
source_client_file="$PWD/server/project-store-client.cjs"
source_client_marker="$(node -e 'const c=require(process.argv[1]); if(c.SOURCE_JOBS_CLIENT_MARKER) process.stdout.write(c.SOURCE_JOBS_CLIENT_MARKER)' "$source_client_file" 2>/dev/null || true)"
"###;

fn loads(file: &str) -> ProbeKind {
    ProbeKind::Known {
        file: file.into(),
        filter: Filter::Raw,
        here: false,
        test: Test::Loads {
            via: "node -e".into(),
        },
    }
}

#[test]
fn node_programs_load_core_modules() {
    let p = scan("build/web-supervisor.sh", SUPERVISOR_NODE);
    let got: Vec<(usize, &ProbeKind)> = p.iter().map(|p| (p.line, &p.kind)).collect();
    let evaluated = ProbeKind::Known {
        file: "server/rust-auto-roles-write.cjs".into(),
        filter: Filter::Raw,
        here: false,
        test: Test::Evaluated {
            helper: "auto_roles_core_owner".into(),
        },
    };
    assert_eq!(
        got,
        vec![
            (12, &evaluated),
            (1, &loads("server/rust-inference-machines.cjs")),
            (16, &loads("server/rust-source-startup.cjs")),
            (26, &loads("server/project-store-client.cjs")),
        ]
    );
    // The helper's own `node -e … "$1"` (line 7) and `command -v node` (line 4) are no probes.
    assert!(p.iter().all(|p| p.line != 7 && p.line != 4));
    // In the assembler a `require('./server/…')` is relative to an unknown working directory: not read.
    let line1 = SUPERVISOR_NODE.lines().next().unwrap();
    assert!(scan("deploy/tools/assemble-release.sh", line1).is_empty());
    // `--eval`, `-p`, a double-quoted program with `\"` inside, a comment line, a bare-word program.
    let p = scan(
        "build/web-supervisor.sh",
        "x=\"$(node --eval \"require('./server/a.cjs'); \\\" \" 2>/dev/null)\"\n\
         # node -e \"require('./server/b.cjs')\"\n\
         node -p 'require(process.argv[1]).X' \"$PWD/server/c.cjs\"\n\
         node -e \"$prog\"\n\
         node -e x \"$PWD/server/d.cjs\"\n",
    );
    let got: Vec<(usize, &ProbeKind)> = p.iter().map(|p| (p.line, &p.kind)).collect();
    assert_eq!(
        got,
        vec![(1, &loads("server/a.cjs")), (3, &loads("server/c.cjs"))]
    );
    // A computed argument of a core-reading line is listed.
    let p = scan(
        "build/web-supervisor.sh",
        "node -e 'require(process.argv[1])' \"$core_dir/x.cjs\"\n",
    );
    assert!(matches!(
        p.as_slice(),
        [Probe {
            kind: ProbeKind::Dynamic { file: None, .. },
            ..
        }]
    ));
}

#[test]
fn a_loaded_module_blocks_on_any_file_it_requires() {
    let p = scan("build/web-supervisor.sh", SUPERVISOR_NODE);
    let base = tree(&[
        (
            "server/rust-inference-machines.cjs",
            "const h = require('./machines-helper.cjs');\nmodule.exports = { MACHINES_CLIENT_MARKER: h.M };\n",
        ),
        ("server/machines-helper.cjs", "module.exports = { M: 'a' };\n"),
        ("server/other.cjs", "1\n"),
        ("server/rust-source-startup.cjs", "module.exports = {};\n"),
    ]);
    // An unrelated file: nothing.
    let mut after = base.clone();
    after.insert("server/other.cjs".into(), "2\n".into());
    assert!(flips(&p, &base, &after).clean());
    // The helper the machines module requires: that probe is undecided (blocks), the others are not read.
    let mut after = base.clone();
    after.insert(
        "server/machines-helper.cjs".into(),
        "module.exports = { M: 'b' };\n".into(),
    );
    let e = flips(&p, &base, &after);
    assert_eq!(e.unchecked.len(), 1);
    assert_eq!(e.unchecked[0].0.line, 1);
    assert_eq!(e.unchecked[0].1, "node -e loads the module and its requires");
    assert!(e.flips.is_empty() && !e.clean());
    // Deleting a loaded module: undecided before, "no file" after: still blocks, as unchecked.
    let mut after = base.clone();
    after.remove("server/rust-source-startup.cjs");
    let e = flips(&p, &base, &after);
    assert_eq!(
        e.unchecked.iter().map(|(p, _)| p.line).collect::<Vec<_>>(),
        vec![16]
    );
    // The helper a deleted require pointed at is still read from the tree before.
    let mut after = base.clone();
    after.insert(
        "server/rust-inference-machines.cjs".into(),
        "module.exports = { MACHINES_CLIENT_MARKER: 'a' };\n".into(),
    );
    after.remove("server/machines-helper.cjs");
    assert_eq!(flips(&p, &base, &after).unchecked.len(), 1);
}
