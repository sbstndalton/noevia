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
            file, filter, test, ..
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
    let script = "a=\"$tree/core\"\nb=\"$a/server\"\nlocal c=1\nc=2\nif x; then d=3; fi\n";
    let vars = assignments(script);
    let all = all_assignments(script);
    let ctx = Ctx {
        vars: &vars,
        all: &all,
    };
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
        "for f in \"$@\"; do code_has \"$f\" 'y' && echo core; done\n",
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
    let computed = ProbeKind::Dynamic {
        file: None,
        why: "node runs a program computed at run time".into(),
    };
    assert_eq!(
        got,
        vec![
            (1, &loads("server/a.cjs")),
            (3, &loads("server/c.cjs")),
            (4, &computed),
        ]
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
    assert_eq!(
        e.unchecked[0].1,
        "node -e loads the module and its requires"
    );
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

/// noevia df816a8a deploy/tools/assemble-release.sh, verbatim: lines 1933-1934, 1943-1984 (the readers of the native
/// chat executor pairing) and 2062-2075 (a helper reading rust-model-writes.cjs into a value, and its caller).
const ASSEMBLER_READERS: &str = r###"ex_rs_src="$tree/rs/bins/noevia-server/src"
ex_core="$tree/core/server"
# ex_core_serves <path>: true when a Core server module (not a test, not a fixture) names the path as a quoted literal
# in code (captured first, as above).
ex_core_serves() { local f; for f in "$ex_core"/*.cjs "$ex_core"/*/*.cjs; do [ -f "$f" ] || continue; case "$f" in *.test.cjs | "$ex_core"/fixtures/*) continue ;; esac
  grep -qF -e "'$1'" -e "\"$1\"" <<<"$(code_body "$f")" && return 0; done; return 1; }
# ex_set_has <code> <NAME> <op>: true when `const NAME = new Set([...])` in the code lists 'op' (the list may wrap).
ex_set_has() { awk -v n="$2" -v op="'$3'" '
  !on && index($0, "const " n " = new Set([") == 1 { on = 1; buf = "" }
  on { buf = buf $0; if (index($0, "]")) { if (index(buf, op)) found = 1; exit } }
  END { exit !found }' <<<"$1"; }
# Native chat executor (noevia-rs#495/#500/#503 with noevia-core#369/#372/#374/#377).
if [ -f "$ex_rs_src/chat_native.rs" ]; then
  ce_front_header="$(code_body "$ex_rs_src/chat_native.rs" | sed -n 's/^pub const HANDOFF_HEADER: &str = "\([a-z0-9-][a-z0-9-]*\)";$/\1/p')"
  [ -n "$ce_front_header" ] || die "native chat executor pairing: the Rust front's chat_native.rs names no HANDOFF_HEADER"
  ce_loaded="$(core_requires "$ex_core/index.cjs" ./rust-chat-native.cjs)"
  [ "$ce_loaded" != invalid ] || die "native chat executor pairing: Core's index.cjs could not be read"
  { [ "$ce_loaded" = yes ] && [ -f "$ex_core/rust-chat-native.cjs" ]; } \
    || die "native chat executor pairing: the Rust front carries the native executor (chat_native.rs, NOEVIA_CHAT_EXECUTOR) but Core does not load server/rust-chat-native.cjs (no turn would ever be handed off)"
  code_has "$ex_core/rust-chat-native.cjs" "^const HANDOFF_HEADER = '$ce_front_header';" \
    || die "native chat executor pairing: the Rust front asks for the hand-off with $ce_front_header but Core's rust-chat-native.cjs reads another header (no turn would ever be handed off)"
  # The prepared frame's version: the front reads one version only and ends a turn whose frame names another.
  ce_front_v="$(code_body "$tree/rs/crates/chat-turn/src/prepared.rs" | sed -n 's/^pub const VERSION: f64 = \([0-9][0-9]*\)\(\.0\)\{0,1\};$/\1/p')"
  ce_core_v="$(code_body "$ex_core/rust-chat-native.cjs" | sed -n 's/^const PREPARED_VERSION = \([0-9][0-9]*\);$/\1/p')"
  { [ -n "$ce_front_v" ] && [ "$ce_front_v" = "$ce_core_v" ]; } \
    || die "native chat executor pairing: the Rust front reads prepared frames of version '${ce_front_v:-unreadable}' but Core's rust-chat-native.cjs writes version '${ce_core_v:-unreadable}'"
  # Every loopback bridge the front calls (a /internal/chat/... literal in chat_native.rs) is one Core serves: a whole
  # path constant, or an op in the prefix's op list (NATIVE_OPS, SKILL_OPS).
  ce_paths="$(code_body "$ex_rs_src/chat_native.rs" | { grep -oE '"/internal/chat/[^"]*"' || true; } | tr -d '"' | sort -u)"
  [ -n "$ce_paths" ] || die "native chat executor pairing: the Rust front's chat_native.rs names no /internal/chat bridge path"
  ce_core_code="$(code_body "$ex_core/rust-chat-native.cjs")"
  while IFS= read -r ce_path; do
    [[ "$ce_path" =~ ^/internal/chat/[a-z0-9-]+(/[a-z0-9-]+)?$ ]] \
      || die "native chat executor pairing: the Rust front's chat_native.rs names a bridge path this guard cannot read: $ce_path"
    if ! grep -qF "'$ce_path'" <<<"$ce_core_code"; then
      ce_prefix="${ce_path%/*}/"; ce_op="${ce_path##*/}"
      # The op must be in the op list that belongs to its prefix, not in any list.
      case "$ce_prefix" in
        /internal/chat/native/) ce_ops=NATIVE_OPS ;;
        /internal/chat/skills/) ce_ops=SKILL_OPS ;;
        *) ce_ops="" ;;
      esac
      { [ -n "$ce_ops" ] && grep -qF "'$ce_prefix'" <<<"$ce_core_code" && ex_set_has "$ce_core_code" "$ce_ops" "$ce_op"; } \
        || die "native chat executor pairing: the Rust front's executor calls $ce_path but Core's rust-chat-native.cjs does not serve it (a Core from before the bridge: the call would answer 404)"
  mw_core_has() { # <core list> <path>
    local body list
    body="$(code_body "$ex_core/rust-model-writes.cjs")" || return 2
    list="$(awk -v start="const $1 = " '
      on && /^(const|let|var|function|module[.]exports) / { exit 2 }
      !on && index($0, start) == 1 { on = 1 }
      on { sub(/\/\/.*/, ""); print; if ($0 ~ /[]][)]?;/) { done = 1; exit } }
      END { if (on && !done) exit 2 }
    ' <<<"$body")" || return 2
    grep -qF "'$2'" <<<"$list"
  }
  mw_pair() { # <what> <front answers: yes|no> <core list> <path>
    local rc=0
    mw_core_has "$3" "$4" || rc=$?
"###;

fn at(p: &[Probe], line: usize) -> Vec<&ProbeKind> {
    p.iter()
        .filter(|p| p.line == line)
        .map(|p| &p.kind)
        .collect()
}

#[test]
fn assembler_value_readers() {
    let p = scan("deploy/tools/assemble-release.sh", ASSEMBLER_READERS);
    // 1964: the core half of the prepared-frame version.
    assert_eq!(
        at(&p, 24),
        vec![&ProbeKind::Known {
            file: "server/rust-chat-native.cjs".into(),
            filter: Filter::CodeBody,
            here: false,
            test: Test::SedPrint {
                syntax: Syntax::Basic,
                pattern: "^const PREPARED_VERSION = \\([0-9][0-9]*\\);$".into(),
            },
        }]
    );
    // The front halves (rs files) are not core's.
    for line in [14, 23, 29] {
        assert!(at(&p, line).is_empty(), "line {line}");
    }
    // 1983: the op list read through ex_set_has, name and op computed: blocks on an edit of the module.
    let dynamic_43: Vec<(Option<&str>, &str)> = p
        .iter()
        .filter(|p| p.line == 43)
        .filter_map(|p| match &p.kind {
            ProbeKind::Dynamic { file, why } => Some((file.as_deref(), why.as_str())),
            ProbeKind::Known { .. } => None,
        })
        .collect();
    assert!(dynamic_43.contains(&(
        Some("server/rust-chat-native.cjs"),
        "ex_set_has with a list name or op computed at run time"
    )));
    // 2075: mw_core_has reads rust-model-writes.cjs into a value; its call is the probe, its body is not.
    assert_eq!(
        at(&p, 58),
        vec![&ProbeKind::Dynamic {
            file: Some("server/rust-model-writes.cjs".into()),
            why: "mw_core_has reads it into a value".into(),
        }]
    );
    let in_body = p.iter().filter(|p| (45..=55).contains(&p.line)).count();
    assert_eq!(in_body, 0);
    // The version answer, and its flip.
    let sed = p.iter().find(|p| p.line == 24).unwrap();
    let before = tree(&[(
        "server/rust-chat-native.cjs",
        "const PREPARED_VERSION = 3;\n// const PREPARED_VERSION = 4;\nconst X = 1;\n",
    )]);
    assert_eq!(
        answer(sed, &before),
        Some(Answer::Lines(vec!["const PREPARED_VERSION = 3;".into()]))
    );
    let after = tree(&[(
        "server/rust-chat-native.cjs",
        "const PREPARED_VERSION = 4;\nconst X = 1;\n",
    )]);
    let e = flips(std::slice::from_ref(sed), &before, &after);
    assert_eq!(e.flips.len(), 1);
    let row = "| lines: const PREPARED_VERSION = 3; | lines: const PREPARED_VERSION = 4; |";
    assert!(report(&e).contains(row));
    // A comment-only edit keeps the value.
    let after = tree(&[(
        "server/rust-chat-native.cjs",
        "const PREPARED_VERSION = 3;\nconst X = 1;\n",
    )]);
    assert!(flips(std::slice::from_ref(sed), &before, &after).clean());
}

#[test]
fn sed_scripts_read_and_refused() {
    assert_eq!(
        sed_substitution("s/^a\\(b\\)$/\\1/p").as_deref(),
        Some("^a\\(b\\)$")
    );
    assert_eq!(sed_substitution("s|a\\|b|x|gp").as_deref(), Some("a|b"));
    assert_eq!(sed_substitution("s/a/b/"), None);
    assert_eq!(sed_substitution("s/a/b/pw out"), None);
    assert_eq!(sed_substitution("p"), None);
    assert_eq!(sed_substitution("s/a/b"), None);
    let core = "x=\"$(cat \"$tree/core/a\" | sed -nE 's/^v=([0-9]+)$/\\1/p')\"\n\
                sed -n 's/^v=//p' \"$tree/core/b\"\n\
                sed 's/^v=//p' \"$tree/core/c\"\n\
                sed -n -i 's/a/b/p' \"$tree/core/d\"\n";
    let p = scan("s", core);
    let kinds: Vec<(usize, Option<&str>, bool)> = p
        .iter()
        .map(|p| (p.line, p.file(), matches!(p.kind, ProbeKind::Known { .. })))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (1, Some("a"), true),
            (2, Some("b"), true),
            (3, Some("c"), false),
            (4, Some("d"), false),
        ]
    );
    let ProbeKind::Known { test, .. } = &p[0].kind else {
        panic!("not known");
    };
    assert!(matches!(
        test,
        Test::SedPrint {
            syntax: Syntax::Extended,
            ..
        }
    ));
    assert_eq!(
        answer(&p[0], &tree(&[("a", "v=12\nw=1\nv=x\n")])),
        Some(Answer::Lines(vec!["v=12".into()]))
    );
}

/// Each answer below is what the assembler's own ex_set_has and ex_core_serves (df816a8a lines 1945-1951) gave
/// under bash 5.3.9 + GNU grep 3.12 on MS02 over the same files.
#[test]
fn set_lists_and_served_paths() {
    let native = "const NATIVE_OPS = new Set([\n  'turn',\n  'usage',\n]);\n";
    let code = format!("{native}const SKILL_OPS = new Set(['list']);\n");
    let lines: Vec<&str> = code.lines().collect();
    assert!(set_has(&lines, "NATIVE_OPS", "turn"));
    assert!(set_has(&lines, "NATIVE_OPS", "usage"));
    assert!(!set_has(&lines, "NATIVE_OPS", "nope"));
    assert!(set_has(&lines, "SKILL_OPS", "list"));
    assert!(!set_has(
        &["  const NATIVE_OPS = new Set(['turn']);"],
        "NATIVE_OPS",
        "turn"
    ));
    assert!(!set_has(
        &["const NATIVE_OPS = new Set([", "  'turn',"],
        "NATIVE_OPS",
        "turn"
    ));
    let script = "ex_core=\"$tree/core/server\"\n\
                  ce_core_code=\"$(code_body \"$ex_core/n.cjs\")\"\n\
                  ex_set_has \"$ce_core_code\" NATIVE_OPS turn\n\
                  ex_core_serves '/internal/code/y'\n\
                  ex_core_serves \"$ce_path\"\n";
    let p = scan("s", script);
    assert_eq!(
        p.iter().map(|p| &p.kind).collect::<Vec<_>>(),
        vec![
            &ProbeKind::Known {
                file: "server/n.cjs".into(),
                filter: Filter::CodeBody,
                here: true,
                test: Test::SetHas {
                    name: "NATIVE_OPS".into(),
                    op: "turn".into(),
                },
            },
            &ProbeKind::Known {
                file: "server/".into(),
                filter: Filter::CodeBody,
                here: true,
                test: Test::Serves {
                    path: Some("/internal/code/y".into()),
                },
            },
            &ProbeKind::Known {
                file: "server/".into(),
                filter: Filter::CodeBody,
                here: true,
                test: Test::Serves { path: None },
            },
        ]
    );
    assert_eq!(
        answer(&p[0], &tree(&[("server/n.cjs", code.as_str())])),
        Some(Answer::Match(true))
    );
    let core = tree(&[
        ("server/a.cjs", "const P = '/internal/chat/turn';\n"),
        ("server/a.test.cjs", "x('/internal/chat/x')\n"),
        ("server/fixtures/f.cjs", "x('/internal/chat/f')\n"),
        (
            "server/routes/r.cjs",
            "const Q = \"/internal/code/y\";\n// \"/internal/code/c\"\n",
        ),
        ("server/routes/deep/z.cjs", "x('/internal/chat/deep')\n"),
        ("server/.hidden.cjs", "x('/internal/chat/hidden')\n"),
    ]);
    assert_eq!(answer(&p[1], &core), Some(Answer::Match(true)));
    assert_eq!(
        answer(&p[2], &core),
        Some(Answer::Lines(vec![
            "\"/internal/code/y\"".into(),
            "'/internal/chat/turn'".into(),
        ]))
    );
    for (path, want) in [
        ("/internal/chat/turn", true),
        ("/internal/code/c", false),
        ("/internal/chat/x", false),
        ("/internal/chat/f", false),
        ("/internal/chat/deep", false),
        ("/internal/chat/hidden", false),
    ] {
        let s = format!("ex_core=\"$tree/core/server\"\nex_core_serves '{path}'\n");
        let probes = scan("s", &s);
        assert_eq!(
            answer(&probes[0], &core),
            Some(Answer::Match(want)),
            "{path}"
        );
    }
    // A test file or a module two levels down changes nothing; the served module's removal flips the set.
    let mut after = core.clone();
    after.insert("server/a.test.cjs".into(), "y\n".into());
    after.insert("server/routes/deep/z.cjs".into(), "y\n".into());
    assert_eq!(flips(&p[1..], &core, &after), Effect::default());
    let mut after = core.clone();
    after.remove("server/a.cjs");
    let e = flips(&p[1..], &core, &after);
    assert_eq!(e.flips.len(), 1);
    assert_eq!(e.flips[0].probe.line, 5);
    // A comment-only edit of a served module keeps both answers.
    let mut after = core.clone();
    after.insert(
        "server/routes/r.cjs".into(),
        "const Q = \"/internal/code/y\";\n".into(),
    );
    assert_eq!(flips(&p[1..], &core, &after), Effect::default());
}

/// noevia df816a8a build/web-supervisor.sh lines 257-313, verbatim: the ownership-pairs table loop (46 rows).
const SUPERVISOR_PAIRS: &str = r###"while read -r pair_marker pair_capability pair_label; do
  pair_core_owner=""
  pair_front_owner=""
  grep -qF "require('./$pair_marker')" "$PWD/server/index.cjs" 2>/dev/null && pair_core_owner=rust
  grep -qx "$pair_capability" <<<"$rust_features" && pair_front_owner=rust
  if [ "$pair_core_owner" != "$pair_front_owner" ]; then
    echo "web-supervisor: $pair_label route ownership mismatch between noevia-server and noevia-core; update the paired image" >&2
    exit 2
  fi
done <<'PAIRS'
rust-public-pages.cjs rust-public-pages public page
rust-plugin-directory.cjs rust-plugin-directory plugin directory
rust-decision-settings.cjs rust-decision-settings decision settings
rust-storage-integrations.cjs rust-storage-integrations storage integration
rust-vault-mirror-preferences.cjs rust-vault-mirror-preferences vault mirror preference
rust-storage-connection.cjs rust-storage-connection storage connection
rust-provider-test.cjs rust-provider-test provider test
rust-chatgpt-oauth.cjs rust-chatgpt-oauth ChatGPT sign-in
rust-provider-models.cjs rust-provider-models provider model list
rust-providers.cjs rust-providers provider registry
rust-providers-reseal.cjs rust-providers-reseal provider key reseal
rust-google-drive.cjs rust-google-drive Google Drive
rust-offsite-backup.cjs rust-offsite-backup off-site backup
rust-mcp-credentials.cjs rust-mcp-credentials MCP credential
rust-health.cjs rust-health health check
rust-auto-roles.cjs rust-auto-roles auto-roles read
rust-workspace.cjs rust-workspace workspace list
rust-chat-search.cjs rust-chat-search chat search
rust-chat-export.cjs rust-chat-export chat download
rust-diary-routes.cjs rust-diary-routes Diary connector and recovery
rust-diary-local-exchange.cjs rust-diary-local-exchange Diary local exchange
rust-mcp-directory.cjs rust-mcp-directory MCP directory
rust-toolbox-picker.cjs rust-toolbox-picker toolbox picker
rust-toolboxes-permitted.cjs rust-toolboxes-permitted permitted tools
rust-connectors.cjs rust-connectors connectors
rust-project-config.cjs rust-project-config project configuration
rust-admin-users.cjs rust-admin-users account deletion
rust-research.cjs rust-research deep research
rust-task-reads.cjs rust-task-reads task read
rust-autotune-read.cjs rust-autotune-read auto-tune status GET
rust-idle-unload-read.cjs rust-idle-unload-read idle unload read
rust-model-assignments.cjs rust-model-assignments model assignments read
rust-model-downloads-read.cjs rust-model-downloads-read model download GET
rust-preset-read.cjs rust-preset-read preset GET
rust-autotune-resume.cjs rust-autotune-resume auto-tune resume
rust-autotune-cancel.cjs rust-autotune-cancel auto-tune cancellation
rust-autotune-clear.cjs rust-autotune-clear autotune dismissal
rust-model-manager-scan.cjs rust-model-manager-scan model folder scan read
rust-calibration-cancel.cjs rust-calibration-cancel calibration cancellation
rust-autotune-untuned.cjs rust-autotune-untuned untuned discovery
rust-calibration-routes.cjs rust-calibration-routes calibration start/read
rust-autotune-settings.cjs rust-autotune-settings auto-tune settings
rust-tool-approvals.cjs rust-tool-approvals tool approval decision
rust-model-evidence-recheck.cjs rust-model-evidence-recheck model evidence recheck
rust-model-state-reads.cjs rust-model-state-reads model state read
rust-chat-framing-suggest.cjs rust-chat-framing-suggest framing suggestion
PAIRS
"###;

/// `read -r` as bash 5.3.9 did it on MS02: `read -r a b <<<"  a  b  c d  "` gave [a][b  c d], `read -r x y z
/// <<<"a"` gave [a][][], a tab separates like a blank.
#[test]
fn read_fields_follow_bash() {
    assert_eq!(read_fields("  a  b  c d  ", 2), vec!["a", "b  c d"]);
    assert_eq!(read_fields("a", 3), vec!["a", "", ""]);
    assert_eq!(read_fields("a\tb  c", 2), vec!["a", "b  c"]);
    assert!(read_fields("a b", 0).is_empty());
}

#[test]
fn the_supervisor_pairs_table_is_read_row_by_row() {
    let p = scan("build/web-supervisor.sh", SUPERVISOR_PAIRS);
    let rows: Vec<&str> = SUPERVISOR_PAIRS
        .lines()
        .skip(10)
        .take_while(|l| *l != "PAIRS")
        .collect();
    assert_eq!(rows.len(), 46);
    // Only the marker grep of index.cjs is core's (the capability grep reads the front's feature list).
    assert_eq!(p.len(), 46, "{p:#?}");
    for (probe, row) in p.iter().zip(&rows) {
        let marker = row.split_whitespace().next().unwrap();
        assert_eq!(probe.line, 4);
        assert_eq!(
            known(probe),
            (
                "server/index.cjs",
                Filter::Raw,
                &grep(Syntax::Fixed, &format!("require('./{marker}')"))
            )
        );
        assert!(
            probe.text.ends_with(&format!("[row: {row}]")),
            "{}",
            probe.text
        );
    }
    assert!(p[0]
        .text
        .contains("rust-public-pages.cjs rust-public-pages public page"));
    // The train drops one marker from index.cjs: exactly that row flips.
    let before = tree(&[(
        "server/index.cjs",
        "require('./rust-public-pages.cjs').refuseOwned(req, res);\nrequire('./rust-provider-test.cjs');\n",
    )]);
    let after = tree(&[("server/index.cjs", "require('./rust-provider-test.cjs');\n")]);
    let e = flips(&p, &before, &after);
    assert_eq!(e.flips.len(), 1);
    assert_eq!(
        (e.flips[0].before.clone(), e.flips[0].after.clone()),
        (Answer::Match(true), Answer::Match(false))
    );
    assert!(e.flips[0]
        .probe
        .text
        .contains("[row: rust-public-pages.cjs "));
    assert!(e.dynamic.is_empty() && e.unchecked.is_empty());
    // A loop whose body assigns a read variable, an unquoted table with `$`, or no closing tag: left computed.
    for script in [
        "while read -r m; do\n  m=\"$m.cjs\"\n  grep -qF \"$m\" \"$PWD/server/index.cjs\"\ndone <<'T'\na\nT\n",
        "while read -r m; do\n  grep -qF \"$m\" \"$PWD/server/index.cjs\"\ndone <<T\n$a\nT\n",
        "while read -r m; do\n  grep -qF \"$m\" \"$PWD/server/index.cjs\"\ndone <<'T'\na\n",
    ] {
        let p = scan("s", script);
        assert!(
            p.iter().all(|p| matches!(p.kind, ProbeKind::Dynamic { .. })) && !p.is_empty(),
            "{script}: {p:#?}"
        );
    }
    // `<<-` strips leading tabs from the rows and the tag.
    let p = scan(
        "s",
        "while read -r m; do\n  grep -qF \"$m\" \"$PWD/server/index.cjs\"\ndone <<-'T'\n\ta\n\tT\n",
    );
    assert_eq!(known(&p[0]).2, &grep(Syntax::Fixed, "a"));
}

/// Where a function's brace group closes (a Python mirror of the same rule closes all 82 definitions of noevia
/// df816a8a's assemble-release.sh and the 3 of web-supervisor.sh).
#[test]
fn function_ends_count_braces_outside_quotes_and_substitutions() {
    let lines: Vec<&str> = ASSEMBLER_READERS.lines().collect();
    // ex_core_serves spans two lines and closes with `; }`; ex_set_has closes after its awk program (whose braces
    // are quoted); mw_core_has closes on its own `  }`; mw_pair is cut off in the excerpt.
    assert_eq!(function_end(&lines, 4), Some(5));
    assert_eq!(function_end(&lines, 7), Some(10));
    assert_eq!(function_end(&lines, 44), Some(54));
    assert_eq!(function_end(&lines, 55), None);
    let f = [
        "f() {",
        "  x=\"$(node -e '",
        "  if (a) { b }",
        "' \"$1\")\"",
        "  # it's a comment {",
        "  [ -f \"$1\" ] || { echo no; return; }",
        "  y=\"${x}\"",
        "}",
        "g",
    ];
    assert_eq!(function_end(&f, 0), Some(7));
}

/// Review fixes (p22 reviewer findings 1-3, 5): sed over a here-string or `<`, a filtered pipe, an extensionless
/// require, a computed program.
#[test]
fn review_fixes_sed_inputs_filtered_pipes_and_require_specs() {
    let script = "ex_core=\"$tree/core/server\"\n\
                  ce_core_code=\"$(code_body \"$ex_core/n.cjs\")\"\n\
                  v=\"$(sed -n 's/^const V = \\([0-9]*\\);$/\\1/p' <<<\"$ce_core_code\")\"\n\
                  w=\"$(sed -n 's/^const W = //p' < \"$ex_core/m.cjs\")\"\n\
                  x=\"$(code_body \"$ex_core/n.cjs\" | tr -d '\\r' | sed -n 's/^const V = //p')\"\n";
    let p = scan("s", script);
    let got: Vec<(usize, Option<&str>, bool)> = p
        .iter()
        .map(|p| (p.line, p.file(), matches!(p.kind, ProbeKind::Known { .. })))
        .collect();
    assert_eq!(
        got,
        vec![
            (3, Some("server/n.cjs"), true),
            (4, Some("server/m.cjs"), true),
            (5, Some("server/n.cjs"), false),
        ]
    );
    assert!(matches!(p[0].kind, ProbeKind::Known { here: true, .. }));
    let before = tree(&[("server/n.cjs", "const V = 3;\n")]);
    let after = tree(&[("server/n.cjs", "const V = 4;\n")]);
    let e = flips(&p, &before, &after);
    assert_eq!((e.flips.len(), e.dynamic.len()), (1, 1));
    // `require('./server/x')` (no extension) loads server/x.cjs: an edit of it blocks.
    let p = scan(
        "build/web-supervisor.sh",
        "x=\"$(node -e \"require('./server/x').M\" 2>/dev/null)\"\n",
    );
    assert_eq!(p.len(), 1);
    let before = tree(&[("server/x.cjs", "module.exports = { M: 1 };\n")]);
    let after = tree(&[("server/x.cjs", "module.exports = { M: 2 };\n")]);
    assert_eq!(flips(&p, &before, &after).unchecked.len(), 1);
    // A spec with a variable is not a file; the program is listed as computed.
    let p = scan(
        "build/web-supervisor.sh",
        "x=\"$(node -e \"require('./server/$m.cjs')\")\"\n",
    );
    assert!(matches!(
        p.as_slice(),
        [Probe {
            kind: ProbeKind::Dynamic { file: None, .. },
            ..
        }]
    ));
}

/// noevia 02a649bc deploy/tools/assemble-release.sh 576 and 582-583 (core_refuses_conversation_import, verbatim
/// but for the local line), 3460, and a `{ grep …; }` group after a pipe (the 1969 shape over a core file).
const ASSEMBLER_VALUES: &str = r#"  helper="$tree/core/server/rust-conversation-import.cjs"; index="$tree/core/server/index.cjs"
  refuse_at="$(code_lines "$index" | grep -nF "if (require('./x.cjs').refuseOwned(req, res" | head -1 | cut -d: -f1)"
  route_at="$(code_lines "$index" | grep -n 'await importRoutes(' | head -1 | cut -d: -f1)"
  core_latch="$(code_lines "$tree/core/server/index.cjs" | grep -o "storage-latch\.db" | head -1 || true)"
  paths="$(code_body "$tree/core/server/b.cjs" | { grep -oE '"/internal/chat/[^"]*"' || true; } | tr -d '"' | sort -u)"
  n="$(grep -c 'x' "$tree/core/server/b.cjs")"; m="$(grep -vc 'x' "$tree/core/server/b.cjs")"
  grep -qc 'x' "$tree/core/server/b.cjs"; grep -l 'x' "$tree/core/server/b.cjs" >/dev/null
  code_lines "$tree/core/server/b.cjs" | tr -d '\r' | grep -q 'x'
"#;

#[test]
fn value_printing_greps_answer_with_their_lines() {
    let p = scan("deploy/tools/assemble-release.sh", ASSEMBLER_VALUES);
    let out = |line: usize| -> Vec<Output> {
        at(&p, line)
            .iter()
            .filter_map(|k| match k {
                ProbeKind::Known {
                    test: Test::GrepOut { out, .. },
                    ..
                } => Some(*out),
                _ => None,
            })
            .collect()
    };
    assert_eq!(out(2), vec![Output::Numbered]);
    assert_eq!(out(3), vec![Output::Numbered]);
    assert_eq!(out(4), vec![Output::Only]);
    assert_eq!(out(5), vec![Output::Only]);
    assert_eq!(out(6), vec![Output::Count, Output::Count]);
    // -q and -l print no value: yes/no as before.
    assert!(out(7).is_empty());
    assert!(at(&p, 7).iter().all(|k| matches!(
        k,
        ProbeKind::Known {
            test: Test::Grep { .. },
            ..
        }
    )));
    assert_eq!(at(&p, 7).len(), 2);
    // A filter between the core file and grep: a computed probe of the file (blocks on its edit).
    assert_eq!(
        at(&p, 8),
        vec![&ProbeKind::Dynamic {
            file: Some("server/b.cjs".into()),
            why: "reads a filtered pipe of the file".into(),
        }]
    );
    let (file, filter, _) = known(p.iter().find(|q| q.line == 2).unwrap());
    assert_eq!((file, filter), ("server/index.cjs", Filter::CodeLines));
    let (file, filter, _) = known(p.iter().find(|q| q.line == 5).unwrap());
    assert_eq!((file, filter), ("server/b.cjs", Filter::CodeBody));

    // Answers (GNU grep 3.12 over the same text: `grep -n`, `grep -c`, `grep -vc`, `grep -o`).
    let index = "// head\nconst a = 1;\nawait importRoutes(app);\n";
    let b = "x1\ny\n\"/internal/chat/a\" x\n";
    let base = tree(&[("server/index.cjs", index), ("server/b.cjs", b)]);
    let ans = |line: usize, t: &Tree| -> Vec<Answer> {
        p.iter()
            .filter(|q| q.line == line)
            .filter_map(|q| answer(q, t))
            .collect()
    };
    let lines = |v: &[&str]| Answer::Lines(v.iter().map(|s| s.to_string()).collect());
    // code_lines drops the comment line: importRoutes is line 2 of what grep reads.
    assert_eq!(ans(3, &base), vec![lines(&["2:await importRoutes(app);"])]);
    assert_eq!(ans(2, &base), vec![lines(&[])]);
    assert_eq!(ans(6, &base), vec![lines(&["2"]), lines(&["1"])]);
    assert_eq!(ans(5, &base), vec![lines(&["\"/internal/chat/a\""])]);
    // The route moves down one line: the numbered probe flips, a yes/no one would not.
    let mut after = base.clone();
    after.insert(
        "server/index.cjs".into(),
        "// head\nconst a = 1;\nconst b = 2;\nawait importRoutes(app);\n".into(),
    );
    let e = flips(&p, &base, &after);
    assert_eq!(
        e.flips.iter().map(|f| f.probe.line).collect::<Vec<_>>(),
        vec![3]
    );
    assert_eq!(e.flips[0].after, lines(&["3:await importRoutes(app);"]));
    // One more line with x in b.cjs: -c flips; -vc, -o (no new chat path) and the -q/-l probes do not.
    let mut after = base.clone();
    after.insert("server/b.cjs".into(), format!("{b}x2\n"));
    let e = flips(&p, &base, &after);
    let mut flipped: Vec<usize> = e.flips.iter().map(|f| f.probe.line).collect();
    flipped.dedup();
    assert_eq!(flipped, vec![6]);
    assert_eq!(e.dynamic.len(), 1);
    // -o -v prints nothing whatever the lines are.
    assert_eq!(
        grep_output(&["a", "b"], Syntax::Fixed, "a", false, true, Output::Only),
        lines(&[])
    );
    assert_eq!(
        grep_output(
            &["a", "b", "a"],
            Syntax::Fixed,
            "a",
            false,
            true,
            Output::Numbered
        ),
        lines(&["2:b"])
    );
}

#[test]
fn a_variable_with_several_values_names_each_file() {
    let script = "f=\"$tree/core/server/a.cjs\"\n\
                  f=\"$tree/core/server/b.cjs\"\n\
                  g=\"$tree/noevia/x\"\n\
                  g=\"$tree/core/server/c.cjs\"\n\
                  grep -q 'x' \"$f\"\n\
                  code_has \"$g\" 'y'\n\
                  grep -q 'x' \"$unset/core\"\n";
    let p = scan("s", script);
    let files = |line: usize| -> Vec<Option<String>> {
        at(&p, line)
            .iter()
            .map(|k| match k {
                ProbeKind::Dynamic { file, .. } => file.clone(),
                other => panic!("not computed: {other:?}"),
            })
            .collect()
    };
    assert_eq!(
        files(5),
        vec![Some("server/a.cjs".into()), Some("server/b.cjs".into())]
    );
    // A non-core value is no probe; the core one still blocks.
    assert_eq!(files(6), vec![Some("server/c.cjs".into())]);
    // Never assigned: one computed probe of no file, as before.
    assert_eq!(files(7), vec![None]);
    let base = tree(&[("server/a.cjs", "1\n"), ("server/b.cjs", "1\n")]);
    let mut after = base.clone();
    after.insert("server/b.cjs".into(), "2\n".into());
    let e = flips(&p, &base, &after);
    assert_eq!(
        e.dynamic
            .iter()
            .map(|q| (q.line, q.file()))
            .collect::<Vec<_>>(),
        vec![(5, Some("server/b.cjs"))]
    );
    assert!(!e.clean());
    // The expansion is bounded: past MAX_CANDIDATES texts the word names no file, and it blocks on any change
    // (#2878 item 3), also on a line that does not say "core".
    let mut many = String::new();
    for i in 0..6 {
        many.push_str(&format!("p=\"$tree/core/{i}\"\nq=\"x{i}\"\n"));
    }
    many.push_str("grep -q 'x' \"$p/$q/$q\"\n");
    let p = scan("s", &many);
    let why = format!("{TOO_MANY_FILES} ({MAX_CANDIDATES}): the file is computed at run time");
    assert_eq!(
        p.last().map(|q| q.kind.clone()),
        Some(ProbeKind::Dynamic {
            file: None,
            why: why.clone(),
        })
    );
    let e = flips(&p, &base, &after);
    assert_eq!(
        (e.dynamic.len(), e.unresolved.len(), e.clean()),
        (1, 0, false)
    );
    assert!(report(&e).contains(&why));
    // Nothing changed: nothing blocks.
    assert!(flips(&p, &base, &base).clean());
}

#[test]
fn node_flag_forms_and_positional_helpers() {
    let script = "a=\"$(node --no-warnings -e 'process.stdout.write(\"1\")' \"$tree/core/server/a.cjs\")\"\n\
                  b=\"$(node -pe 'require(process.argv[1]).X' \"$tree/core/server/b.cjs\")\"\n\
                  c=\"$(node -e'require(process.argv[1])' \"$tree/core/server/c.cjs\")\"\n\
                  d=\"$(timeout 5 node -e '\n\
                    require(process.argv[1]);\n\
                  ' \\\n\
                    \"$tree/core/server/d.cjs\" 2>/dev/null)\"\n\
                  node \"$tree/core/server/e.cjs\"\n\
                  node -r ./pre.cjs --input-type=commonjs --eval 'x' \"$tree/core/server/f.cjs\"\n\
                  module_marker() {\n\
                    [ -f \"$1\" ] || return 1\n\
                    timeout -k 2 10 node -e 'require(process.argv[1])' \"$2\" \"$1\"\n\
                  }\n\
                  module_marker \"$tree/core/server/g.cjs\" \"$tree/noevia/h\"\n\
                  [ \"$(module_marker \"$computed\" x)\" = yes ] # core\n\
                  lease_core_version() {\n\
                    node -e 'x' \"$1\"\n\
                  }\n\
                  lease_core_version \"$tree/core/server/i.cjs\"\n";
    let p = scan("deploy/tools/assemble-release.sh", script);
    let load = |line: usize| -> Vec<String> {
        at(&p, line)
            .iter()
            .filter_map(|k| match k {
                ProbeKind::Known {
                    file,
                    test: Test::Loads { via },
                    ..
                } => Some(format!("{file} {via}")),
                _ => None,
            })
            .collect()
    };
    assert_eq!(load(1), vec!["server/a.cjs node -e"]);
    assert_eq!(load(2), vec!["server/b.cjs node -e"]);
    assert_eq!(load(3), vec!["server/c.cjs node -e"]);
    // The argument on the `\` continuation line.
    assert_eq!(load(4), vec!["server/d.cjs node -e"]);
    // A script path is no program.
    assert!(at(&p, 8).is_empty());
    assert_eq!(load(9), vec!["server/f.cjs node -e"]);
    // The helper's node reads "$2" and "$1": the call's core argument is a load at the call, the other is not core.
    assert_eq!(load(14), vec!["server/g.cjs module_marker (node)"]);
    assert_eq!(
        at(&p, 15),
        vec![&ProbeKind::Dynamic {
            file: None,
            why: "module_marker runs node on an argument computed at run time".into(),
        }]
    );
    // An evaluator helper keeps its one probe (evaluator_at), not a second.
    assert_eq!(at(&p, 19).len(), 1);
    assert!(matches!(
        at(&p, 19)[0],
        ProbeKind::Known {
            test: Test::Evaluated { .. },
            ..
        }
    ));
    // The helper bodies themselves: no probe.
    assert!(at(&p, 12).is_empty() && at(&p, 17).is_empty());
}

#[test]
fn node_program_start_and_continuations() {
    assert_eq!(node_program_start("-e 'x'"), Some("'x'"));
    assert_eq!(node_program_start("  --print \"y\""), Some("\"y\""));
    assert_eq!(node_program_start("-ep 'x'"), Some("'x'"));
    assert_eq!(node_program_start("-e'x' a"), Some("'x' a"));
    assert_eq!(node_program_start("--require ./a.cjs -e 'x'"), Some("'x'"));
    assert_eq!(node_program_start("x.js 'a'"), None);
    assert_eq!(node_program_start("--version"), None);
    assert_eq!(node_program_start("-e \"$prog\""), Some("\"$prog\""));
    assert_eq!(node_program_start("-e x"), None);
    assert_eq!(continued(" a \\\n  b \\\n c\nd"), " a   b  c");
    assert_eq!(continued(" a\nb"), " a");
}

#[test]
fn captured_and_piped_greps_and_only_parts() {
    let script = "x=\"$(grep 'a' \"$tree/core/f\")\"\n\
                  grep 'a' \"$tree/core/f\" | head -1\n\
                  grep 'a' \"$tree/core/f\" >/dev/null\n\
                  grep -on 'a.' \"$tree/core/f\"\n\
                  grep -oF -e ab -e abc \"$tree/core/g\"\n\
                  grep -o 'b*' \"$tree/core/g\"\n\
                  grep -ox 'abcab' \"$tree/core/g\"\n";
    let p = scan("s", script);
    assert_eq!(p.len(), 7);
    let t = tree(&[("f", "abab\nxy\nac\n"), ("g", "abcab\nb\n")]);
    let lines = |v: &[&str]| Some(Answer::Lines(v.iter().map(|s| s.to_string()).collect()));
    // Answers as GNU grep 3.12 prints them over the same files.
    assert_eq!(answer(&p[0], &t), lines(&["abab", "ac"]));
    assert_eq!(answer(&p[1], &t), lines(&["abab", "ac"]));
    assert_eq!(answer(&p[2], &t), Some(Answer::Match(true)));
    assert_eq!(answer(&p[3], &t), lines(&["1:ab", "1:ab", "3:ac"]));
    assert_eq!(answer(&p[4], &t), lines(&["abc", "ab"]));
    assert_eq!(answer(&p[5], &t), lines(&["b", "b", "b"]));
    assert_eq!(answer(&p[6], &t), lines(&["abcab"]));
    // An edit that keeps the -o parts does not flip them; one that changes them does.
    let mut after = t.clone();
    after.insert("f".into(), "abab\nxy\nac!\n".into());
    let e = flips(&p[3..4], &t, &after);
    assert!(e.flips.is_empty(), "{e:?}");
    after.insert("f".into(), "abab\nxy\nad\n".into());
    let e = flips(&p[3..4], &t, &after);
    assert_eq!(e.flips.len(), 1);
    let re = Regex::ere("^a|b+").unwrap();
    assert_eq!(
        ere::only_parts("abba", |c, at| re.longest_at(c, at)),
        vec!["a", "bb"]
    );
    assert_eq!(
        ere::only_parts("aaa", |c, at| re.longest_at(c, at)),
        vec!["a"]
    );
}

#[test]
fn a_table_row_binding_beats_the_script_wide_values() {
    // `dir` has two core values; `m` is the loop's field, also assigned elsewhere in the script.
    let script = "dir=\"$tree/core/server\"\n\
                  dir=\"$tree/core/lib\"\n\
                  m=\"other.cjs\"\n\
                  m=\"more.cjs\"\n\
                  while read -r m; do\n\
                    grep -q x \"$dir/$m\"\n\
                  done <<'ROWS'\n\
                  a.cjs\n\
                  b.cjs\n\
                  ROWS\n";
    let p = scan("s", script);
    let files: Vec<&str> = p.iter().filter_map(Probe::file).collect();
    assert_eq!(
        files,
        vec!["lib/a.cjs", "server/a.cjs", "lib/b.cjs", "server/b.cjs"]
    );
    assert!(p.iter().all(|q| q.line == 6));
}

#[test]
fn run_time_assignments_keep_a_word_computed() {
    // #2878 item 2: a name the script also sets in a loop, by `read` or with `+=` names its literal values (each
    // blocks) and is listed as computed too; before, the literal value read as the only one (a Known probe).
    let script = "f=\"$tree/core/server/a.cjs\"\n\
                  for f in \"$@\"; do :; done\n\
                  grep -q 'x' \"$f\"\n\
                  g=\"$tree/core/server/b.cjs\"\n\
                  IFS= read -r g < list\n\
                  code_has \"$g\" 'y'\n\
                  h=\"$tree/core/server/c.cjs\"\n\
                  h+=\"x\"\n\
                  grep -q 'z' \"$h\"\n\
                  k=\"$tree/core/server/d.cjs\"\n\
                  grep -q 'w' \"$k\"\n\
                  while read -ra k2; do :; done\n";
    let p = scan("s", script);
    for (line, file) in [
        (3, "server/a.cjs"),
        (6, "server/b.cjs"),
        (9, "server/c.cjs"),
    ] {
        let kinds: Vec<Option<&str>> = at(&p, line)
            .iter()
            .map(|k| match k {
                ProbeKind::Dynamic { file, .. } => file.as_deref(),
                other => panic!("line {line} not computed: {other:?}"),
            })
            .collect();
        assert_eq!(kinds, vec![Some(file), None], "line {line}");
    }
    // Assigned once and never set at run time: still a Known probe.
    assert_eq!(known(at_probe(&p, 11)).0, "server/d.cjs");
    let base = tree(&[("server/a.cjs", "1\n")]);
    let mut after = base.clone();
    after.insert("server/a.cjs".into(), "2\n".into());
    let e = flips(&p, &base, &after);
    assert_eq!(
        e.dynamic
            .iter()
            .map(|q| (q.line, q.file()))
            .collect::<Vec<_>>(),
        vec![(3, Some("server/a.cjs"))]
    );
    assert_eq!(
        e.unresolved.iter().map(|q| q.line).collect::<Vec<_>>(),
        vec![3, 6, 9]
    );
}

fn at_probe(p: &[Probe], line: usize) -> &Probe {
    p.iter()
        .find(|p| p.line == line)
        .expect("a probe at the line")
}

#[test]
fn read_targets_and_command_positions() {
    let words = |s: &str| {
        let toks = tokens(s);
        let k = toks
            .iter()
            .position(|t| matches!(lit(Some(t)), Some("read" | "mapfile" | "readarray")))
            .expect("a read");
        (command_position(&toks, k), read_targets(&toks, k))
    };
    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    assert_eq!(words("read -r a b"), (true, names(&["a", "b"])));
    assert_eq!(words("read -rd '' x"), (true, names(&["x"])));
    assert_eq!(words("read -p 'name: ' -a arr"), (true, names(&["arr"])));
    assert_eq!(words("read -rafields"), (true, names(&["fields"])));
    assert_eq!(
        words("x | while IFS= read -r line; do"),
        (true, names(&["line"]))
    );
    assert_eq!(
        words("mapfile -t -d '' lines < <(ls)"),
        (true, names(&["lines"]))
    );
    assert_eq!(words("readarray rows"), (true, names(&["rows"])));
    // An argument, not a command.
    assert!(!words("echo read x").0);
    let toks = tokens("declare -r v=1");
    assert!(command_position(&toks, 2));
    let toks = tokens("grep -q x=y f");
    assert!(!command_position(&toks, 2));
    let all =
        all_assignments("export v=\"$tree/core/a\"\nv=\"$tree/core/b\"\nn+=1\nfor i; do :; done\n");
    assert_eq!(all.get("v").map(Vec::len), Some(2));
    assert_eq!(all.get("n"), Some(&vec![run_time_value()]));
    assert_eq!(all.get("i"), Some(&vec![run_time_value()]));
}

#[test]
fn continued_needs_an_unescaped_final_backslash() {
    // #2878 item 5, as bash: `\` + blank is an escaped blank, `\\` a literal backslash; neither continues the line.
    // A continuing `\` and its newline are removed with nothing in their place (review F4).
    assert_eq!(continued("a \\ \nb"), "a \\ ");
    assert_eq!(continued("a \\\\\nb"), "a \\\\");
    assert_eq!(continued("a \\\\\\\nb"), "a \\\\b");
    assert_eq!(continued("a\\\nb\\\nc\nd"), "abc");
}

/// noevia 02a649bc deploy/tools/assemble-release.sh 574-586, verbatim (core_refuses_conversation_import; #2878 item 7:
/// the refusal text is bound by `local refusal="…"` on 575 and read as `"$refusal"` on 582).
const ASSEMBLER_IMPORT_REFUSAL: &str = r###"core_refuses_conversation_import() {
  local refusal="if (require('./rust-conversation-import.cjs').refuseOwned(req, res" helper index refuse_at route_at
  helper="$tree/core/server/rust-conversation-import.cjs"; index="$tree/core/server/index.cjs"
  [ ! -e "$tree/core/server/conversation-import.cjs" ] && [ -f "$helper" ] && [ -f "$index" ] || return 1
  code_lines "$helper" | grep -qF "'POST /api/import/conversations'" || return 1
  code_lines "$helper" | grep -qE '^function refuseOwned\(' || return 1
  # The route must not write a transcript itself, and the refusal must run before it.
  ! code_lines "$tree/core/server/routes/import.cjs" | grep -qE 'transcripts\.|writeHistory' || return 1
  refuse_at="$(code_lines "$index" | grep -nF "$refusal" | head -1 | cut -d: -f1)"
  route_at="$(code_lines "$index" | grep -n 'await importRoutes(' | head -1 | cut -d: -f1)"
  [ -n "$refuse_at" ] || return 1
  [ -z "$route_at" ] || [ "$refuse_at" -lt "$route_at" ]
}
"###;

#[test]
fn the_conversation_import_refusal_reads_its_local_pattern() {
    let p = scan("deploy/tools/assemble-release.sh", ASSEMBLER_IMPORT_REFUSAL);
    let refusal = "if (require('./rust-conversation-import.cjs').refuseOwned(req, res";
    let numbered = |syntax: Syntax, pattern: &str| ProbeKind::Known {
        file: "server/index.cjs".into(),
        filter: Filter::CodeLines,
        here: false,
        test: Test::GrepOut {
            syntax,
            pattern: pattern.into(),
            whole_line: false,
            invert: false,
            out: Output::Numbered,
        },
    };
    // 582 and 583 (lines 9 and 10 here).
    assert_eq!(at(&p, 9), vec![&numbered(Syntax::Fixed, refusal)]);
    assert_eq!(
        at(&p, 10),
        vec![&numbered(Syntax::Basic, "await importRoutes(")]
    );
    // 578, 579 and the negated 581 read the helper and routes/import.cjs through code_lines.
    for (line, file) in [
        (5, "server/rust-conversation-import.cjs"),
        (6, "server/rust-conversation-import.cjs"),
        (8, "server/routes/import.cjs"),
    ] {
        let kinds = at(&p, line);
        assert_eq!(kinds.len(), 1, "line {line}: {kinds:#?}");
        assert_eq!(known(at_probe(&p, line)).0, file);
        assert_eq!(known(at_probe(&p, line)).1, Filter::CodeLines);
    }
    let index = |text: &str| tree(&[("server/index.cjs", text)]);
    let base = index(&format!(
        "const a = 1;\n{refusal})) return;\nx();\nawait importRoutes(req);\n"
    ));
    // A comment line on top: code_lines drops it, so grep -n counts the same numbers.
    let commented = index(&format!(
        "// moved\nconst a = 1;\n{refusal})) return;\nx();\nawait importRoutes(req);\n"
    ));
    assert!(flips(&p, &base, &commented).flips.is_empty());
    // A code line on top moves both; the refusal after the route flips both too.
    let moved = index(&format!(
        "let b;\nconst a = 1;\n{refusal})) return;\nx();\nawait importRoutes(req);\n"
    ));
    let e = flips(&p, &base, &moved);
    assert_eq!(
        e.flips.iter().map(|f| f.probe.line).collect::<Vec<_>>(),
        vec![9, 10]
    );
    assert_eq!(
        (&e.flips[0].before, &e.flips[0].after),
        (
            &Answer::Lines(vec![format!("2:{refusal})) return;")]),
            &Answer::Lines(vec![format!("3:{refusal})) return;")])
        )
    );
    let swapped = index(&format!(
        "const a = 1;\nawait importRoutes(req);\nx();\n{refusal})) return;\n"
    ));
    assert_eq!(flips(&p, &base, &swapped).flips.len(), 2);
}

#[test]
fn plain_greps_read_through_substitution_redirection_or_a_piped_group() {
    // #2878 item 1: a plain grep's lines are a value in these forms too, so it answers with them (Selected).
    let script = "diff <(grep 'x' \"$tree/core/server/b.cjs\") want\n\
                  grep 'x' \"$tree/core/server/b.cjs\" > \"$out\"\n\
                  grep 'x' \"$tree/core/server/b.cjs\" >>log\n\
                  { grep 'x' \"$tree/core/server/b.cjs\" || true; } | sort\n\
                  grep 'x' \"$tree/core/server/b.cjs\" >/dev/null\n\
                  { grep 'x' \"$tree/core/server/b.cjs\"; } && echo core\n\
                  if grep 'x' \"$tree/core/server/b.cjs\"; then :; fi\n\
                  grep 'x' \"$tree/core/server/b.cjs\" >&2\n";
    let p = scan("s", script);
    let shape = |line: usize| -> Option<Output> {
        match known(at_probe(&p, line)).2 {
            Test::GrepOut { out, .. } => Some(*out),
            Test::Grep { .. } => None,
            other => panic!("line {line}: {other:?}"),
        }
    };
    for line in 1..=4 {
        assert_eq!(shape(line), Some(Output::Selected), "line {line}");
    }
    for line in 5..=8 {
        assert_eq!(shape(line), None, "line {line}");
    }
    assert_eq!(p.len(), 8, "{p:#?}");
    // Selected flips when a matching line changes even though a match stays.
    let base = tree(&[("server/b.cjs", "x1\ny\n")]);
    let after = tree(&[("server/b.cjs", "x2\ny\n")]);
    let e = flips(&p, &base, &after);
    assert_eq!(
        e.flips.iter().map(|f| f.probe.line).collect::<Vec<_>>(),
        vec![1, 2, 3, 4]
    );
}

#[test]
fn group_piped_needs_the_group_to_open_at_the_command() {
    let t = tokens("{ grep x f || true; } | sort");
    assert!(group_piped(&t, 1));
    let t = tokens("{ a; { grep x f; } ; } | sort");
    // The inner group is not piped; the outer one is, but grep does not open it.
    assert!(!group_piped(&t, 4));
    let t = tokens("{ grep x f; } && b | c");
    assert!(!group_piped(&t, 1));
    let t = tokens("grep x f; } | sort");
    assert!(!group_piped(&t, 0));
}

#[test]
fn a_wrapper_passing_its_argument_on_is_read_at_its_calls() {
    // #2878 item 6: the wrapper's `"$2"` reaches mm's node as `$1`, past a redirection; before, neither call below
    // was a probe (the redirection shifted the token count, and the wrapper was not a helper).
    let script = "mm() {\n\
                  \x20 node -e 'require(process.argv[1])' \"$1\"\n\
                  }\n\
                  wrap() {\n\
                  \x20 mm 2>/dev/null \"$2\"\n\
                  }\n\
                  wrap x \"$tree/core/server/w.cjs\"\n\
                  mm >/dev/null \"$tree/core/server/v.cjs\"\n";
    let p = scan("s", script);
    let loads: Vec<(usize, String, String)> = p
        .iter()
        .filter_map(|q| match &q.kind {
            ProbeKind::Known {
                file,
                test: Test::Loads { via },
                ..
            } => Some((q.line, file.clone(), via.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        loads,
        vec![
            (8, "server/v.cjs".to_string(), "mm (node)".to_string()),
            (7, "server/w.cjs".to_string(), "wrap (node)".to_string()),
        ]
    );
    // The wrapper's own body is no probe.
    assert!(at(&p, 5).is_empty(), "{p:#?}");
    let words = |s: &str| call_args(&tokens(s), 0).len();
    assert_eq!(words("f 2>/dev/null a <<<\"$x\" b | c"), 2);
    assert_eq!(
        positional(&[Part::Lit(String::new()), Part::Var("2".into())]),
        Some(2)
    );
    assert_eq!(positional(&[Part::Var("x".into())]), None);
}

#[test]
fn a_here_string_over_a_name_also_set_in_a_loop_keeps_its_file() {
    // Review F1 of the #2878 item 2 change: `code` has a core value and a loop value, so the here-string, sed's
    // here-string and ex_set_has each name a.cjs (blocking) plus one listed probe; before the fix they gave none.
    let script = "code=\"$(code_lines \"$tree/core/server/a.cjs\")\"\n\
                  for code in \"$@\"; do :; done\n\
                  grep -q 'y' <<<\"$code\"\n\
                  v=\"$(sed -n 's/^v=\\(.*\\)$/\\1/p' <<<\"$code\")\"\n\
                  ex_set_has \"$code\" OPS op\n\
                  f=\"$tree/core/server/b.cjs\"\n\
                  for f in *.cjs; do :; done\n\
                  sed -n 's/x/y/p' < \"$f\"\n";
    let p = scan("s", script);
    for (line, file) in [
        (3, "server/a.cjs"),
        (4, "server/a.cjs"),
        (5, "server/a.cjs"),
        (8, "server/b.cjs"),
    ] {
        let files: Vec<Option<&str>> = at(&p, line)
            .iter()
            .map(|k| match k {
                ProbeKind::Dynamic { file, .. } => file.as_deref(),
                other => panic!("line {line} not computed: {other:?}"),
            })
            .collect();
        assert_eq!(files, vec![Some(file), None], "line {line}: {p:#?}");
    }
}

#[test]
fn a_grep_written_with_ampersand_or_clobber_redirections_answers_with_its_lines() {
    // Review F3 of #2878 item 1: `&>out` was `&` (the command's end, a background grep) then `>out`, so the grep read
    // as yes/no; `&>`, `&>>`, `>|` and `>& FILE` now write the lines to a file. An fd (`>&2`, `2>&1`, `>&-`) or
    // /dev/null is no file.
    let script = "grep 'x' \"$tree/core/server/b.cjs\" &>\"$out\"\n\
                  grep 'x' \"$tree/core/server/b.cjs\" &>>log\n\
                  grep 'x' \"$tree/core/server/b.cjs\" >|log\n\
                  grep 'x' \"$tree/core/server/b.cjs\" >& log\n\
                  grep 'x' \"$tree/core/server/b.cjs\" &>/dev/null\n\
                  grep 'x' \"$tree/core/server/b.cjs\" 2>&1\n\
                  grep 'x' \"$tree/core/server/b.cjs\" >&-\n";
    let p = scan("s", script);
    let shape = |line: usize| -> Option<Output> {
        match known(at_probe(&p, line)).2 {
            Test::GrepOut { out, .. } => Some(*out),
            Test::Grep { .. } => None,
            other => panic!("line {line}: {other:?}"),
        }
    };
    for line in 1..=4 {
        assert_eq!(shape(line), Some(Output::Selected), "line {line}");
    }
    for line in 5..=7 {
        assert_eq!(shape(line), None, "line {line}");
    }
    assert_eq!(p.len(), 7, "{p:#?}");
    assert_eq!(
        tokens("a &> b &>> c >| d"),
        vec![
            Tok::Word(vec![Part::Lit("a".into())]),
            Tok::Op("&>".into()),
            Tok::Word(vec![Part::Lit("b".into())]),
            Tok::Op("&>>".into()),
            Tok::Word(vec![Part::Lit("c".into())]),
            Tok::Op(">|".into()),
            Tok::Word(vec![Part::Lit("d".into())]),
        ]
    );
    assert!(!writes_file(
        ">&",
        Some(&Tok::Word(vec![Part::Lit("2".into())]))
    ));
    assert!(writes_file(
        ">&",
        Some(&Tok::Word(vec![Part::Var("out".into())]))
    ));
}

#[test]
fn a_for_list_names_each_of_its_literal_words() {
    // Review F5 of #2878 item 2: the assembler's task read pairing (noevia db22d327 assemble-release.sh 1294-1297,
    // verbatim) loops over two core files; before, `tr_file` was only a run-time value, so the grep was one listed
    // probe of no file and an edit of either file did not block.
    let script = "    for tr_file in routes/code.cjs routes/browser.cjs; do\n\
                  \x20     ! grep -qE 'service\\.(list|listActive|get)\\(' \"$tree/core/server/$tr_file\" 2>/dev/null \\\n\
                  \x20       || die \"task read ownership pairing: Core still carries the task read handlers\"\n\
                  \x20   done\n";
    let p = scan("s", script);
    let files: Vec<(usize, Option<&str>)> = p
        .iter()
        .map(|q| match &q.kind {
            ProbeKind::Dynamic { file, .. } => (q.line, file.as_deref()),
            other => panic!("not computed: {other:?}"),
        })
        .collect();
    assert_eq!(
        files,
        vec![
            (2, Some("server/routes/browser.cjs")),
            (2, Some("server/routes/code.cjs"))
        ]
    );
    let base = tree(&[("server/routes/code.cjs", "a\n")]);
    let after = tree(&[("server/routes/code.cjs", "service.list(\n")]);
    let e = flips(&p, &base, &after);
    assert_eq!((e.dynamic.len(), e.clean()), (1, false));

    // One word: the name is that value, a Known probe.
    let p = scan(
        "s",
        "for f in server/a.cjs; do grep -q 'x' \"$tree/core/$f\"; done\n",
    );
    assert_eq!(known(at_probe(&p, 1)).0, "server/a.cjs");
    // `select` lists too, and a list wrapped with `\` is read whole.
    let all = all_assignments(
        "select s in a \\\n b; do :; done\nfor w in x \\\n  y \\\n  z\ndo :; done\n",
    );
    let lits = |n: &str| -> Vec<Vec<Part>> { all.get(n).cloned().unwrap_or_default() };
    assert_eq!(
        lits("s"),
        vec![vec![Part::Lit("a".into())], vec![Part::Lit("b".into())]]
    );
    assert_eq!(lits("w").len(), 3);
    // `"$@"`, no list and a glob stay run-time values (listed); a quoted word over a variable is that word.
    let all = all_assignments(
        "for a in \"$@\"; do :; done\nfor b; do :; done\nfor c do :; done\nfor d in \"$tree\"/core/*.cjs; do :; done\nfor e in \"$tree/core/$x\"; do :; done\n",
    );
    assert_eq!(
        all.get("a"),
        Some(&vec![vec![Part::Lit(String::new()), Part::Var("@".into())]])
    );
    for n in ["b", "c", "d"] {
        assert_eq!(all.get(n), Some(&vec![run_time_value()]), "{n}");
    }
    assert_eq!(
        all.get("e"),
        Some(&vec![vec![
            Part::Lit(String::new()),
            Part::Var("tree".into()),
            Part::Lit("/core/".into()),
            Part::Var("x".into())
        ]])
    );
}

#[test]
fn an_unquoted_variable_in_a_for_list_splits_at_blanks() {
    // `for f in $files`: bash splits the literal value, so each word is a value and each core file blocks.
    let script = "files=\"server/a.cjs server/b.cjs\"\n\
                  for f in $files; do grep -q 'x' \"$tree/core/$f\"; done\n\
                  one=\"$tree/core/server/c.cjs\"\n\
                  for g in $one; do grep -q 'y' \"$g\"; done\n\
                  mixed=\"$tree/core/server/d.cjs $(ls)\"\n\
                  for h in $mixed; do grep -q 'z' \"$h\"; done\n\
                  for i in $UNSET; do grep -q 'w' \"$tree/core/$i\"; done\n";
    let p = scan("s", script);
    let files = |line: usize| -> Vec<Option<&str>> {
        at(&p, line)
            .iter()
            .map(|k| match k {
                ProbeKind::Dynamic { file, .. } => file.as_deref(),
                ProbeKind::Known { file, .. } => Some(file.as_str()),
            })
            .collect()
    };
    assert_eq!(files(2), vec![Some("server/a.cjs"), Some("server/b.cjs")]);
    // A value with no blank is one word: one Known probe.
    assert_eq!(known(at_probe(&p, 4)).0, "server/c.cjs");
    // A literal word beside a substitution: its core file blocks, the substitution's words are listed.
    assert_eq!(files(6), vec![Some("server/d.cjs"), None]);
    // A name the script never sets: computed, listed.
    assert_eq!(files(7), vec![None]);
    let all = all_assignments("v='a b*'\nfor x in $v; do :; done\n");
    assert_eq!(
        all.get("x"),
        Some(&vec![vec![Part::Lit("a".into())], run_time_value()])
    );
    assert_eq!(
        split_words(&[
            Part::Lit(" a ".into()),
            Part::Var("tree".into()),
            Part::Lit("/b c".into()),
            Part::Subst("ls".into())
        ]),
        vec![
            vec![Part::Lit("a".into())],
            vec![Part::Var("tree".into()), Part::Lit("/b".into())],
            vec![Part::Lit("c".into()), Part::Subst("ls".into())]
        ]
    );
}

#[test]
fn command_builtin_and_time_put_read_at_a_command_position() {
    // Review F5 of #2878 item 2: `command read`, `builtin read` and `time -p read` set their targets at run time.
    let all = all_assignments(
        "f=\"$tree/core/a\"\ncommand read -r f\ng=\"$tree/core/b\"\nbuiltin read g\nh=\"$tree/core/c\"\ntime -p read h\n",
    );
    for n in ["f", "g", "h"] {
        assert_eq!(all.get(n).map(Vec::len), Some(2), "{n}");
        assert!(
            all.get(n).is_some_and(|v| v.contains(&run_time_value())),
            "{n}"
        );
    }
    let toks = tokens("time -p read h");
    assert!(command_position(&toks, 2));
}

#[test]
fn a_grep_inside_a_construct_whose_output_is_read_answers_with_its_lines() {
    // Review F2 of #2878 item 1: before, only a grep that opened the `<(`/`{` was read for its lines.
    let script = "diff <(code_lines \"$tree/core/server/b.cjs\" | grep 'x') want\n\
                  { code_lines \"$tree/core/server/b.cjs\" | grep 'x'; } | sort\n\
                  ( grep 'x' \"$tree/core/server/b.cjs\" ) | sort\n\
                  { grep 'x' \"$tree/core/server/b.cjs\" || true; } 2>&1 | sort\n\
                  { echo a; grep 'x' \"$tree/core/server/b.cjs\"; } >\"$out\"\n\
                  while read -r l; do grep 'x' \"$tree/core/server/b.cjs\"; done < list | sort\n\
                  { if true; then grep 'x' \"$tree/core/server/b.cjs\"; fi; } | sort\n\
                  { { grep 'x' \"$tree/core/server/b.cjs\"; } ; } | sort\n\
                  { code_lines \"$tree/core/server/b.cjs\" | grep 'x'; } && echo core\n\
                  if grep 'x' \"$tree/core/server/b.cjs\"; then echo done; fi\n\
                  f() { grep 'x' \"$tree/core/server/b.cjs\"; }; echo } | sort\n\
                  ( : ) | sort; grep 'x' \"$tree/core/server/b.cjs\"\n\
                  { grep 'x' \"$tree/core/server/b.cjs\"; } >/dev/null\n";
    let p = scan("s", script);
    let shape = |line: usize| -> Option<Output> {
        match known(at_probe(&p, line)).2 {
            Test::GrepOut { out, .. } => Some(*out),
            Test::Grep { .. } => None,
            other => panic!("line {line}: {other:?}"),
        }
    };
    for line in 1..=8 {
        assert_eq!(shape(line), Some(Output::Selected), "line {line}");
    }
    for line in 9..=13 {
        assert_eq!(shape(line), None, "line {line}");
    }
    assert_eq!(p.len(), 13, "{p:#?}");
    // A `}` or `done` that is an argument is no edge.
    let t = tokens("echo } done; {");
    assert_eq!(compound_edge(&t, 1), None);
    assert_eq!(compound_edge(&t, 2), None);
    assert_eq!(compound_edge(&t, 4), Some(true));
}

#[test]
fn a_wrapper_passing_all_its_arguments_or_a_local_is_read_at_its_calls() {
    // Review F6 of #2878 item 6: `"$@"`, `"$*"` and a local holding the argument were not followed, so none of the
    // calls below was a probe.
    let script = "mm() {\n\
                  \x20 node -e 'require(process.argv[1])' \"$1\"\n\
                  }\n\
                  wrap_all() {\n\
                  \x20 mm \"$@\"\n\
                  }\n\
                  wrap_local() {\n\
                  \x20 local f=\"$2\"\n\
                  \x20 mm \"$f\"\n\
                  }\n\
                  base_local() {\n\
                  \x20 local m=\"$1\"\n\
                  \x20 node -e 'require(process.argv[1])' \"$m\"\n\
                  }\n\
                  wrap_all \"$tree/core/server/a.cjs\"\n\
                  wrap_local x \"$tree/core/server/b.cjs\"\n\
                  base_local \"$tree/core/server/c.cjs\"\n\
                  wrap_star() { mm \"$*\"; }\n\
                  wrap_star \"$tree/core/server/d.cjs\"\n";
    let p = scan("s", script);
    let loads: Vec<(usize, String, String)> = p
        .iter()
        .filter_map(|q| match &q.kind {
            ProbeKind::Known {
                file,
                test: Test::Loads { via },
                ..
            } => Some((q.line, file.clone(), via.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        loads,
        vec![
            (
                17,
                "server/c.cjs".to_string(),
                "base_local (node)".to_string()
            ),
            (
                15,
                "server/a.cjs".to_string(),
                "wrap_all (node)".to_string()
            ),
            (
                16,
                "server/b.cjs".to_string(),
                "wrap_local (node)".to_string()
            ),
            (
                19,
                "server/d.cjs".to_string(),
                "wrap_star (node)".to_string()
            ),
        ],
        "{p:#?}"
    );
    // The bodies' own calls are no probes.
    for line in [5, 9, 18] {
        assert!(at(&p, line).is_empty(), "line {line}: {p:#?}");
    }
    let at_word = vec![Part::Lit(String::new()), Part::Var("@".into())];
    let lit_word = vec![Part::Lit("x".into())];
    let words: Vec<&[Part]> = vec![lit_word.as_slice(), at_word.as_slice()];
    let none = BTreeMap::new();
    assert!(passed_on(&words, 1, &none).is_empty());
    assert_eq!(passed_on(&words, 2, &none), BTreeSet::from([1]));
    assert_eq!(passed_on(&words, 3, &none), BTreeSet::from([2]));
    assert!(passed_on(&words, 0, &none).is_empty());
}

#[test]
fn a_pipe_on_the_next_line_and_a_captured_helper_read_a_grep_for_its_lines() {
    // The last two forms of #2878 item 1. A pipe continued on the next line (also past redirections there):
    let script = "grep 'x' \"$tree/core/server/b.cjs\" \\\n\
                  \x20 | sort\n\
                  grep 'x' \"$tree/core/server/b.cjs\" 2>/dev/null \\\n\
                  \x20 2>&1 | sort\n\
                  grep 'x' \"$tree/core/server/b.cjs\" \\\n\
                  \x20 || true\n";
    let p = scan("s", script);
    let shape = |p: &[Probe], line: usize| -> Option<Output> {
        match known(at_probe(p, line)).2 {
            Test::GrepOut { out, .. } => Some(*out),
            Test::Grep { .. } => None,
            other => panic!("line {line}: {other:?}"),
        }
    };
    assert_eq!(shape(&p, 1), Some(Output::Selected));
    assert_eq!(shape(&p, 3), Some(Output::Selected));
    assert_eq!(shape(&p, 5), None);
    assert_eq!(p.len(), 3, "{p:#?}");
    // A helper whose caller captures, pipes or reads its output (also through a helper that is read itself);
    // not one whose only caller ignores it, nor one called only from such a helper.
    let script = "h() {\n\
                  \x20 grep 'x' \"$tree/core/server/a.cjs\"\n\
                  }\n\
                  v=\"$(h)\"\n\
                  g() { grep 'y' \"$tree/core/server/b.cjs\"; }\n\
                  g | sort\n\
                  k() {\n\
                  \x20 grep 'z' \"$tree/core/server/c.cjs\"\n\
                  }\n\
                  k && echo ok\n\
                  outer() {\n\
                  \x20 inner\n\
                  }\n\
                  inner() { grep 'w' \"$tree/core/server/d.cjs\"; }\n\
                  n=\"$(outer)\"\n\
                  quiet() { grep 'u' \"$tree/core/server/e.cjs\"; }\n\
                  other() { quiet; }\n\
                  other\n";
    let p = scan("s", script);
    for line in [2, 5, 14] {
        assert_eq!(shape(&p, line), Some(Output::Selected), "line {line}");
    }
    for line in [8, 16] {
        assert_eq!(shape(&p, line), None, "line {line}");
    }
    assert_eq!(p.len(), 5, "{p:#?}");
    let lines: Vec<&str> = script.lines().collect();
    assert_eq!(
        captured_helper_lines(&lines)
            .into_iter()
            .collect::<Vec<_>>(),
        vec![0, 1, 2, 4, 10, 11, 12, 13]
    );
    assert!(!continues_into_pipe(&["a \\\\", "| b"], 0));
    assert!(continues_into_pipe(&["a \\", "  | b"], 0));
    assert!(!continues_into_pipe(&["a \\", "  || b"], 0));
}

#[test]
fn a_captured_read_of_a_file_word_with_several_values_names_each_file() {
    // Second review of the p25 F1 fix: `$(code_lines "$f")` over an `f` assigned twice (as a value or straight in
    // the here-string) named no file, so neither line was a probe at all (no "core" on the line).
    let script = "f=\"$tree/core/server/a.cjs\"\n\
                  f=\"$tree/core/server/b.cjs\"\n\
                  code=\"$(code_lines \"$f\")\"\n\
                  grep -q 'y' <<<\"$code\"\n\
                  grep -q 'y' <<<\"$(code_lines \"$f\")\"\n";
    let p = scan("s", script);
    for line in [4, 5] {
        let files: Vec<Option<&str>> = at(&p, line)
            .iter()
            .map(|k| match k {
                ProbeKind::Dynamic { file, .. } => file.as_deref(),
                other => panic!("line {line} not computed: {other:?}"),
            })
            .collect();
        assert_eq!(
            files,
            vec![Some("server/a.cjs"), Some("server/b.cjs")],
            "line {line}: {p:#?}"
        );
    }
    let base = tree(&[("server/b.cjs", "1\n")]);
    let after = tree(&[("server/b.cjs", "2\n")]);
    let e = flips(&p, &base, &after);
    assert_eq!((e.dynamic.len(), e.clean()), (2, false));
}

#[test]
fn literal_words_after_all_arguments_and_a_joined_star_keep_their_probes() {
    // Review of the F6 change (medium): `"$*"` is one word, so mm's `$2` is the literal after it; and a literal after
    // `"$@"` can be mm's `$2` when the caller passes fewer arguments. Both were skipped as pass-throughs.
    let script = "mm() {\n\
                  \x20 node -e 'require(process.argv[1])' \"$2\"\n\
                  }\n\
                  w() { mm \"$*\" \"$tree/core/server/x.cjs\"; }\n\
                  v() { mm \"$@\" \"$tree/core/server/y.cjs\"; }\n\
                  w a\n\
                  v a\n";
    let p = scan("s", script);
    let loads: Vec<(usize, String, String)> = p
        .iter()
        .filter_map(|q| match &q.kind {
            ProbeKind::Known {
                file,
                test: Test::Loads { via },
                ..
            } => Some((q.line, file.clone(), via.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        loads,
        vec![
            (4, "server/x.cjs".to_string(), "mm (node)".to_string()),
            (5, "server/y.cjs".to_string(), "mm (node)".to_string()),
        ],
        "{p:#?}"
    );
    let star = vec![Part::Lit(String::new()), Part::Var("*".into())];
    assert!(!all_args(&star) && joined_args(&star));
    assert!(all_args(&[Part::Var("*".into())]));
    assert_eq!(carried(&star, &BTreeMap::new(), 0), BTreeSet::from([1]));
}

#[test]
fn loop_splits_reach_a_fixed_point_and_a_script_ifs_keeps_them_computed() {
    // Review of the F5 change (low): x splits y, which a later loop sets too; before the fixed point x had only a.cjs.
    let script = "y=\"server/a.cjs\"\n\
                  f() { for x in $y; do grep -q p \"$tree/core/$x\"; done; }\n\
                  list=\"server/b.cjs\"\n\
                  for y in $list; do f; done\n";
    let p = scan("s", script);
    let files: Vec<Option<&str>> = at(&p, 2)
        .iter()
        .map(|k| match k {
            ProbeKind::Dynamic { file, .. } => file.as_deref(),
            other => panic!("not computed: {other:?}"),
        })
        .collect();
    assert_eq!(files, vec![Some("server/a.cjs"), Some("server/b.cjs")]);
    // `IFS=:` for the script: the split is not at blanks, so the words are also run-time values (listed).
    let all = all_assignments("IFS=:\nlist=\"a:b\"\nfor f in $list; do :; done\n");
    assert!(all.get("f").is_some_and(|v| v.contains(&run_time_value())));
    // A prefix `IFS= read` changes nothing for the script.
    let all = all_assignments("IFS= read -r q < x\nlist=\"a b\"\nfor g in $list; do :; done\n");
    assert_eq!(
        all.get("g"),
        Some(&vec![
            vec![Part::Lit("a".into())],
            vec![Part::Lit("b".into())]
        ])
    );
}
