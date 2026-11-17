//! The deletion train's "delete function" edits (council p17, pool item 8): for a stub that stays (other code still
//! uses the file) but whose refusal function the front made dead, exactly which lines change in core, computed from
//! the tree.
//!
//! [`plan_functions`] turns each [`Verdict::DeleteFunction`] of [`crate::classify`] into a [`FnPlan`], a list of
//! line [`Edit`]s, each holding the exact lines it replaces so a plan made at another SHA fails instead of editing
//! the wrong text:
//! - the function's top-level declaration (`function F(`, `async function F(`, `const F = `), with the comment
//!   block directly above it and one of the blank lines around it;
//! - its entry in `module.exports = { … }` (shorthand `F` or `F: F`), or a `module.exports.F = …` statement;
//! - its one-line guard in `server/index.cjs` ([`crate::train::is_guard`]);
//! - in the stub's tests (own tests and tests naming the stub): the top-level `test(`/`it(`/`describe(` statements
//!   naming F, the helpers that call it and the statements using those helpers, and F (plus every name the edit
//!   leaves unused) in the test's destructured `require` of the stub.
//!
//! Anything else is [`FnPlan::manual`] and [`apply_functions`] refuses the plan: the function used inside the stub
//! by something that stays, another production file calling it (a guard of another shape, a bound
//! `x.F`, a destructured import), a test statement that also covers something that stays (it names another core file,
//! or an export of the stub F's removal does not make dead), a test file the edit would leave without a test, a
//! file that does not lex cleanly ([`crate::jsspan`]).
//!
//! [`check_functions`] is the post-condition: the stub defines and exports no F, no production line calls it with
//! the stub, no test names it with the stub, and no server file is newly unreached ([`crate::reach`]).
//!
//! No I/O and no production caller (inert): `route-pins-train --functions` reads the directories and prints the plan.

use crate::jsspan::{lex, word_positions, Lexed};
use crate::recheck::{quoted_ref, Tree};
use crate::train::{is_guard, Stage, INDEX};
use crate::{reach, Assessment, Verdict};
use std::collections::{BTreeMap, BTreeSet};

/// One replacement of whole lines in one file: lines `start..start + before.len()` (1-based) must read `before`
/// (line ends excluded, a trailing `\r` ignored) and become `after`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub path: String,
    pub start: usize,
    pub before: Vec<String>,
    pub after: Vec<String>,
    /// What the edit is, for the report (`definition`, `export`, `guard`, `test`, `import`).
    pub what: &'static str,
}

impl Edit {
    /// The last line the edit replaces (1-based, inclusive).
    pub fn end(&self) -> usize {
        (self.start + self.before.len()).saturating_sub(1)
    }
}

/// The core edits for one refusal function inside a stub that stays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnPlan {
    pub file: String,
    pub function: String,
    /// [`Stage::Plain`] when no test changes, [`Stage::EditTests`] when the plan edits tests (computed here, not by
    /// hand), [`Stage::Held`] for Diary stubs while the storage move holds Diary work.
    pub stage: Stage,
    pub edits: Vec<Edit>,
    /// Why the plan is not mechanical (`path:line: reason`). Non-empty = [`apply_functions`] refuses it.
    pub manual: Vec<String>,
    /// Names of the stub that only the function used (left in place: still exported; a later edit may drop them).
    pub dead_with_function: Vec<String>,
    /// Whether index.cjs still names `require('./X')` once the guard is gone. noevia's supervisor and assembler read
    /// the stub's owner from that probe: `false` means the same release pair needs the retired-stubs line (or the
    /// probe changed), or the pairing reads Node as the owner and refuses the front.
    pub index_marker_kept: bool,
}

impl FnPlan {
    /// Whether [`apply_functions`] may make this plan's edits.
    pub fn mechanical(&self) -> bool {
        !matches!(self.stage, Stage::Held(_))
            && self.manual.is_empty()
            && self.edits.iter().any(|e| e.what == "definition")
            && self.edits.iter().any(|e| e.what == "guard")
    }
}

fn basename(file: &str) -> &str {
    file.rsplit('/').next().unwrap_or(file)
}

fn own_test(file: &str, test: &str) -> bool {
    let stem = basename(file);
    let stem = stem.strip_suffix(".cjs").unwrap_or(stem);
    basename(test)
        .strip_prefix(stem)
        .is_some_and(|rest| rest.starts_with('.'))
}

fn is_test_or_doc(path: &str) -> bool {
    reach::is_test(path)
        || path.ends_with(".md")
        || path.starts_with("docs/")
        || path.contains("/fixtures/")
}

/// The text's lines, split on `\n` only (a `\r` stays on its line, so CRLF files are rewritten as they were).
fn split_lines(text: &str) -> Vec<&str> {
    let mut v: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') {
        v.pop();
    }
    v
}

fn line_text<'a>(lines: &[&'a str], i: usize) -> &'a str {
    lines.get(i).copied().unwrap_or("")
}

fn edit(
    path: &str,
    lines: &[&str],
    from: usize,
    to: usize,
    after: Vec<String>,
    what: &'static str,
) -> Edit {
    Edit {
        path: path.to_string(),
        start: from + 1,
        before: (from..=to)
            .map(|i| line_text(lines, i).to_string())
            .collect(),
        after,
        what,
    }
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

/// The declared name of a top-level statement's first line, with whether it is a function declaration or a
/// `const`/`let`/`var` binding (destructuring has no single name: none).
fn declared_name(first: &str) -> Option<(&str, bool)> {
    let t = first.trim_start();
    let (rest, func) = if let Some(r) = t.strip_prefix("async function ") {
        (r, true)
    } else if let Some(r) = t.strip_prefix("function ") {
        (r, true)
    } else {
        let r = t
            .strip_prefix("const ")
            .or_else(|| t.strip_prefix("let "))
            .or_else(|| t.strip_prefix("var "))?;
        (r, false)
    };
    let rest = rest.trim_start().trim_start_matches('*').trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
        .unwrap_or(rest.len());
    let name = rest.get(..end).filter(|n| !n.is_empty())?;
    Some((name, func))
}

/// The statement's text (its lines joined with `\n`).
fn stmt_text(lines: &[&str], (from, to): (usize, usize)) -> String {
    (from..=to)
        .map(|i| line_text(lines, i))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A half-open pair of positions (bytes or lines, as the user says).
type Span = (usize, usize);
/// `braced_entries`' result: the brace span's start and end, then each entry's span.
type BracedEntries = (usize, usize, Vec<Span>);

/// The entries of the first `{ … }` after `after` in `stmt`, as trimmed byte spans: `(start, end, text)`.
fn braced_entries(stmt: &str, after: usize) -> Option<BracedEntries> {
    let lx = lex(stmt);
    if lx.broken.is_some() {
        return None;
    }
    let open =
        (after..stmt.len()).find(|&i| lx.is_code(i) && stmt.as_bytes().get(i) == Some(&b'{'))?;
    let close = lx.matching(stmt, open)?;
    let bytes = stmt.as_bytes();
    let mut entries = Vec::new();
    let mut depth = 0usize;
    let mut start = open + 1;
    for i in open + 1..=close {
        let b = bytes.get(i).copied().unwrap_or(b'}');
        let code = lx.is_code(i);
        if !code {
            continue;
        }
        if matches!(b, b'(' | b'[' | b'{') {
            depth += 1;
        } else if matches!(b, b')' | b']') || (b == b'}' && i != close) {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && (b == b',' || i == close) {
            let raw = stmt.get(start..i).unwrap_or("");
            let lead = raw.len() - raw.trim_start().len();
            let t = raw.trim();
            if !t.is_empty() {
                entries.push((start + lead, start + lead + t.len()));
            }
            start = i + 1;
        }
    }
    Some((open, close, entries))
}

/// `stmt` without the braced entries for which `drop` holds (shorthand names), keeping the separators of the rest;
/// `None` when an entry to drop is not a plain name (`F: F` counts as plain), the braces are not found, or nothing
/// would be left.
fn drop_entries(stmt: &str, after: usize, drop: &dyn Fn(&str) -> bool) -> Option<String> {
    let mut s = stmt.to_string();
    loop {
        let (_, _, entries) = braced_entries(&s, after)?;
        let texts: Vec<&str> = entries
            .iter()
            .map(|(a, b)| s.get(*a..*b).unwrap_or(""))
            .collect();
        let Some(k) = texts.iter().position(|t| drop(entry_name(t))) else {
            return Some(s);
        };
        let (a, b) = *entries.get(k)?;
        let t: &str = texts.get(k)?;
        let name = entry_name(t);
        if t != name && t.replace(' ', "") != format!("{name}:{name}") {
            return None;
        }
        if entries.len() == 1 {
            return None;
        }
        let range = if let Some((next, _)) = entries.get(k + 1) {
            a..*next
        } else {
            let (_, prev_end) = *entries.get(k.checked_sub(1)?)?;
            prev_end..b
        };
        s.replace_range(range, "");
    }
}

/// The bound name of an entry (`a`, `a: b` → `a`, `...rest` → `rest`).
fn entry_name(t: &str) -> &str {
    let t = t.trim().trim_start_matches("...");
    let end = t
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
        .unwrap_or(t.len());
    t.get(..end).unwrap_or("")
}

/// Code hits of `word` (a whole identifier, also as `x.word`) on 0-based lines `from..=to`.
fn code_hits(text: &str, lx: &Lexed, (from, to): (usize, usize), word: &str, member: bool) -> bool {
    let start = lx.line_start.get(from).copied().unwrap_or(text.len());
    let end = lx.line_start.get(to + 1).copied().unwrap_or(text.len());
    word_positions(text, start, end, word, member)
        .into_iter()
        .any(|p| lx.is_code(p))
}

/// Any hit of `word` on those lines, code or string (tests find guards by searching index.cjs's text).
fn any_hits(text: &str, lx: &Lexed, (from, to): (usize, usize), word: &str) -> bool {
    let start = lx.line_start.get(from).copied().unwrap_or(text.len());
    let end = lx.line_start.get(to + 1).copied().unwrap_or(text.len());
    !word_positions(text, start, end, word, true).is_empty()
}

/// Quoted `.cjs` names on those lines other than the stub's and index.cjs.
fn other_files(text: &str, stub: &str) -> Vec<String> {
    let mut out = BTreeSet::new();
    for (i, _) in text.match_indices(".cjs") {
        let after = text.get(i + 4..).and_then(|t| t.chars().next());
        if !after.is_some_and(|c| matches!(c, '\'' | '"' | '`')) {
            continue;
        }
        let head = text.get(..i).unwrap_or("");
        let start = head
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/')))
            .map_or(0, |p| p + 1);
        let name = text.get(start..i + 4).unwrap_or("");
        let base = basename(name);
        if base != basename(stub) && base != "index.cjs" && !base.is_empty() {
            out.insert(base.to_string());
        }
    }
    out.into_iter().collect()
}

struct Stub<'a> {
    text: &'a str,
    lines: Vec<&'a str>,
    lx: Lexed,
    stmts: Vec<(usize, usize)>,
}

impl<'a> Stub<'a> {
    fn new(text: &'a str) -> Self {
        let lx = lex(text);
        let stmts = lx.statements(text);
        Stub {
            text,
            lines: split_lines(text),
            lx,
            stmts,
        }
    }
}

/// Whether a top-level statement's last line ends it (`;` or `}`): a statement whose brackets close before its
/// end (`const f = (a) =>` then the body on the next line, a `.chain()` on the next line) is split by depth alone,
/// and editing only its first line would leave broken JavaScript.
fn whole_statement(lines: &[&str], (_, to): (usize, usize)) -> bool {
    let last = line_text(lines, to).trim_end();
    let last = last.split("//").next().unwrap_or(last).trim_end();
    last.ends_with(';') || last.ends_with('}')
}

/// The definition's line range (comment block above included, one surrounding blank line included) or why not.
fn definition(stub: &Stub, function: &str) -> Result<(Span, Span), String> {
    let found: Vec<(usize, usize)> = stub
        .stmts
        .iter()
        .copied()
        .filter(|(f, _)| {
            declared_name(line_text(&stub.lines, *f)).is_some_and(|(n, _)| n == function)
        })
        .collect();
    let [stmt] = found.as_slice() else {
        return Err(format!(
            "{} top-level declarations of {function}",
            found.len()
        ));
    };
    let (from, to) = *stmt;
    if !whole_statement(&stub.lines, *stmt) {
        return Err(format!(
            "line {}: the declaration of {function} does not end on its last line",
            from + 1
        ));
    }
    let mut top = from;
    while top > 0 {
        let raw = line_text(&stub.lines, top - 1);
        let above = raw.trim();
        let comment = above.starts_with("//") || above.starts_with("/*") || above.starts_with('*');
        // Only comment text: a `* 1024;` continuation of code above is code.
        let first = stub.lx.line_start.get(top - 1).copied().unwrap_or(0)
            + (raw.len() - raw.trim_start().len());
        if !comment
            || stub.lx.is_code(first)
            || stub.lx.line_depth.get(top - 1).copied().unwrap_or(0) != 0
        {
            break;
        }
        top -= 1;
    }
    let mut bottom = to;
    let above_blank = top == 0 || blank(line_text(&stub.lines, top - 1));
    if above_blank && to + 1 < stub.lines.len() && blank(line_text(&stub.lines, to + 1)) {
        bottom = to + 1;
    } else if top > 0 && blank(line_text(&stub.lines, top - 1)) && to + 1 >= stub.lines.len() {
        top -= 1;
    }
    Ok(((top, bottom), *stmt))
}

/// The top-level names of the stub other than `function` that are used only inside `function`'s statement (and the
/// export statement): they become dead with it.
fn dead_with(
    stub: &Stub,
    function: &str,
    def: (usize, usize),
    exports: &[(usize, usize)],
) -> Vec<String> {
    let mut out = Vec::new();
    for &(f, t) in &stub.stmts {
        let Some((name, _)) = declared_name(line_text(&stub.lines, f)) else {
            continue;
        };
        if name == function || (f, t) == def {
            continue;
        }
        let used_in = |r: (usize, usize)| code_hits(stub.text, &stub.lx, r, name, false);
        let in_def = used_in(def);
        let elsewhere = stub
            .stmts
            .iter()
            .any(|&r| r != def && r != (f, t) && !exports.contains(&r) && used_in(r));
        if in_def && !elsewhere {
            out.push(name.to_string());
        }
    }
    out
}

/// The plan for one stub and refusal function (see the module doc).
fn plan_one(tree: &Tree, file: &str, function: &str, stage: Stage) -> FnPlan {
    let mut plan = FnPlan {
        file: file.to_string(),
        function: function.to_string(),
        stage,
        edits: Vec::new(),
        manual: Vec::new(),
        dead_with_function: Vec::new(),
        index_marker_kept: false,
    };
    let Some(text) = tree.get(file) else {
        plan.manual.push(format!("{file}: not in the tree"));
        return plan;
    };
    let stub = Stub::new(text);
    if let Some(b) = &stub.lx.broken {
        plan.manual.push(format!("{file}: does not lex: {b}"));
        return plan;
    }
    match definition(&stub, function) {
        Err(e) => plan.manual.push(format!("{file}: {e}")),
        Ok(((top, bottom), def)) => {
            plan.edits.push(edit(
                file,
                &stub.lines,
                top,
                bottom,
                Vec::new(),
                "definition",
            ));
            // The export, and every other use inside the stub.
            let mut exports = Vec::new();
            let mut seen_export = false;
            for &r in &stub.stmts {
                if r == def || !code_hits(stub.text, &stub.lx, r, function, true) {
                    continue;
                }
                let st = stmt_text(&stub.lines, r);
                let first = line_text(&stub.lines, r.0).trim_start();
                if first.starts_with(&format!("module.exports.{function} =")) {
                    plan.edits
                        .push(edit(file, &stub.lines, r.0, r.1, Vec::new(), "export"));
                    exports.push(r);
                } else if first.starts_with("module.exports = {") {
                    seen_export = true;
                    match drop_entries(&st, 0, &|n| n == function) {
                        Some(new) if new != st => {
                            let after = new.split('\n').map(str::to_string).collect();
                            plan.edits.push(edit(file, &stub.lines, r.0, r.1, after, "export"));
                            exports.push(r);
                        }
                        _ => plan.manual.push(format!(
                            "{file}:{}: the export of {function} is not a plain entry (or the only one)",
                            r.0 + 1
                        )),
                    }
                } else {
                    plan.manual.push(format!(
                        "{file}:{}: {function} is used by code that stays",
                        r.0 + 1
                    ));
                }
            }
            if exports.is_empty() && !seen_export {
                plan.manual
                    .push(format!("{file}: no export of {function} found"));
            }
            // Every module.exports statement (with or without the function) is an export, not a use.
            let export_stmts: Vec<(usize, usize)> = stub
                .stmts
                .iter()
                .copied()
                .filter(|(f, _)| {
                    line_text(&stub.lines, *f)
                        .trim_start()
                        .starts_with("module.exports")
                })
                .collect();
            plan.dead_with_function = dead_with(&stub, function, def, &export_stmts);
        }
    }
    production_uses(tree, file, function, &mut plan);
    test_edits(tree, file, function, &mut plan);
    plan.index_marker_kept = index_marker_kept(tree, file, &plan.edits);
    if matches!(plan.stage, Stage::Plain) && plan.edits.iter().any(|e| reach::is_test(&e.path)) {
        plan.stage = Stage::EditTests;
    }
    plan
}

/// Whether index.cjs, without the plan's guard lines, still contains the stub's `require('./X')` marker.
fn index_marker_kept(tree: &Tree, file: &str, edits: &[Edit]) -> bool {
    let Some(index) = tree.get(INDEX) else {
        return false;
    };
    let marker = format!(
        "require('./{}')",
        file.strip_prefix("server/").unwrap_or(file)
    );
    split_lines(index).iter().enumerate().any(|(i, l)| {
        l.contains(&marker)
            && !edits
                .iter()
                .any(|e| e.path == INDEX && e.what == "guard" && e.start == i + 1)
    })
}

/// index.cjs guards, and every other production use of the function with the stub (manual).
fn production_uses(tree: &Tree, file: &str, function: &str, plan: &mut FnPlan) {
    let name = basename(file);
    for (path, text) in tree {
        if path == file || is_test_or_doc(path) || !text.contains(name) {
            continue;
        }
        let lines = split_lines(text);
        let mut bound: Vec<String> = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            let t = l.trim_start();
            if t.starts_with("//")
                || t.starts_with('*')
                || t.starts_with("/*")
                || !quoted_ref(l, name)
            {
                continue;
            }
            if path == INDEX && is_guard(l, file, function) {
                plan.edits
                    .push(edit(path, &lines, i, i, Vec::new(), "guard"));
                continue;
            }
            if !word_positions(l, 0, l.len(), function, true).is_empty() {
                plan.manual
                    .push(format!("{path}:{}: names {function} with the stub", i + 1));
                continue;
            }
            if let Some((n, false)) = declared_name(l) {
                if t.contains("= require(") {
                    bound.push(n.to_string());
                }
            }
        }
        for n in bound {
            let call = format!("{n}.{function}");
            for (i, l) in lines.iter().enumerate() {
                if !word_positions(l, 0, l.len(), &call, false).is_empty() {
                    plan.manual
                        .push(format!("{path}:{}: calls {function} through `{n}`", i + 1));
                }
            }
        }
    }
    // A guard found by is_guard but in the braceless body of the line above changes that statement: manual.
    if let Some(index) = tree.get(INDEX) {
        let lines = split_lines(index);
        for e in plan.edits.iter().filter(|e| e.what == "guard") {
            let above = line_text(&lines, e.start.saturating_sub(2)).trim_end();
            if e.start > 1 && (above.ends_with(')') || above.ends_with("else")) {
                plan.manual.push(format!(
                    "{INDEX}:{}: the guard is the body of the line above",
                    e.start
                ));
            }
        }
    }
}

/// The tests' edits (see the module doc), or manual lines.
fn test_edits(tree: &Tree, file: &str, function: &str, plan: &mut FnPlan) {
    let stub_text = tree.get(file).map(String::as_str).unwrap_or("");
    let stub = Stub::new(stub_text);
    // The stub's exports that stay alive: a test statement using one covers something that stays.
    let dead: BTreeSet<&str> = plan.dead_with_function.iter().map(String::as_str).collect();
    let live_exports: Vec<String> = stub
        .stmts
        .iter()
        .filter(|(f, _)| {
            line_text(&stub.lines, *f)
                .trim_start()
                .starts_with("module.exports")
        })
        .flat_map(|&r| {
            let st = stmt_text(&stub.lines, r);
            braced_entries(&st, 0)
                .map(|(_, _, es)| {
                    es.iter()
                        .map(|(a, b)| entry_name(st.get(*a..*b).unwrap_or("")).to_string())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .filter(|n| n != function && !dead.contains(n.as_str()))
        .collect();
    for (path, text) in tree {
        if !reach::is_test(path) || path == file {
            continue;
        }
        // A test of the stub: it requires the stub (resolved, not by file name: core has two `chat-framing.cjs`),
        // names it in a string (the source-order tests), or is its own test in the same directory.
        let names_stub = requires_file(tree, path, text, file) || names_index_spec(text, file);
        if !names_stub && !(own_test(file, path) && dir_of(file) == dir_of(path)) {
            continue;
        }
        let lines = split_lines(text);
        let lx = lex(text);
        if let Some(b) = &lx.broken {
            if text.contains(function) {
                plan.manual.push(format!("{path}: does not lex: {b}"));
            }
            continue;
        }
        let stmts = lx.statements(text);
        // Statements naming the function; then the helpers among them pull in their users, to a fixed point.
        let mut take: BTreeSet<(usize, usize)> = stmts
            .iter()
            .copied()
            .filter(|&r| {
                any_hits(text, &lx, r, function) && !is_stub_import(tree, path, &lines, r, file)
            })
            .collect();
        loop {
            let helpers: Vec<String> = take
                .iter()
                .filter_map(|&(f, _)| {
                    declared_name(line_text(&lines, f)).map(|(n, _)| n.to_string())
                })
                .collect();
            let more: Vec<(usize, usize)> = stmts
                .iter()
                .copied()
                .filter(|r| !take.contains(r) && !is_stub_import(tree, path, &lines, *r, file))
                .filter(|&r| helpers.iter().any(|h| code_hits(text, &lx, r, h, false)))
                .collect();
            if more.is_empty() {
                break;
            }
            take.extend(more);
        }
        if take.is_empty()
            && !stmts.iter().any(|&r| {
                is_stub_import(tree, path, &lines, r, file)
                    && code_hits(text, &lx, r, function, false)
            })
        {
            continue;
        }
        let mut bad = Vec::new();
        for &r in &take {
            let first = line_text(&lines, r.0).trim_start();
            let st = stmt_text(&lines, r);
            let is_case = ["test(", "it(", "describe(", "test.skip(", "test.only("]
                .iter()
                .any(|p| first.starts_with(p));
            let is_helper = declared_name(first).is_some();
            if !whole_statement(&lines, r) {
                bad.push(format!(
                    "{path}:{}: a statement naming {function} that does not end on its last line",
                    r.0 + 1
                ));
                continue;
            }
            if !is_case && !is_helper {
                bad.push(format!(
                    "{path}:{}: a statement naming {function} that is not a test or helper",
                    r.0 + 1
                ));
                continue;
            }
            let others = other_files(&st, file);
            if !others.is_empty() {
                bad.push(format!(
                    "{path}:{}: also covers {}",
                    r.0 + 1,
                    others.join(", ")
                ));
            }
            let live: Vec<&String> = live_exports
                .iter()
                .filter(|n| code_hits(text, &lx, r, n, true))
                .collect();
            if !live.is_empty() {
                bad.push(format!(
                    "{path}:{}: also covers {}",
                    r.0 + 1,
                    live.iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        let remaining_cases = stmts
            .iter()
            .filter(|r| !take.contains(*r))
            .filter(|&&(f, _)| {
                let t = line_text(&lines, f).trim_start();
                t.starts_with("test(") || t.starts_with("it(") || t.starts_with("describe(")
            })
            .count();
        if remaining_cases == 0 && !take.is_empty() {
            bad.push(format!(
                "{path}: the edit would leave no test (delete the file by hand)"
            ));
        }
        if !bad.is_empty() {
            plan.manual.extend(bad);
            continue;
        }
        // Removed statements, each with one blank line after it when it sits between blanks.
        let mut covered: BTreeSet<usize> = BTreeSet::new();
        for &(f, t) in &take {
            let mut top = f;
            while top > 0 {
                let above = line_text(&lines, top - 1).trim();
                if !(above.starts_with("//")
                    && lx.line_depth.get(top - 1).copied().unwrap_or(0) == 0)
                {
                    break;
                }
                top -= 1;
            }
            let mut bottom = t;
            if (top == 0 || blank(line_text(&lines, top - 1)))
                && t + 1 < lines.len()
                && blank(line_text(&lines, t + 1))
            {
                bottom = t + 1;
            }
            covered.extend(top..=bottom);
        }
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for i in covered {
            match runs.last_mut() {
                Some((_, e)) if *e + 1 == i => *e = i,
                _ => runs.push((i, i)),
            }
        }
        // The stub's destructured import: drop the function and every name nothing left uses.
        let kept_text: String = lines
            .iter()
            .enumerate()
            .filter(|(i, _)| !runs.iter().any(|(a, b)| a <= i && i <= b))
            .map(|(_, l)| *l)
            .collect::<Vec<_>>()
            .join("\n");
        let kept_lx = lex(&kept_text);
        let mut import_edits = Vec::new();
        let mut import_bad = Vec::new();
        for &r in stmts
            .iter()
            .filter(|&&r| is_stub_import(tree, path, &lines, r, file))
        {
            let st = stmt_text(&lines, r);
            let first = line_text(&lines, r.0);
            let used = |n: &str| {
                // Uses outside the import itself: the kept text has the import once.
                let total = word_positions(&kept_text, 0, kept_text.len(), n, false)
                    .into_iter()
                    .filter(|p| kept_lx.is_code(*p))
                    .count();
                total > 1
            };
            if let Some((n, false)) = declared_name(first) {
                // `const x = require('./stub')`: removed when nothing uses x any more.
                if !used(n) {
                    runs.push((r.0, r.1));
                }
                continue;
            }
            if !code_hits(text, &lx, r, function, false) && take.is_empty() {
                continue;
            }
            let eq = st.find('=').unwrap_or(0);
            let lhs = st.get(..eq).unwrap_or("");
            match drop_entries(lhs, 0, &|n| n == function || !used(n)) {
                Some(new_lhs) if new_lhs != lhs => {
                    let new = format!("{new_lhs}{}", st.get(eq..).unwrap_or(""));
                    import_edits.push(edit(
                        path,
                        &lines,
                        r.0,
                        r.1,
                        new.split('\n').map(str::to_string).collect(),
                        "import",
                    ));
                }
                Some(_) => {}
                None => {
                    // The whole import goes only when every entry is a plain name that goes; a renamed, defaulted
                    // or rest entry (`refuseOwned: r`, `B = 5`, `...rest`) is the train's to edit by hand.
                    let all_go = braced_entries(lhs, 0).is_some_and(|(_, _, es)| {
                        es.iter().all(|(a, b)| {
                            let t = lhs.get(*a..*b).unwrap_or("");
                            let n = entry_name(t);
                            let plain = t == n || t.replace(' ', "") == format!("{n}:{n}");
                            plain && (n == function || !used(n))
                        })
                    });
                    if all_go {
                        runs.push((r.0, r.1));
                    } else {
                        import_bad.push(format!(
                            "{path}:{}: the import of {function} is not a plain entry",
                            r.0 + 1
                        ));
                    }
                }
            }
        }
        if !import_bad.is_empty() {
            plan.manual.extend(import_bad);
            continue;
        }
        runs.sort();
        for (a, b) in runs {
            plan.edits
                .push(edit(path, &lines, a, b, Vec::new(), "test"));
        }
        plan.edits.extend(import_edits);
    }
}

/// Whether the statement is a `require` of the stub (a binding or a destructuring), nothing else.
fn is_stub_import(
    tree: &Tree,
    path: &str,
    lines: &[&str],
    (from, to): (usize, usize),
    file: &str,
) -> bool {
    let st = stmt_text(lines, (from, to));
    let t = st.trim_start();
    (t.starts_with("const ") || t.starts_with("let ") || t.starts_with("var "))
        && st.matches("require(").count() == 1
        && requires_file(tree, path, &st, file)
        && st.trim_end().ends_with(");")
}

/// Whether a static `require` in `text` (of the file at `path`) resolves to `file` ([`reach::resolve`]).
fn requires_file(tree: &Tree, path: &str, text: &str, file: &str) -> bool {
    let none = BTreeSet::new();
    reach::requires(text)
        .into_iter()
        .any(|spec| reach::resolve(tree, &none, path, spec).as_deref() == Some(file))
}

/// Whether `text` names the stub as index.cjs requires it (`'./routes/x.cjs'`, any quote): the source-order tests
/// search index.cjs's text for the guard.
fn names_index_spec(text: &str, file: &str) -> bool {
    let rel = file.strip_prefix("server/").unwrap_or(file);
    ['\'', '"', '`']
        .iter()
        .any(|q| text.contains(&format!("{q}./{rel}{q}")))
}

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

/// The train's function plans for the [`Verdict::DeleteFunction`] verdicts in `list`, in list order.
pub fn plan_functions(tree: &Tree, list: &[Assessment]) -> Vec<FnPlan> {
    list.iter()
        .filter(|a| matches!(a.verdict, Verdict::DeleteFunction { .. }))
        .map(|a| {
            let stage = if a.file.contains("diary") {
                Stage::Held("Diary: the storage move holds Diary work")
            } else {
                Stage::Plain
            };
            plan_one(tree, &a.file, &a.function, stage)
        })
        .collect()
}

/// Makes the edits of every plan in `stages` on a copy of `tree`. Refuses (naming the plan) a plan in those stages
/// that is not [`FnPlan::mechanical`], an edit whose lines differ from the tree, and two edits that overlap.
pub fn apply_functions(tree: &Tree, plans: &[FnPlan], stages: &[Stage]) -> Result<Tree, String> {
    let mut by_file: BTreeMap<&str, Vec<(&Edit, &str)>> = BTreeMap::new();
    for p in plans.iter().filter(|p| stages.contains(&p.stage)) {
        if !p.mechanical() {
            return Err(format!(
                "{} {}: not mechanical ({} manual)",
                p.file,
                p.function,
                p.manual.len()
            ));
        }
        for e in &p.edits {
            by_file
                .entry(e.path.as_str())
                .or_default()
                .push((e, p.file.as_str()));
        }
    }
    let mut out = tree.clone();
    for (path, mut edits) in by_file {
        let Some(text) = tree.get(path) else {
            return Err(format!("{path} is not in the tree"));
        };
        let trailing = text.ends_with('\n');
        let mut lines: Vec<String> = split_lines(text).into_iter().map(str::to_string).collect();
        edits.sort_by_key(|(e, _)| std::cmp::Reverse(e.start));
        let mut floor = usize::MAX;
        for (e, owner) in edits {
            if e.end() >= floor {
                return Err(format!("{owner}: {path}:{} overlaps another edit", e.start));
            }
            let from = e
                .start
                .checked_sub(1)
                .ok_or_else(|| format!("{owner}: {path}: line 0"))?;
            let now: Vec<&str> = lines
                .get(from..from + e.before.len())
                .map(|s| s.iter().map(String::as_str).collect())
                .unwrap_or_default();
            let same = now.len() == e.before.len()
                && now
                    .iter()
                    .zip(&e.before)
                    .all(|(a, b)| a.trim_end_matches('\r') == b.trim_end_matches('\r'));
            if !same {
                return Err(format!(
                    "{owner}: {path}:{} does not read as planned ({}) in this tree",
                    e.start, e.what
                ));
            }
            let _removed: Vec<String> = lines
                .splice(from..from + e.before.len(), e.after.iter().cloned())
                .collect();
            floor = e.start;
        }
        let mut joined = lines.join("\n");
        if trailing && !lines.is_empty() {
            joined.push('\n');
        }
        out.insert(path.to_string(), joined);
    }
    Ok(out)
}

/// What is wrong with a tree after [`apply_functions`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FnProblem {
    /// The stub still declares or exports the function, or code in it still uses it.
    StillInStub {
        file: String,
        function: String,
        line: usize,
    },
    /// A production line still names the function with the stub.
    StillCalled {
        file: String,
        function: String,
        at: String,
    },
    /// A test naming the stub still names the function.
    TestStillNames {
        file: String,
        function: String,
        test: String,
    },
    /// A server source the request graph reached before is unreached now.
    Stranded { file: String },
    /// An edited file that lexed cleanly before does not now ([`crate::jsspan`]).
    Broken { path: String, why: String },
}

/// The post-condition of a function step (see the module doc), for every plan in `plans`.
pub fn check_functions(before: &Tree, after: &Tree, plans: &[FnPlan]) -> Vec<FnProblem> {
    let mut out = Vec::new();
    for p in plans {
        let name = basename(&p.file);
        if let Some(text) = after.get(&p.file) {
            let lx = lex(text);
            for line in 0..lx.lines() {
                if code_hits(text, &lx, (line, line), &p.function, false) {
                    out.push(FnProblem::StillInStub {
                        file: p.file.clone(),
                        function: p.function.clone(),
                        line: line + 1,
                    });
                }
            }
        }
        for (path, text) in after {
            if path == &p.file || !text.contains(name) {
                continue;
            }
            let test = reach::is_test(path);
            if is_test_or_doc(path) && !test {
                continue;
            }
            let mut hit = false;
            for (i, l) in text.lines().enumerate() {
                // Production: any quoted path with the file name (a superset); tests: as the planner finds them.
                let names = if test {
                    requires_file(after, path, l, &p.file) || names_index_spec(l, &p.file)
                } else {
                    quoted_ref(l, name)
                };
                if names && !word_positions(l, 0, l.len(), &p.function, true).is_empty() {
                    hit = true;
                    if !test {
                        out.push(FnProblem::StillCalled {
                            file: p.file.clone(),
                            function: p.function.clone(),
                            at: format!("{path}:{}", i + 1),
                        });
                    }
                }
            }
            if test
                && (hit
                    || (own_test(&p.file, path)
                        && dir_of(&p.file) == dir_of(path)
                        && text.contains(&format!("{}(", p.function))))
            {
                out.push(FnProblem::TestStillNames {
                    file: p.file.clone(),
                    function: p.function.clone(),
                    test: path.clone(),
                });
            }
        }
    }
    for (path, text) in after {
        let Some(old) = before.get(path) else {
            continue;
        };
        if old == text || lex(old).broken.is_some() {
            continue;
        }
        if let Some(why) = lex(text).broken {
            out.push(FnProblem::Broken {
                path: path.clone(),
                why,
            });
        }
    }
    let none = BTreeSet::new();
    let was = reach::reached(before, &none);
    let now = reach::reached(after, &none);
    for f in was.difference(&now) {
        if after.contains_key(f) {
            out.push(FnProblem::Stranded { file: f.clone() });
        }
    }
    out
}

/// Markdown: one row per plan, then each plan's edits and manual lines.
pub fn report(plans: &[FnPlan]) -> String {
    let mut s = String::from("| Stub | Function | Stage | Mechanical | Edits | Manual | Dead with it | index.cjs marker after |\n|---|---|---|---|---|---|---|---|\n");
    for p in plans {
        s.push_str(&format!(
            "| `{}` | `{}` | {} | {} | {} | {} | {} | {} |\n",
            p.file,
            p.function,
            p.stage.label(),
            if p.mechanical() { "yes" } else { "no" },
            p.edits.len(),
            p.manual.len(),
            if p.dead_with_function.is_empty() {
                "-".to_string()
            } else {
                p.dead_with_function.join(", ")
            },
            if p.index_marker_kept {
                "kept"
            } else {
                "gone: retired line needed"
            }
        ));
    }
    for p in plans {
        s.push_str(&format!("\n### `{}` `{}`\n\n", p.file, p.function));
        for e in &p.edits {
            s.push_str(&format!(
                "- {} `{}`:{}-{} ({} -> {} lines)\n",
                e.what,
                e.path,
                e.start,
                e.end(),
                e.before.len(),
                e.after.len()
            ));
        }
        for m in &p.manual {
            s.push_str(&format!("- manual: {m}\n"));
        }
        if let Stage::Held(why) = p.stage {
            s.push_str(&format!("- held: {why}\n"));
        }
    }
    s
}

#[cfg(test)]
#[path = "train_fn_tests.rs"]
mod tests;
