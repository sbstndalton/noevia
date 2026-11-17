//! noevia's content probes of core files (council p20, pool item 8), so a deletion train sees every assembler or
//! supervisor check whose answer its core edits change, before anything is written.
//!
//! The pairing blocks of `deploy/tools/assemble-release.sh` and `build/web-supervisor.sh` read core three ways: the
//! file's existence and `require('./X')` markers in index.cjs (counted by [`crate::train::pairing_sites`]), and the
//! file's CONTENT: `code_has "$tree/core/F" '<ERE>'` (lines that are not `//` or `/* */` comment lines),
//! `grep -q[FEx] '<pat>' <<<"$(code_lines "$tree/core/F")"` (lines not starting with `//`, `/*`, `*` or `#`), a plain
//! `grep -q… '<pat>' "$tree/core/F"`, and `core_requires "$tree/core/F" ./m` (a tokenized `require('./m')` call). A
//! function deletion that drops `refuseOwned` or an `OWNED_ROUTES` line can flip such a probe without touching any
//! marker, and the release then refuses (or worse, a negated probe starts passing). This module:
//!
//! * [`scan`]: every probe of a core file in a script, by line, with its file, line filter and test; a probe with a
//!   part computed at run time (a loop variable in the pattern, a file from a function argument) is
//!   [`ProbeKind::Dynamic`] and listed, never evaluated;
//! * [`answer`]: the probe's answer on a tree, with the scripts' exact filters ([`Filter`]) and GNU grep's rules
//!   (via [`crate::ere`]); an unsupported pattern is [`Answer::Unchecked`], never a guess;
//! * [`flips`]: the probes whose answer differs between the tree before and after the train's edits, plus the ones
//!   that could not be decided on a changed file. `route-pins-train --noevia DIR` refuses `--apply` on either.
//!
//! Shell is read word by word (quotes, `$var`, `${var}`, `$(…)`, `<<<`, pipes, redirections), and simple
//! assignments `name="…"` in the same script resolve variables such as `ex_core="$tree/core/server"` and
//! `fs_index="$(code_lines "$tree/core/server/index.cjs")"`. A name assigned two different values is not resolved.
//! Council p22 added the readers p20 left out: bash's here-string line rule ([`here_lines`]); `node -e` programs that
//! load a core module ([`Test::Loads`], blocking on any change to it or to a file its static requires reach); the
//! value readers `sed -n 's/RE/…/p'` ([`Test::SedPrint`]), `ex_set_has` ([`Test::SetHas`]) and `ex_core_serves`
//! ([`Test::Serves`], every module under `$ex_core`); helpers whose body reads a core file it names into a value
//! (each call is a computed probe of that file); and table loops (`while read -r …; do … done <<'TAG'`), read once per
//! row.
//!
//! No I/O, no production caller (inert).

use crate::ere::{self, Regex};
use crate::jsspan;
use crate::reach;
use crate::recheck::Tree;
use std::collections::{BTreeMap, BTreeSet};

/// Which lines of the file a probe reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    /// Every line (`grep … FILE`, `<<<"$(cat FILE)"`).
    Raw,
    /// The assembler's `code_has`: drops `//` lines and `/* … */` comment blocks (a line whose trimmed text starts
    /// with `/*` and every line up to the one holding `*/`), as its awk program does.
    CodeHas,
    /// The assembler's `code_lines`: `grep -vE '^[[:space:]]*(//|/\*|\*|#)'`.
    CodeLines,
    /// The assembler's `code_body`: [`Filter::CodeHas`]'s rules, and the output stops at a `#[cfg(test)]` line
    /// followed (after attribute and blank lines) by a `mod` line (a Rust test module).
    CodeBody,
}

/// grep's pattern syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syntax {
    Fixed,
    Extended,
    Basic,
}

/// What a probe asks of the lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Test {
    /// grep's question: a line matching `pattern` (`-v`: a line not matching it).
    Grep {
        syntax: Syntax,
        pattern: String,
        whole_line: bool,
        invert: bool,
    },
    /// grep printing a value (`-c`, `-n`, `-o`, no `-q`/`-l`/`-L`; `refuse_at="$(… | grep -nF "$x" | head -1 | cut
    /// -d: -f1)"`): the answer is what the value is a function of ([`Answer::Lines`]), so a matching line that moves
    /// flips the probe where a yes/no would not.
    GrepOut {
        syntax: Syntax,
        pattern: String,
        whole_line: bool,
        invert: bool,
        out: Output,
    },
    /// `core_requires FILE MODULE`: a tokenized `require(<literal MODULE>)` call (yes/no/invalid).
    Requires { module: String },
    /// A script helper that evaluates the module (`lease_core_version`, `auto_roles_core_owner`, …: node reads its
    /// exports). Not answered here: a change to the file is undecided, so the train refuses to apply it.
    Evaluated { helper: String },
    /// `node -e '…'` loads the module with Node's own `require` (the supervisor's marker reads, a script that reads
    /// `process.argv[1]`): the module and every file its static requires reach run, so a change to any of them is
    /// undecided.
    Loads { via: String },
    /// `sed -n 's/RE/…/p'` (flags `p`/`g` only): what it prints is a function of the lines RE matches, so the answer
    /// is that list ([`Answer::Lines`]); a version or header the pairing reads this way changes only with them.
    SedPrint { syntax: Syntax, pattern: String },
    /// The assembler's `ex_set_has CODE NAME OP`: awk finds the first line that starts with `const NAME = new Set([`,
    /// joins it and the lines after it up to the first one holding `]`, and asks for `'OP'` in the joined text.
    SetHas { name: String, op: String },
    /// The assembler's `ex_core_serves PATH`: some module `DIR/*.cjs` or `DIR/*/*.cjs` (no `*.test.cjs`, nothing
    /// under `DIR/fixtures/`) holds `'PATH'` or `"PATH"` on a `code_body` line. The probe's file is `DIR/`. With
    /// PATH computed at run time (the front's bridge paths, all starting with `/`) the answer is the set of every
    /// quoted literal that starts with `/` in those lines: equal sets give every such PATH the same answer.
    Serves { path: Option<String> },
}

/// What a value-printing grep ([`Test::GrepOut`]) prints, as GNU grep does with one input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// `-c`: the number of selected lines (`-v`: of the lines that do not match).
    Count,
    /// `-n`: `N:line` for each selected line, N counted over the lines grep reads.
    Numbered,
    /// `-o`: the matched parts of each matching line, leftmost-longest and non-overlapping, empty matches skipped
    /// (nothing with `-v`).
    Only,
    /// `-o -n`: `N:part` for each part.
    OnlyNumbered,
    /// No `-c`/`-n`/`-o`/`-q`/`-l` but the output is read (piped on, or inside `$(…)`): the selected lines.
    Selected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeKind {
    /// Fully known: evaluated on both trees.
    Known {
        file: String,
        filter: Filter,
        /// The lines reach grep through a bash here-string of a command substitution (`<<<"$(code_lines F)"`, and
        /// `code_has`' own `<<<"$code"`): the substitution drops the trailing newlines and the here-string adds
        /// one, so trailing empty lines are gone and an empty text is ONE empty line (`grep -v x` matches it).
        here: bool,
        test: Test,
    },
    /// A part is computed at run time (`why`); `file` when at least the core file is known.
    Dynamic { file: Option<String>, why: String },
}

/// One probe of a core file in a noevia script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    /// The script, as given to [`scan`].
    pub script: String,
    /// 1-based line.
    pub line: usize,
    /// The line, trimmed.
    pub text: String,
    pub kind: ProbeKind,
}

impl Probe {
    /// The core file it reads, if known.
    pub fn file(&self) -> Option<&str> {
        match &self.kind {
            ProbeKind::Known { file, .. } => Some(file),
            ProbeKind::Dynamic { file, .. } => file.as_deref(),
        }
    }
}

/// A probe's answer on one tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// No such file (grep fails, `code_has` returns 1, `core_requires` says no).
    Missing,
    /// grep's answer (after `-v`).
    Match(bool),
    /// `core_requires`' answer: "yes", "no" or "invalid".
    Requires(&'static str),
    /// Not decidable here (an unsupported pattern construct, an escaped module literal): never compared.
    Unchecked(String),
    /// The lines (or literals) a value-reading probe depends on ([`Test::SedPrint`], [`Test::Serves`]).
    Lines(Vec<String>),
}

// ---------------------------------------------------------------------------------------------------------------
// Shell words

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Lit(String),
    Var(String),
    Subst(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Word(Vec<Part>),
    Op(String),
}

fn push_lit(parts: &mut Vec<Part>, c: char) {
    if let Some(Part::Lit(s)) = parts.last_mut() {
        s.push(c);
    } else {
        parts.push(Part::Lit(c.to_string()));
    }
}

/// Reads `$…` at `chars[i]` (the `$`); returns the part and the index after it.
fn dollar(chars: &[char], i: usize) -> (Part, usize) {
    match chars.get(i + 1) {
        Some('(') => {
            let mut depth = 0usize;
            let mut j = i + 1;
            let mut quote: Option<char> = None;
            while let Some(&c) = chars.get(j) {
                match (quote, c) {
                    (Some('\''), '\'') => quote = None,
                    (Some('"'), '"') => quote = None,
                    (Some('"'), '\\') => j += 1,
                    (Some(_), _) => {}
                    (None, '\'' | '"') => quote = Some(c),
                    (None, '\\') => j += 1,
                    (None, '(') => depth += 1,
                    (None, ')') => {
                        depth -= 1;
                        if depth == 0 {
                            let inner: String =
                                chars.get(i + 2..j).unwrap_or_default().iter().collect();
                            return (Part::Subst(inner), j + 1);
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            let rest: String = chars.get(i + 2..).unwrap_or_default().iter().collect();
            (Part::Subst(rest), chars.len())
        }
        Some('{') => {
            let mut j = i + 2;
            while chars.get(j).is_some_and(|c| *c != '}') {
                j += 1;
            }
            let name: String = chars.get(i + 2..j).unwrap_or_default().iter().collect();
            (Part::Var(name), j + 1)
        }
        Some(c) if c.is_ascii_alphabetic() || *c == '_' => {
            let mut j = i + 1;
            while chars
                .get(j)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                j += 1;
            }
            let name: String = chars.get(i + 1..j).unwrap_or_default().iter().collect();
            (Part::Var(name), j)
        }
        Some(c) if c.is_ascii_digit() || "?#@*!$-".contains(*c) => {
            (Part::Var(c.to_string()), i + 2)
        }
        _ => (Part::Lit("$".into()), i + 1),
    }
}

/// The words and operators of one line of shell (a `#` at a word start ends it).
fn tokens(line: &str) -> Vec<Tok> {
    let chars: Vec<char> = line.chars().collect();
    let mut out: Vec<Tok> = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut in_word = false;
    let mut i = 0usize;
    let flush = |out: &mut Vec<Tok>, parts: &mut Vec<Part>, in_word: &mut bool| {
        if *in_word {
            out.push(Tok::Word(std::mem::take(parts)));
            *in_word = false;
        }
    };
    while let Some(&c) = chars.get(i) {
        match c {
            ' ' | '\t' | '\r' => {
                flush(&mut out, &mut parts, &mut in_word);
                i += 1;
            }
            '#' if !in_word => break,
            '\'' => {
                in_word = true;
                let mut j = i + 1;
                let mut s = String::new();
                while let Some(&d) = chars.get(j) {
                    if d == '\'' {
                        break;
                    }
                    s.push(d);
                    j += 1;
                }
                if let Some(Part::Lit(l)) = parts.last_mut() {
                    l.push_str(&s);
                } else {
                    parts.push(Part::Lit(s));
                }
                i = j + 1;
            }
            '"' => {
                in_word = true;
                if !matches!(parts.last(), Some(Part::Lit(_))) {
                    parts.push(Part::Lit(String::new()));
                }
                let mut j = i + 1;
                while let Some(&d) = chars.get(j) {
                    match d {
                        '"' => break,
                        '\\' => {
                            match chars.get(j + 1) {
                                Some(&e) if "$`\"\\".contains(e) => push_lit(&mut parts, e),
                                Some(&e) => {
                                    push_lit(&mut parts, '\\');
                                    push_lit(&mut parts, e);
                                }
                                None => {}
                            }
                            j += 2;
                        }
                        '$' => {
                            let (p, next) = dollar(&chars, j);
                            parts.push(p);
                            j = next;
                        }
                        _ => {
                            push_lit(&mut parts, d);
                            j += 1;
                        }
                    }
                }
                i = j + 1;
            }
            '\\' => {
                // A trailing `\` (line continuation) is no word.
                if let Some(&e) = chars.get(i + 1) {
                    in_word = true;
                    push_lit(&mut parts, e);
                }
                i += 2;
            }
            '$' => {
                in_word = true;
                let (p, next) = dollar(&chars, i);
                parts.push(p);
                i = next;
            }
            '|' | '&' | ';' | '<' | '>' | '(' | ')' => {
                // `2>` / `2>&1`: the digits are part of the redirection, not a word.
                if c == '>'
                    && in_word
                    && matches!(parts.as_slice(), [Part::Lit(d)] if d.chars().all(|x| x.is_ascii_digit()))
                {
                    parts.clear();
                    in_word = false;
                }
                flush(&mut out, &mut parts, &mut in_word);
                let mut op = c.to_string();
                let mut j = i + 1;
                while let Some(&d) = chars.get(j) {
                    let longer = format!("{op}{d}");
                    // `&>`/`&>>` (stdout and stderr to a file) and `>|` are one redirection, not `&` then `>`
                    // (review F3 of #2878 item 1: `grep … &>out` read as a background grep).
                    if ["||", "&&", "<<", "<<<", ">>", ">&", ";;", "&>", "&>>", ">|"]
                        .contains(&longer.as_str())
                    {
                        op = longer;
                        j += 1;
                    } else {
                        break;
                    }
                }
                out.push(Tok::Op(op));
                i = j;
            }
            _ => {
                in_word = true;
                push_lit(&mut parts, c);
                i += 1;
            }
        }
    }
    flush(&mut out, &mut parts, &mut in_word);
    out
}

fn lit(tok: Option<&Tok>) -> Option<&str> {
    match tok {
        Some(Tok::Word(parts)) => match parts.as_slice() {
            [Part::Lit(s)] => Some(s),
            _ => None,
        },
        _ => None,
    }
}

/// Every `name=value` assignment in the script (a name with two different values maps to None).
fn assignments(script: &str) -> BTreeMap<String, Option<Vec<Part>>> {
    let mut vars: BTreeMap<String, Option<Vec<Part>>> = BTreeMap::new();
    for (name, values) in all_assignments(script) {
        let one = match values.as_slice() {
            [v] => Some(v.clone()),
            _ => None,
        };
        vars.insert(name, one);
    }
    vars
}

/// The value [`all_assignments`] records for a name the script sets at run time (a `read`/`mapfile` target,
/// `name+=…`, a loop over `"$@"` or a glob, see [`loop_values`]): a substitution, so a word over it is computed
/// ([`Ctx::text`] gives None and [`Ctx::candidates`] a `partial` expansion).
fn run_time_value() -> Vec<Part> {
    vec![Part::Subst("a value set at run time".into())]
}

fn is_ident(w: &str) -> bool {
    !w.is_empty()
        && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !w.starts_with(|c: char| c.is_ascii_digit())
}

/// Whether `toks[k]` starts a simple command: first on the line, after an operator or a keyword that takes a
/// command (`then`, `do`, `while`, `!`, …), after `local`/`export`/`declare`/`readonly`/`typeset` and their flags,
/// after `command`/`builtin`/`time` (and their flags: `time -p read x`, review F5 of #2878 item 2), or after
/// assignment words that prefix the command (`IFS= read -r x`).
fn command_position(toks: &[Tok], k: usize) -> bool {
    let mut i = k;
    loop {
        let Some(b) = i.checked_sub(1) else {
            return true;
        };
        let prev = toks.get(b);
        if matches!(prev, Some(Tok::Op(_))) {
            return true;
        }
        match lit(prev) {
            Some(
                "local" | "export" | "declare" | "readonly" | "typeset" | "then" | "do" | "else"
                | "elif" | "if" | "while" | "until" | "!" | "{" | "command" | "builtin" | "time",
            ) => return true,
            Some(f) if f.starts_with('-') && f.len() > 1 => {
                // `declare -r x=…`: a flag of the builtin before the name.
                i = b;
            }
            _ => {
                let Some(Tok::Word(parts)) = prev else {
                    return false;
                };
                let Some(Part::Lit(first)) = parts.first() else {
                    return false;
                };
                // A prefix assignment `NAME=…` (also `NAME+=…`).
                let name = first.split('=').next().unwrap_or_default();
                if !first.contains('=') || !is_ident(name.trim_end_matches('+')) {
                    return false;
                }
                i = b;
            }
        }
    }
}

/// The names a `read`/`mapfile`/`readarray` command at `toks[k]` sets (p24 review #2878 item 2).
fn read_targets(toks: &[Tok], k: usize) -> Vec<String> {
    let mapfile = matches!(lit(toks.get(k)), Some("mapfile" | "readarray"));
    // Options whose argument is the next word (`read -a NAME` names an array: a target).
    let takes_arg: &[char] = if mapfile {
        &['d', 'n', 'O', 's', 'u', 'C', 'c']
    } else {
        &['d', 'p', 't', 'n', 'N', 'u', 'i', 'a']
    };
    let mut names = Vec::new();
    let mut j = k + 1;
    let mut options = true;
    while let Some(t) = toks.get(j) {
        if is_end(t) || matches!(t, Tok::Op(_)) {
            break;
        }
        let w = lit(Some(t));
        match w {
            Some("--") if options => options = false,
            Some(f) if options && f.starts_with('-') && f.len() > 1 => {
                let letters: Vec<char> = f.chars().skip(1).collect();
                if let Some(at) = letters.iter().position(|c| takes_arg.contains(c)) {
                    let array = letters.get(at) == Some(&'a');
                    if at + 1 == letters.len() {
                        j += 1;
                        if let (true, Some(name)) = (array, lit(toks.get(j))) {
                            names.push(name.to_string());
                        }
                    } else if array {
                        let name: String = letters.iter().skip(at + 1).collect();
                        names.push(name);
                    }
                }
            }
            Some(name) if is_ident(name) => {
                options = false;
                names.push(name.to_string());
            }
            _ => options = false,
        }
        j += 1;
    }
    if mapfile {
        // mapfile's one array is its last word (default MAPFILE).
        names.split_off(names.len().saturating_sub(1))
    } else {
        names
    }
}

/// Whether a literal holds a glob character (the tokens drop quoting, so a quoted `[` counts too: the loop word
/// then reads as computed, which is the listed side).
fn has_glob(parts: &[Part]) -> bool {
    parts
        .iter()
        .any(|p| matches!(p, Part::Lit(s) if s.contains(['*', '?', '['])))
}

/// One word of a `for`/`select` list, before an unquoted `$v` is split ([`all_assignments`]).
enum LoopWord {
    /// The word is the value (a literal, `"$tree/core/$x"`, `"$@"`, which [`Ctx::candidates`] reads as computed).
    Value(Vec<Part>),
    /// `$v` unquoted: bash splits its value at blanks, so a literal value with blanks is several words.
    Split(String),
}

/// The values a `for NAME in WORDS` / `select NAME in WORDS` at `toks[k]` gives NAME: each word of the list
/// (review F5 of #2878 item 2: before, every loop variable was only [`run_time_value`], so
/// `for f in routes/a.cjs routes/b.cjs; do grep … "$tree/core/server/$f"` was one listed probe of no file instead of
/// one blocking probe per file). `for NAME; do` / `for NAME do` loops over `"$@"` and a word with a glob over files
/// the script cannot list: both [`run_time_value`] (the listed side, as before). The list ends at `;`, `do` or the
/// end of the logical line.
fn loop_values(toks: &[Tok], k: usize) -> Vec<LoopWord> {
    if lit(toks.get(k + 2)) != Some("in") {
        return vec![LoopWord::Value(run_time_value())];
    }
    let mut out = Vec::new();
    for t in toks.iter().skip(k + 3) {
        if is_end(t) || matches!(t, Tok::Op(_)) {
            break;
        }
        let Tok::Word(parts) = t else { break };
        match parts.as_slice() {
            _ if has_glob(parts) => out.push(LoopWord::Value(run_time_value())),
            [Part::Var(v)] if v != "tree" && v != "PWD" && is_ident(v) => {
                out.push(LoopWord::Split(v.clone()))
            }
            _ => out.push(LoopWord::Value(parts.clone())),
        }
    }
    out
}

/// The words an unquoted `$v` gives in a `for` list when v holds `parts`: split at blanks inside the literal parts;
/// a name or substitution stays inside the word it touches.
fn split_words(parts: &[Part]) -> Vec<Vec<Part>> {
    let mut words: Vec<Vec<Part>> = Vec::new();
    let mut cur: Vec<Part> = Vec::new();
    for p in parts {
        match p {
            Part::Lit(s) => {
                for c in s.chars() {
                    if c.is_whitespace() {
                        if !cur.is_empty() {
                            words.push(std::mem::take(&mut cur));
                        }
                    } else {
                        push_lit(&mut cur, c);
                    }
                }
            }
            other => cur.push(other.clone()),
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// The script's logical lines: a line ending in an unescaped `\` goes on with the next one ([`continued`]), so a
/// `for` list or an assignment that wraps is read whole.
fn logical_lines(script: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for line in script.lines() {
        let escapes = line.chars().rev().take_while(|c| *c == '\\').count();
        match line.strip_suffix('\\').filter(|_| escapes % 2 == 1) {
            Some(head) => cur.push_str(head),
            None => {
                cur.push_str(line);
                out.push(std::mem::take(&mut cur));
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Every distinct value each name is assigned in the script, in first-seen order. A name the script also sets at run
/// time (a `read` target, `name+=…`, a loop over `"$@"` or a glob) gets [`run_time_value`] among its values, so a word
/// over it stays computed and listed instead of naming only the literal values (p24 review #2878 item 2); a `for`
/// loop's literal words are its values ([`loop_values`]).
fn all_assignments(script: &str) -> BTreeMap<String, Vec<Vec<Part>>> {
    let mut vars: BTreeMap<String, Vec<Vec<Part>>> = BTreeMap::new();
    let add = |vars: &mut BTreeMap<String, Vec<Vec<Part>>>, name: &str, value: Vec<Part>| {
        let values = vars.entry(name.to_string()).or_default();
        if !values.contains(&value) {
            values.push(value);
        }
    };
    let mut splits: Vec<(String, String)> = Vec::new();
    // `IFS=…` as an assignment of its own (a statement, `local`/`export IFS=…`), not a command's prefix.
    let mut ifs_set = false;
    for line in logical_lines(script) {
        let toks = tokens(&line);
        for (k, t) in toks.iter().enumerate() {
            let Tok::Word(parts) = t else { continue };
            if !command_position(&toks, k) {
                continue;
            }
            match lit(Some(t)) {
                Some("for" | "select") => {
                    if let Some(name) = lit(toks.get(k + 1)).filter(|n| is_ident(n)) {
                        for word in loop_values(&toks, k) {
                            match word {
                                LoopWord::Value(v) => add(&mut vars, name, v),
                                LoopWord::Split(v) => splits.push((name.to_string(), v)),
                            }
                        }
                    }
                    continue;
                }
                Some("read" | "mapfile" | "readarray") => {
                    for name in read_targets(&toks, k) {
                        add(&mut vars, &name, run_time_value());
                    }
                    continue;
                }
                _ => {}
            }
            let Some(Part::Lit(first)) = parts.first() else {
                continue;
            };
            let Some(eq) = first.find('=') else { continue };
            let name = first.get(..eq).unwrap_or_default();
            if let Some(base) = name.strip_suffix('+').filter(|b| is_ident(b)) {
                add(&mut vars, base, run_time_value());
                continue;
            }
            if !is_ident(name) {
                continue;
            }
            if name == "IFS"
                && toks
                    .get(k + 1)
                    .is_none_or(|t| is_end(t) || matches!(t, Tok::Op(_)))
            {
                ifs_set = true;
            }
            let mut value: Vec<Part> = Vec::new();
            let rest = first.get(eq + 1..).unwrap_or_default();
            if !rest.is_empty() {
                value.push(Part::Lit(rest.to_string()));
            }
            value.extend(parts.iter().skip(1).cloned());
            add(&mut vars, name, value);
        }
    }
    // `for x in $v`: bash splits v's value at blanks ([`split_words`]). A name the script never sets is a run-time
    // value; so is a word with a glob, and a word holding another name (its own value may split again) is also one.
    // To a fixed point (review of the F5 change: a split source that is itself a split target, set by a later loop,
    // was read before its own values came in); bounded, `add` only grows the lists.
    for _ in 0..8 {
        let before = vars.clone();
        for (name, v) in &splits {
            let values = vars.get(v).cloned().unwrap_or_default();
            if values.is_empty() || ifs_set {
                // `IFS=:` set for the script (not as a command prefix) splits elsewhere than at blanks.
                add(&mut vars, name, run_time_value());
            }
            for val in values {
                for word in split_words(&val) {
                    let nested = word
                        .iter()
                        .any(|p| matches!(p, Part::Var(n) if n != "tree" && n != "PWD"));
                    if has_glob(&word) {
                        add(&mut vars, name, run_time_value());
                        continue;
                    }
                    add(&mut vars, name, word);
                    if nested {
                        add(&mut vars, name, run_time_value());
                    }
                }
            }
        }
        if vars == before {
            break;
        }
    }
    vars
}

/// At most this many texts per word when variables with several values are expanded.
const MAX_CANDIDATES: usize = 32;

/// What [`Ctx::candidates`] makes of a word.
enum Expansion {
    /// The texts from the values the script assigns; `partial`: a part can also be computed at run time.
    Texts { texts: Vec<String>, partial: bool },
    /// More than [`MAX_CANDIDATES`] texts.
    TooMany,
}

/// [`Ctx::core_candidates`] went past [`MAX_CANDIDATES`].
struct TooMany;

/// The `why` of a computed probe whose file word has more than [`MAX_CANDIDATES`] expansions: it names no file but
/// may read any, so it blocks an apply whenever any file changes (p24 review #2878 item 3), where other computed
/// probes of no file are only listed.
pub const TOO_MANY_FILES: &str = "the file word has more expansions than the reader follows";

/// Whether a computed probe of no file blocks ([`TOO_MANY_FILES`]).
fn blocks_without_file(why: &str) -> bool {
    why.starts_with(TOO_MANY_FILES)
}

struct Ctx<'a> {
    vars: &'a BTreeMap<String, Option<Vec<Part>>>,
    /// Every value of each name ([`all_assignments`]): a word over a name assigned twice reads one of them.
    all: &'a BTreeMap<String, Vec<Vec<Part>>>,
}

impl Ctx<'_> {
    /// The word as text with `$tree` / `$PWD` kept as written; None when a part is computed at run time.
    fn text(&self, parts: &[Part], depth: usize) -> Option<String> {
        let mut out = String::new();
        for p in parts {
            match p {
                Part::Lit(s) => out.push_str(s),
                Part::Var(v) if v == "tree" || v == "PWD" => {
                    out.push('$');
                    out.push_str(v);
                }
                Part::Var(v) if depth < 6 => {
                    let value = self.vars.get(v)?.as_ref()?;
                    out.push_str(&self.text(value, depth + 1)?);
                }
                _ => return None,
            }
        }
        Some(out)
    }

    /// Every text the word can have when each variable takes one of the values the script assigns it (a variable
    /// assigned once is that value; `$tree`/`$PWD` kept). A value computed at run time (a substitution, a loop or
    /// `read` variable, see [`all_assignments`]) or a name never assigned adds no text and makes the expansion
    /// `partial`; [`Expansion::TooMany`] when it exceeds [`MAX_CANDIDATES`].
    fn candidates(&self, parts: &[Part], depth: usize) -> Expansion {
        let mut texts = vec![String::new()];
        let mut partial = false;
        for p in parts {
            let options: Vec<String> = match p {
                Part::Lit(s) => vec![s.clone()],
                Part::Var(v) if v == "tree" || v == "PWD" => vec![format!("${v}")],
                Part::Var(v) if depth < 6 => {
                    let mut o = Vec::new();
                    // A name with one value (also a table loop's row binding, which [`table_loops`] puts in `vars`
                    // only) is that value; a name assigned twice is each of its values.
                    let one = self
                        .vars
                        .get(v)
                        .and_then(Option::as_ref)
                        .map(std::slice::from_ref);
                    let values = one
                        .or_else(|| self.all.get(v).map(Vec::as_slice))
                        .unwrap_or_default();
                    for value in values {
                        match self.candidates(value, depth + 1) {
                            Expansion::Texts {
                                texts: sub,
                                partial: more,
                            } => {
                                partial |= more;
                                o.extend(sub);
                            }
                            Expansion::TooMany => return Expansion::TooMany,
                        }
                    }
                    o
                }
                _ => Vec::new(),
            };
            if options.is_empty() {
                return Expansion::Texts {
                    texts: Vec::new(),
                    partial: true,
                };
            }
            if texts.len().saturating_mul(options.len()) > MAX_CANDIDATES {
                return Expansion::TooMany;
            }
            texts = texts
                .iter()
                .flat_map(|t| options.iter().map(move |o| format!("{t}{o}")))
                .collect();
        }
        texts.dedup();
        Expansion::Texts { texts, partial }
    }

    /// The core files a computed file word can name ([`Ctx::candidates`] that start in core), deduplicated, and
    /// whether a value computed at run time can name others too; Err when the expansion is past [`MAX_CANDIDATES`].
    fn core_candidates(&self, parts: &[Part]) -> Result<(BTreeSet<String>, bool), TooMany> {
        let Expansion::Texts { texts, partial } = self.candidates(parts, 0) else {
            return Err(TooMany);
        };
        let files = texts
            .into_iter()
            .filter_map(|t| {
                t.strip_prefix("$tree/core/")
                    .or_else(|| t.strip_prefix("$PWD/"))
                    .map(str::to_string)
            })
            .collect();
        Ok((files, partial))
    }

    /// The core path a file word names: `Some(Some(path))` for core, `Some(None)` for a known non-core path,
    /// `None` when it is computed at run time.
    fn core_path(&self, parts: &[Part]) -> Option<Option<String>> {
        let t = self.text(parts, 0)?;
        if let Some(rest) = t.strip_prefix("$tree/core/") {
            return Some(Some(rest.to_string()));
        }
        if let Some(rest) = t.strip_prefix("$PWD/") {
            return Some(Some(rest.to_string()));
        }
        Some(None)
    }

    /// The input a here-string or substitution reads: `$(code_lines F)` / `$(cat F)` (also via one variable).
    fn input(&self, parts: &[Part], depth: usize) -> Option<(Option<String>, Filter)> {
        // `"$(…)"` reads as an empty literal then the substitution.
        let parts: Vec<Part> = parts
            .iter()
            .filter(|p| !matches!(p, Part::Lit(s) if s.is_empty()))
            .cloned()
            .collect();
        match parts.as_slice() {
            [Part::Subst(inner)] => {
                let toks = tokens(inner);
                let filter = match lit(toks.first()) {
                    Some("code_lines") => Filter::CodeLines,
                    Some("code_body") => Filter::CodeBody,
                    Some("cat") => Filter::Raw,
                    _ => return None,
                };
                let [_, Tok::Word(file)] = toks.as_slice() else {
                    return None;
                };
                Some((self.core_path(file)?, filter))
            }
            [Part::Var(v)] if depth < 6 => {
                let value = self.vars.get(v)?.as_ref()?;
                self.input(value, depth + 1)
            }
            _ => None,
        }
    }

    /// The core files an input word ([`Ctx::input`]) can read when a name in it has several values (also one set at
    /// run time, #2878 item 2), and whether some value reads no known file (`partial`). A `$(code_lines F)` /
    /// `$(code_body F)` / `$(cat F)` whose F has several values reads each core file F can name (second review of
    /// the F1 fix: before, `code="$(code_lines "$f")"` over a twice-assigned `f` named no file); Err past
    /// [`MAX_CANDIDATES`].
    fn input_files(
        &self,
        parts: &[Part],
        depth: usize,
    ) -> Result<(BTreeSet<String>, bool), TooMany> {
        let parts: Vec<&Part> = parts
            .iter()
            .filter(|p| !matches!(p, Part::Lit(s) if s.is_empty()))
            .collect();
        let mut files = BTreeSet::new();
        if let [Part::Subst(inner)] = parts.as_slice() {
            let toks = tokens(inner);
            if matches!(lit(toks.first()), Some("code_lines" | "code_body" | "cat")) {
                if let [_, Tok::Word(file)] = toks.as_slice() {
                    return self.core_candidates(file);
                }
            }
            return Ok((files, true));
        }
        let [Part::Var(v)] = parts.as_slice() else {
            return Ok((files, true));
        };
        let Some(values) = self.all.get(v.as_str()).filter(|_| depth < 6) else {
            return Ok((files, true));
        };
        let mut partial = false;
        for value in values {
            match self.input(value, depth + 1) {
                Some((Some(p), _)) => {
                    files.insert(p);
                }
                Some((None, _)) => {}
                None => {
                    let (more, part) = self.input_files(value, depth + 1)?;
                    files.extend(more);
                    partial |= part;
                }
            }
        }
        Ok((files, partial))
    }
}

/// An input word (here-string, `ex_set_has` code) computed at run time: one computed probe per core file a name with
/// several values can make it read (review of #2878 item 2: a here-string over a name also set in a loop must not
/// drop its probe), plus one listed probe when a value reads no known file; else one computed probe of no file.
fn computed_input(ctx: &Ctx, parts: &[Part], why: &str) -> Found {
    let Ok((files, partial)) = ctx.input_files(parts, 0) else {
        return dynamic(None, &format!("{TOO_MANY_FILES} ({MAX_CANDIDATES}): {why}"));
    };
    if files.is_empty() {
        return dynamic(None, why);
    }
    let mut kinds: Vec<ProbeKind> = files
        .into_iter()
        .map(|f| ProbeKind::Dynamic {
            file: Some(f),
            why: format!("{why}: a variable with several values can name this file"),
        })
        .collect();
    if partial {
        kinds.push(ProbeKind::Dynamic {
            file: None,
            why: format!("{why}: a value set at run time can name other files"),
        });
    }
    Found::Many(kinds)
}

fn is_end(tok: &Tok) -> bool {
    matches!(tok, Tok::Op(o) if ["|", "||", "&&", ";", ";;", "&", ")", "("].contains(&o.as_str()))
        || matches!(lit(Some(tok)), Some("}" | "then" | "do"))
}

enum Found {
    Probe(ProbeKind),
    /// Several probes: a computed file word that can name any of these core files.
    Many(Vec<ProbeKind>),
    /// Reads a path that is not core: not a probe of core.
    Elsewhere,
}

fn dynamic(file: Option<String>, why: &str) -> Found {
    Found::Probe(ProbeKind::Dynamic {
        file,
        why: why.to_string(),
    })
}

/// A file word computed at run time: one computed probe per core file it can name (a variable the script assigns
/// several values, p22 review item 8: each blocks on an edit of its file), else one computed probe of no file.
fn computed_file(ctx: &Ctx, parts: &[Part], why: &str) -> Found {
    let Ok((files, partial)) = ctx.core_candidates(parts) else {
        return dynamic(None, &format!("{TOO_MANY_FILES} ({MAX_CANDIDATES}): {why}"));
    };
    if files.is_empty() {
        return dynamic(None, why);
    }
    let mut kinds: Vec<ProbeKind> = files
        .into_iter()
        .map(|f| ProbeKind::Dynamic {
            file: Some(f),
            why: format!("{why}: a variable with several values can name this file"),
        })
        .collect();
    if partial {
        // Also set at run time (a loop or `read` variable, #2878 item 2): listed for the hand-read as well.
        kinds.push(ProbeKind::Dynamic {
            file: None,
            why: format!("{why}: a value set at run time can name other files"),
        });
    }
    Found::Many(kinds)
}

/// The grep command whose name is at `toks[k]`.
fn grep_at(ctx: &Ctx, toks: &[Tok], k: usize, captured: bool) -> Found {
    let mut syntax = Syntax::Basic;
    let mut whole_line = false;
    let mut invert = false;
    let (mut status, mut count, mut numbered, mut only) = (false, false, false, false);
    let mut patterns: Vec<&[Part]> = Vec::new();
    let mut explicit = false;
    let mut files: Vec<&[Part]> = Vec::new();
    let mut here: Option<&[Part]> = None;
    let mut unsupported: Option<String> = None;
    let mut options = true;
    let mut piped_on = false;
    // `<(grep …)` / `>(grep …)`: the lines are read as a file (p24 review #2878 item 1).
    let substituted = matches!(
        (k.checked_sub(2).and_then(|i| toks.get(i)), k.checked_sub(1).and_then(|i| toks.get(i))),
        (Some(Tok::Op(a)), Some(Tok::Op(b))) if (a == "<" || a == ">") && b == "("
    );
    // `grep … > FILE` (not /dev/null): the lines are kept for a later read. The tokens drop a redirection's fd
    // digit, so `2> FILE` counts too (stricter: it blocks, never passes).
    let mut written = false;
    let mut j = k + 1;
    while let Some(t) = toks.get(j) {
        if is_end(t) {
            // `grep … | next`: grep's lines are the next command's input; `{ grep …; } | next` too.
            piped_on = matches!(t, Tok::Op(o) if o == "|") || group_piped(toks, k);
            break;
        }
        match t {
            Tok::Op(o) if o == "<<<" => {
                if let Some(Tok::Word(w)) = toks.get(j + 1) {
                    here = Some(w.as_slice());
                }
                j += 2;
                continue;
            }
            Tok::Op(o) => {
                // A redirection and its target.
                if writes_file(o, toks.get(j + 1)) {
                    written = true;
                }
                j += 2;
                continue;
            }
            Tok::Word(w) => {
                let flag = lit(Some(t)).filter(|s| options && s.starts_with('-') && s.len() > 1);
                if let Some(f) = flag {
                    if f == "--" {
                        options = false;
                    } else if f.starts_with("--") {
                        unsupported = Some(format!("grep option {f}"));
                    } else {
                        let letters: Vec<char> = f.chars().skip(1).collect();
                        for (n, ch) in letters.iter().enumerate() {
                            match ch {
                                's' | 'h' | 'H' => {}
                                'q' | 'l' | 'L' => status = true,
                                'c' => count = true,
                                'n' => numbered = true,
                                'o' => only = true,
                                'x' => whole_line = true,
                                'v' => invert = true,
                                'F' => syntax = Syntax::Fixed,
                                'E' => syntax = Syntax::Extended,
                                'G' => syntax = Syntax::Basic,
                                'e' => {
                                    if n + 1 < letters.len() {
                                        unsupported =
                                            Some("grep -e with an attached pattern".into());
                                    } else if let Some(Tok::Word(p)) = toks.get(j + 1) {
                                        patterns.push(p.as_slice());
                                        explicit = true;
                                        j += 1;
                                    }
                                    break;
                                }
                                other => unsupported = Some(format!("grep option -{other}")),
                            }
                        }
                    }
                } else if !explicit && patterns.is_empty() {
                    patterns.push(w.as_slice());
                } else {
                    files.push(w.as_slice());
                }
            }
        }
        j += 1;
    }
    // The input: one file, a here-string, or the pipe from `code_lines F |` / `cat F |`.
    let (file, filter, here_input) = if let [f] = files.as_slice() {
        match ctx.core_path(f) {
            Some(Some(p)) => (p, Filter::Raw, false),
            Some(None) => return Found::Elsewhere,
            None => return computed_file(ctx, f, "the file is computed at run time"),
        }
    } else if files.len() > 1 {
        return dynamic(None, "grep over several files");
    } else if let Some(h) = here {
        match ctx.input(h, 0) {
            Some((Some(p), filter)) => (p, filter, true),
            Some((None, _)) => return Found::Elsewhere,
            None => return computed_input(ctx, h, "the here-string is computed at run time"),
        }
    } else if let Some(input) = pipe_source(ctx, toks, piped_at(toks, k)) {
        // The pipe from `code_lines F |` (also into a `{ grep …; }` group); a filter between them is p22's
        // computed probe of F, as for sed.
        match input {
            Ok((p, filter)) => (p, filter, false),
            Err(found) => return found,
        }
    } else {
        return dynamic(None, "grep without an input");
    };
    if let Some(why) = unsupported {
        return dynamic(Some(file), &why);
    }
    // Several -e patterns: grep matches any of them (one per line of a -F/-E list).
    let texts: Option<Vec<String>> = patterns.iter().map(|p| ctx.text(p, 0)).collect();
    let Some(pattern) = texts.filter(|t| !t.is_empty()).map(|t| t.join("\n")) else {
        return dynamic(Some(file), "the pattern is computed at run time");
    };
    let out = if status {
        None
    } else if count {
        Some(Output::Count)
    } else if only && numbered {
        Some(Output::OnlyNumbered)
    } else if only {
        Some(Output::Only)
    } else if numbered {
        Some(Output::Numbered)
    } else if captured || piped_on || substituted || written || output_read(toks, k, 0) {
        Some(Output::Selected)
    } else {
        None
    };
    let test = match out {
        Some(out) => Test::GrepOut {
            syntax,
            pattern,
            whole_line,
            invert,
            out,
        },
        None => Test::Grep {
            syntax,
            pattern,
            whole_line,
            invert,
        },
    };
    Found::Probe(ProbeKind::Known {
        file,
        filter,
        here: here_input,
        test,
    })
}

/// Whether the redirection `op` with the target `target` writes stdout to a file a later command can read: `>`,
/// `>>`, `>|`, `&>`, `&>>`, and `>&` to a word that is not an fd (`>&2`, `>&-`); `/dev/null` is no file. A target that is
/// not a literal counts (stricter: it blocks, never passes).
fn writes_file(op: &str, target: Option<&Tok>) -> bool {
    let target = lit(target);
    if target == Some("/dev/null") {
        return false;
    }
    match op {
        ">" | ">>" | ">|" | "&>" | "&>>" => true,
        ">&" => !target
            .is_some_and(|t| t == "-" || (!t.is_empty() && t.chars().all(|c| c.is_ascii_digit()))),
        _ => false,
    }
}

/// Whether `toks[i]` opens (`Some(true)`) or closes (`Some(false)`) a compound command: `(`/`)`, and at a command
/// position `{`/`}`, `if`/`fi`, `while`/`until`/`for`/`select` … `done` (a `done` or `}` that is an argument is not).
fn compound_edge(toks: &[Tok], i: usize) -> Option<bool> {
    match toks.get(i)? {
        Tok::Op(o) if o == "(" => Some(true),
        Tok::Op(o) if o == ")" => Some(false),
        Tok::Op(_) => None,
        t @ Tok::Word(_) => {
            let edge = match lit(Some(t))? {
                "{" | "if" | "while" | "until" | "for" | "select" => true,
                "}" | "fi" | "done" => false,
                _ => return None,
            };
            command_position(toks, i).then_some(edge)
        }
    }
}

/// Whether what the command at `toks[k]` prints is read although it does not open the construct that reads it
/// (review F2 of #2878 item 1): its innermost enclosing compound on the line is a `<(…)`/`>(…)`, or that compound
/// (after its own redirections) is piped on or writes to a file (`diff <(code_lines F | grep x)`,
/// `{ code_lines F | grep x; } | sort`, `( grep x F ) | sort`, `{ …; } 2>&1 | sort`, `while …; do grep x F; done >
/// out`), or the same holds for the compound around that one. A `/dev/null` or fd redirection of the compound does not
/// stop the walk outwards (the tokens drop fd digits, so `2>/dev/null` reads as `>/dev/null`): stricter, never
/// fail-open. A compound opened on an earlier line is not seen.
fn output_read(toks: &[Tok], k: usize, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    // The innermost compound opened before `k` and not closed before it.
    let mut open = None;
    let mut nested = 0usize;
    for i in (0..k).rev() {
        match compound_edge(toks, i) {
            Some(false) => nested += 1,
            Some(true) if nested == 0 => {
                open = Some(i);
                break;
            }
            Some(true) => nested -= 1,
            None => {}
        }
    }
    let Some(open) = open else {
        return false;
    };
    if matches!(toks.get(open), Some(Tok::Op(o)) if o == "(")
        && matches!(
            open.checked_sub(1).and_then(|b| toks.get(b)),
            Some(Tok::Op(o)) if o == "<" || o == ">"
        )
    {
        return true;
    }
    // Its closing edge.
    let mut close = None;
    let mut nested = 0usize;
    for j in open + 1..toks.len() {
        match compound_edge(toks, j) {
            Some(true) => nested += 1,
            Some(false) if nested == 0 => {
                close = Some(j);
                break;
            }
            Some(false) => nested -= 1,
            None => {}
        }
    }
    let Some(mut j) = close else {
        return false;
    };
    // The compound's own redirections, then a pipe.
    while let Some(Tok::Op(o)) = toks.get(j + 1) {
        if o == "|" {
            return true;
        }
        if !REDIRECTIONS.contains(&o.as_str()) {
            break;
        }
        if writes_file(o, toks.get(j + 2)) {
            return true;
        }
        j += 2;
    }
    output_read(toks, open, depth + 1)
}

/// Whether the command at `toks[k]` opens a `{ …; }` group (`{` just before it) whose closing `}` is piped on
/// (`{ grep x F || true; } | sort`): the group's output, so the command's lines, are the next command's input.
fn group_piped(toks: &[Tok], k: usize) -> bool {
    if k.checked_sub(1).and_then(|b| lit(toks.get(b))) != Some("{") {
        return false;
    }
    let mut depth = 0usize;
    for (i, t) in toks.iter().enumerate().skip(k) {
        let after_end = i
            .checked_sub(1)
            .and_then(|b| toks.get(b))
            .is_some_and(|p| matches!(p, Tok::Op(o) if o == ";" || o == "&"));
        match lit(Some(t)) {
            Some("{") => depth += 1,
            Some("}") if after_end && depth == 0 => {
                return matches!(toks.get(i + 1), Some(Tok::Op(o)) if o == "|");
            }
            Some("}") if after_end => depth -= 1,
            _ => {}
        }
    }
    false
}

/// The index whose left neighbour is the pipe a command at `toks[k]` reads: `k` itself, or the `{` of a group the
/// command opens (`code_body F | { grep -oE '…' || true; }`).
fn piped_at(toks: &[Tok], k: usize) -> usize {
    match k.checked_sub(1) {
        Some(b) if lit(toks.get(b)) == Some("{") => b,
        _ => k,
    }
}

/// `code_has F P` / `core_requires F M` at `toks[k]`.
fn function_at(ctx: &Ctx, toks: &[Tok], k: usize, requires: bool) -> Found {
    let (Some(Tok::Word(f)), Some(Tok::Word(p))) = (toks.get(k + 1), toks.get(k + 2)) else {
        return dynamic(None, "missing arguments");
    };
    let file = match ctx.core_path(f) {
        Some(Some(p)) => p,
        Some(None) => return Found::Elsewhere,
        None => return computed_file(ctx, f, "the file is computed at run time"),
    };
    let Some(arg) = ctx.text(p, 0) else {
        return dynamic(Some(file), "the pattern is computed at run time");
    };
    let test = if requires {
        Test::Requires { module: arg }
    } else {
        Test::Grep {
            syntax: Syntax::Extended,
            pattern: arg,
            whole_line: false,
            invert: false,
        }
    };
    let filter = if requires {
        Filter::Raw
    } else {
        Filter::CodeHas
    };
    // code_has greps its awk output through `<<<"$code"`; core_requires reads the file itself.
    Found::Probe(ProbeKind::Known {
        file,
        filter,
        here: !requires,
        test,
    })
}

/// A helper of the scripts that reads a core module by evaluating it (`*_core_version`, `*_core_owner`,
/// `project_routes_core`), as opposed to the text probes above.
fn is_evaluator(word: &str) -> bool {
    word.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && (matches!(
            word,
            "move_capability" | "storage_code_requires" | "check_machines_pair"
        ) || word.ends_with("_core_version")
            || word.ends_with("_core_owner")
            || word.ends_with("_routes_core"))
}

fn evaluator_at(ctx: &Ctx, toks: &[Tok], k: usize, helper: &str) -> Found {
    let Some(Tok::Word(f)) = toks.get(k + 1) else {
        return dynamic(None, "missing arguments");
    };
    match ctx.core_path(f) {
        Some(Some(file)) => Found::Probe(ProbeKind::Known {
            file,
            filter: Filter::Raw,
            here: false,
            test: Test::Evaluated {
                helper: helper.to_string(),
            },
        }),
        Some(None) => Found::Elsewhere,
        None => computed_file(ctx, f, "the file is computed at run time"),
    }
}

/// Every probe of a core file in `script` (named `name` in the result). Function definitions of the probe helpers
/// themselves (`code_has() {` … with `"$1"`) are computed, so they come out as dynamic only if they name core.
pub fn scan(name: &str, script: &str) -> Vec<Probe> {
    let vars = assignments(script);
    let all = all_assignments(script);
    let ctx = Ctx {
        vars: &vars,
        all: &all,
    };
    let mut out = Vec::new();
    let lines: Vec<&str> = script.lines().collect();
    let captured = captured_helper_lines(&lines);
    for (n, line) in lines.iter().enumerate() {
        let at = LineAt {
            captured: captured.contains(&n),
            piped_next: continues_into_pipe(&lines, n),
        };
        for kind in line_probes(&ctx, line, at) {
            out.push(Probe {
                script: name.to_string(),
                line: n + 1,
                text: line.trim().to_string(),
                kind,
            });
        }
    }
    table_loops(name, script, &ctx, &mut out);
    let positionals = node_evals(name, script, &ctx, &mut out);
    positional_node_helpers(name, script, &ctx, &positionals, &mut out);
    helper_reads(name, script, &ctx, &mut out);
    out
}

/// The input of a command at `toks[k]` that reads the pipe from `code_lines F |`, `code_body F |` or `cat F |`:
/// None when it does not read such a pipe.
fn pipe_source(ctx: &Ctx, toks: &[Tok], k: usize) -> Option<Result<(String, Filter), Found>> {
    if !matches!(k.checked_sub(1).and_then(|i| toks.get(i)), Some(Tok::Op(o)) if o == "|") {
        return None;
    }
    let cmd = k.checked_sub(3).and_then(|i| toks.get(i));
    let file = k.checked_sub(2).and_then(|i| toks.get(i));
    let filter = match lit(cmd) {
        Some("code_lines") => Filter::CodeLines,
        Some("code_body") => Filter::CodeBody,
        Some("cat") => Filter::Raw,
        _ => return Some(Err(filtered_pipe(ctx, toks, k))),
    };
    let Some(Tok::Word(f)) = file else {
        return Some(Err(dynamic(None, "reads a pipe")));
    };
    Some(match ctx.core_path(f) {
        Some(Some(p)) => Ok((p, filter)),
        Some(None) => Err(Found::Elsewhere),
        None => Err(computed_file(
            ctx,
            f,
            "the piped file is computed at run time",
        )),
    })
}

/// A pipe whose first command reads a core file but whose last stage before `toks[k]` is another filter
/// (`code_body F | tr -d '\r' | sed …`): a computed probe of that file (blocks on an edit); any other pipe names
/// no known file.
fn filtered_pipe(ctx: &Ctx, toks: &[Tok], k: usize) -> Found {
    let start = toks
        .get(..k)
        .unwrap_or_default()
        .iter()
        .rposition(|t| is_end(t) && !matches!(t, Tok::Op(o) if o == "|"))
        .map_or(0, |i| i + 1);
    let first = toks.get(start);
    if matches!(lit(first), Some("code_lines" | "code_body" | "cat")) {
        if let Some(Tok::Word(f)) = toks.get(start + 1) {
            match ctx.core_path(f) {
                Some(Some(p)) => return dynamic(Some(p), "reads a filtered pipe of the file"),
                Some(None) => return Found::Elsewhere,
                None => {}
            }
        }
    }
    dynamic(None, "reads a pipe")
}

/// The sed command at `toks[k]`: `sed -n 's/RE/R/p'` over a core file or the pipe from one.
fn sed_at(ctx: &Ctx, toks: &[Tok], k: usize) -> Found {
    let (mut quiet, mut syntax) = (false, Syntax::Basic);
    let mut unsupported: Option<String> = None;
    let mut words: Vec<&[Part]> = Vec::new();
    let mut here: Option<&[Part]> = None;
    let mut from: Option<&[Part]> = None;
    let mut j = k + 1;
    while let Some(t) = toks.get(j) {
        if is_end(t) {
            break;
        }
        match t {
            Tok::Op(o) => {
                if let Some(Tok::Word(w)) = toks.get(j + 1) {
                    match o.as_str() {
                        "<<<" => here = Some(w.as_slice()),
                        "<" => from = Some(w.as_slice()),
                        _ => {}
                    }
                }
                j += 2;
                continue;
            }
            Tok::Word(w) => match lit(Some(t)) {
                Some(f) if f.starts_with('-') && f.len() > 1 && words.is_empty() => {
                    for ch in f.chars().skip(1) {
                        match ch {
                            'n' => quiet = true,
                            'E' | 'r' => syntax = Syntax::Extended,
                            other => unsupported = Some(format!("sed option -{other}")),
                        }
                    }
                }
                _ => words.push(w.as_slice()),
            },
        }
        j += 1;
    }
    let (file, filter) = match words.as_slice() {
        [_, f] => match ctx.core_path(f) {
            Some(Some(p)) => (p, Filter::Raw),
            Some(None) => return Found::Elsewhere,
            None => return computed_file(ctx, f, "the file is computed at run time"),
        },
        // `sed … <<<"$code"` (here-string lines) and `sed … < F`.
        [_] if here.is_some() => match here.and_then(|h| ctx.input(h, 0)) {
            Some((Some(p), filter)) => {
                return sed_probe(
                    ctx,
                    words.first().copied(),
                    quiet,
                    syntax,
                    unsupported,
                    p,
                    filter,
                    true,
                );
            }
            Some((None, _)) => return Found::Elsewhere,
            None => {
                let why = "the here-string is computed at run time";
                return match here {
                    Some(h) => computed_input(ctx, h, why),
                    None => dynamic(None, why),
                };
            }
        },
        [_] if from.is_some() => match from.and_then(|f| ctx.core_path(f)) {
            Some(Some(p)) => (p, Filter::Raw),
            Some(None) => return Found::Elsewhere,
            None => {
                let why = "the redirected file is computed at run time";
                return match from {
                    Some(f) => computed_file(ctx, f, why),
                    None => dynamic(None, why),
                };
            }
        },
        [_] => match pipe_source(ctx, toks, piped_at(toks, k)) {
            Some(Ok(input)) => input,
            Some(Err(found)) => return found,
            None => return dynamic(None, "sed without an input"),
        },
        _ => return dynamic(None, "sed with several scripts or files"),
    };
    sed_probe(
        ctx,
        words.first().copied(),
        quiet,
        syntax,
        unsupported,
        file,
        filter,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn sed_probe(
    ctx: &Ctx,
    script: Option<&[Part]>,
    quiet: bool,
    syntax: Syntax,
    unsupported: Option<String>,
    file: String,
    filter: Filter,
    here: bool,
) -> Found {
    if let Some(why) = unsupported {
        return dynamic(Some(file), &why);
    }
    let script = script.and_then(|w| ctx.text(w, 0));
    match script.as_deref().map(sed_substitution) {
        Some(Some(pattern)) if quiet => Found::Probe(ProbeKind::Known {
            file,
            filter,
            here,
            test: Test::SedPrint { syntax, pattern },
        }),
        _ => dynamic(Some(file), "a sed script other than -n 's/RE/…/p'"),
    }
}

/// The RE of `s<d>RE<d>REPL<d>FLAGS` when FLAGS are only `p` and `g` with a `p` (an escaped delimiter in RE is
/// the delimiter itself); None for any other script.
fn sed_substitution(script: &str) -> Option<String> {
    let mut chars = script.strip_prefix('s')?.chars();
    let d = chars.next().filter(|c| *c != '\\' && *c != '\n')?;
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    while parts.len() < 2 {
        let c = chars.next()?;
        if c == '\\' {
            let e = chars.next()?;
            if e != d {
                cur.push('\\');
            }
            cur.push(e);
        } else if c == d {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    let flags = chars.as_str();
    let print = flags.contains('p') && flags.chars().all(|c| c == 'p' || c == 'g');
    print.then(|| parts.swap_remove(0))
}

/// `ex_set_has "$CODE" NAME OP` at `toks[k]`, CODE being `$(code_body F)` (also through a variable).
fn set_has_at(ctx: &Ctx, toks: &[Tok], k: usize) -> Found {
    let Some(Tok::Word(code)) = toks.get(k + 1) else {
        return dynamic(None, "missing arguments");
    };
    let (file, filter) = match ctx.input(code, 0) {
        Some((Some(f), filter)) => (f, filter),
        Some((None, _)) => return Found::Elsewhere,
        None => return computed_input(ctx, code, "ex_set_has reads code computed at run time"),
    };
    let arg = |i: usize| match toks.get(k + i) {
        Some(Tok::Word(w)) => ctx.text(w, 0),
        _ => None,
    };
    match (arg(2), arg(3)) {
        // awk -v decodes backslash escapes: not read here.
        (Some(name), Some(op)) if !name.contains('\\') && !op.contains('\\') => {
            Found::Probe(ProbeKind::Known {
                file,
                filter,
                here: true,
                test: Test::SetHas { name, op },
            })
        }
        _ => dynamic(
            Some(file),
            "ex_set_has with a list name or op computed at run time",
        ),
    }
}

/// `ex_core_serves PATH` at `toks[k]`: every module under the script's `$ex_core`.
fn serves_at(ctx: &Ctx, toks: &[Tok], k: usize) -> Found {
    let Some(Some(dir)) = ctx.core_path(&[Part::Var("ex_core".into())]) else {
        return dynamic(None, "ex_core_serves without a known $ex_core");
    };
    let path = match toks.get(k + 1) {
        Some(Tok::Word(w)) => ctx.text(w, 0),
        _ => return dynamic(None, "missing arguments"),
    };
    Found::Probe(ProbeKind::Known {
        file: format!("{dir}/"),
        filter: Filter::CodeBody,
        here: true,
        test: Test::Serves { path },
    })
}

/// The commands of one line: the line's own and every one inside a `$(…)` of it.
fn commands(line: &str) -> Vec<Vec<Tok>> {
    let mut commands = vec![tokens(line)];
    let mut next = 0usize;
    while let Some(toks) = commands.get(next) {
        let inner: Vec<Vec<Tok>> = toks
            .iter()
            .filter_map(|t| match t {
                Tok::Word(parts) => Some(parts),
                Tok::Op(_) => None,
            })
            .flatten()
            .filter_map(|p| match p {
                Part::Subst(cmd) => Some(tokens(cmd)),
                _ => None,
            })
            .collect();
        next += 1;
        if commands.len() < 64 {
            commands.extend(inner);
        }
    }
    commands
}

/// The line holding the `}` that closes the brace group opened on line `n` (a function's `name() {`): braces count
/// only as words of the script itself, not inside quotes or a `$(…)` (also one inside double quotes), nor in a `#`
/// comment. None when the group never closes.
fn function_end(lines: &[&str], n: usize) -> Option<usize> {
    let mut depth = 0usize;
    // 'u' the script, 's' inside `$(…)`, '"' and '\'' inside quotes.
    let mut stack: Vec<char> = vec!['u'];
    for (m, line) in lines.iter().enumerate().skip(n) {
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0usize;
        while let Some(&c) = chars.get(i) {
            let prev = i.checked_sub(1).and_then(|j| chars.get(j)).copied();
            let next = chars.get(i + 1).copied();
            let top = stack.last().copied().unwrap_or('u');
            match top {
                '\'' => {
                    if c == '\'' {
                        stack.pop();
                    }
                }
                '"' => match c {
                    '\\' => i += 1,
                    '"' => {
                        stack.pop();
                    }
                    '$' if next == Some('(') => {
                        stack.push('s');
                        i += 1;
                    }
                    _ => {}
                },
                _ => match c {
                    '\'' | '"' => stack.push(c),
                    '\\' => i += 1,
                    '$' if next == Some('(') => {
                        stack.push('s');
                        i += 1;
                    }
                    ')' if top == 's' => {
                        stack.pop();
                    }
                    '#' if prev.is_none_or(|p| matches!(p, ' ' | '\t' | ';')) => break,
                    '{' | '}' if top == 'u' => {
                        let word = prev.is_none_or(|p| matches!(p, ' ' | '\t' | ';' | '('))
                            && next.is_none_or(|x| matches!(x, ' ' | '\t' | ';' | ')'));
                        if word && c == '{' {
                            depth += 1;
                        } else if word {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                return Some(m);
                            }
                        }
                    }
                    _ => {}
                },
            }
            i += 1;
        }
    }
    None
}

/// A script helper (`name() {` … `}`) whose body reads a core file it names itself into a value
/// (`body="$(code_body "$ex_core/x.cjs")"`, then awk over it, as `mw_core_has` does): every call of the helper is
/// a probe of that file computed at run time ([`ProbeKind::Dynamic`], blocks on an edit). Bodies that read only their
/// arguments (`code_has`, `ex_set_has`) are covered where they are called.
fn helper_reads(name: &str, script: &str, ctx: &Ctx, out: &mut Vec<Probe>) {
    let lines: Vec<&str> = script.lines().collect();
    let mut helpers: Vec<(String, BTreeSet<String>, usize, usize)> = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        let fname: String = t
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if fname.is_empty() || !t.get(fname.len()..).is_some_and(|r| r.starts_with("() {")) {
            continue;
        }
        let last = function_end(&lines, n).unwrap_or(n);
        let mut files = BTreeSet::new();
        for body in lines.get(n..=last).unwrap_or_default() {
            for toks in commands(body) {
                for (k, tok) in toks.iter().enumerate() {
                    if !matches!(lit(Some(tok)), Some("code_body" | "code_lines" | "cat")) {
                        continue;
                    }
                    if let Some(Tok::Word(f)) = toks.get(k + 1) {
                        if let Some(Some(file)) = ctx.core_path(f) {
                            files.insert(file);
                        }
                    }
                }
            }
        }
        if !files.is_empty() {
            helpers.push((fname, files, n, last));
        }
    }
    for (fname, files, first, last) in &helpers {
        for (n, line) in lines.iter().enumerate() {
            if (*first..=*last).contains(&n) {
                continue;
            }
            let calls = commands(line).iter().any(|toks| {
                toks.iter().enumerate().any(|(k, t)| {
                    lit(Some(t)) == Some(fname.as_str())
                        && !matches!(toks.get(k + 1), Some(Tok::Op(o)) if o == "(")
                })
            });
            if !calls {
                continue;
            }
            for file in files {
                out.push(Probe {
                    script: name.to_string(),
                    line: n + 1,
                    text: line.trim().to_string(),
                    kind: ProbeKind::Dynamic {
                        file: Some(file.clone()),
                        why: format!("{fname} reads it into a value"),
                    },
                });
            }
        }
    }
}

/// The probes of one line: its own command and every command inside a `$(…)` of it (`x="$(core_requires F m)"`).
/// Where a line sits, for [`line_probes`] (the last two forms of #2878 item 1).
#[derive(Debug, Clone, Copy, Default)]
struct LineAt {
    /// In the body of a helper whose output a caller reads ([`captured_helper_lines`]).
    captured: bool,
    /// The line goes on with `\` into a pipe on the next line ([`continues_into_pipe`]).
    piped_next: bool,
}

/// The redirection operators [`tokens`] makes.
const REDIRECTIONS: &[&str] = &["<", "<<", "<<<", ">", ">>", ">|", "&>", "&>>", ">&"];

/// Whether line `n` ends with a continuing `\` and the next line, after redirections, starts with `|` (not `||`):
/// `grep x F \` + `  | sort` pipes grep's lines on (#2878 item 1, "a pipe continued on the next line"; a line that
/// ends in `|` already reads as piped).
fn continues_into_pipe(lines: &[&str], n: usize) -> bool {
    let Some(line) = lines.get(n) else {
        return false;
    };
    let escapes = line.chars().rev().take_while(|c| *c == '\\').count();
    if escapes % 2 == 0 {
        return false;
    }
    let toks = tokens(lines.get(n + 1).copied().unwrap_or_default());
    let mut j = 0usize;
    while let Some(Tok::Op(o)) = toks.get(j) {
        if o == "|" {
            return true;
        }
        if !REDIRECTIONS.contains(&o.as_str()) {
            return false;
        }
        j += 2;
    }
    false
}

/// Whether the call of a helper at `toks[k]` (command `c` of the line, c > 0 inside a `$(…)`) has its output read:
/// captured, piped on (also on the next line, `piped_next`), written to a file, or inside a compound whose output is
/// read ([`output_read`]).
fn call_output_read(toks: &[Tok], k: usize, c: usize, piped_next: bool) -> bool {
    if c > 0 || output_read(toks, k, 0) {
        return true;
    }
    let mut j = k + 1;
    while let Some(t) = toks.get(j) {
        if is_end(t) {
            return matches!(t, Tok::Op(o) if o == "|");
        }
        if let Tok::Op(o) = t {
            if writes_file(o, toks.get(j + 1)) {
                return true;
            }
            j += 2;
            continue;
        }
        j += 1;
    }
    piped_next
}

/// The lines of every helper whose output a caller reads (#2878 item 1, "a helper whose caller captures":
/// `v="$(h)"`, `h | sort`, `h > out`, `diff <(h) x`): a plain grep in such a body prints into that value, so it
/// answers with its lines. A call in the body of a helper that is itself read counts too (fixed point); a call in
/// another helper's body does not.
fn captured_helper_lines(lines: &[&str]) -> BTreeSet<usize> {
    let mut defs: Vec<(String, usize, usize)> = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        let fname: String = t
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if fname.is_empty() || !t.get(fname.len()..).is_some_and(|r| r.starts_with("() {")) {
            continue;
        }
        defs.push((fname, n, function_end(lines, n).unwrap_or(n)));
    }
    let mut read: BTreeSet<String> = BTreeSet::new();
    for _ in 0..16 {
        let mut added = false;
        for (fname, first, last) in &defs {
            if read.contains(fname) {
                continue;
            }
            let found = lines.iter().enumerate().any(|(n, line)| {
                if (*first..=*last).contains(&n) {
                    return false;
                }
                // A call inside another helper's body counts only when that helper's output is read.
                let body_of = defs.iter().find(|(_, f, l)| (*f..=*l).contains(&n));
                if body_of.is_some_and(|(d, _, _)| !read.contains(d)) {
                    return false;
                }
                // In a read helper's body a plain call already prints into the value the caller reads.
                let in_read_body = body_of.is_some();
                let piped_next = continues_into_pipe(lines, n);
                commands(line).iter().enumerate().any(|(c, toks)| {
                    toks.iter().enumerate().any(|(k, t)| {
                        lit(Some(t)) == Some(fname.as_str())
                            && !matches!(toks.get(k + 1), Some(Tok::Op(o)) if o == "(")
                            && command_position(toks, k)
                            && (in_read_body
                                || call_output_read(toks, k, c, c == 0 && piped_next))
                    })
                })
            });
            if found {
                read.insert(fname.clone());
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    defs.iter()
        .filter(|(d, _, _)| read.contains(d))
        .flat_map(|(_, f, l)| *f..=*l)
        .collect()
}

fn line_probes(ctx: &Ctx, line: &str, at: LineAt) -> Vec<ProbeKind> {
    let mut out = Vec::new();
    let mut cmds = commands(line);
    if at.piped_next {
        // The line's own command list goes on into the pipe on the next line.
        if let Some(own) = cmds.first_mut() {
            own.push(Tok::Op("|".into()));
        }
    }
    for (c, toks) in cmds.iter().enumerate() {
        for (k, t) in toks.iter().enumerate() {
            // `code_has() {`: the helper's own definition, not a probe.
            if matches!(toks.get(k + 1), Some(Tok::Op(o)) if o == "(") {
                continue;
            }
            let found = match lit(Some(t)) {
                // Commands after the line's own (c > 0) run inside a `$(…)`: their output is a value.
                Some("grep") => grep_at(ctx, toks, k, c > 0 || at.captured),
                Some("code_has") => function_at(ctx, toks, k, false),
                Some("core_requires") => function_at(ctx, toks, k, true),
                Some("sed") => sed_at(ctx, toks, k),
                Some("ex_set_has") => set_has_at(ctx, toks, k),
                Some("ex_core_serves") => serves_at(ctx, toks, k),
                Some(h) if is_evaluator(h) => evaluator_at(ctx, toks, k, h),
                _ => continue,
            };
            let kind = match found {
                Found::Probe(kind) => kind,
                Found::Many(kinds) => {
                    out.extend(kinds);
                    continue;
                }
                Found::Elsewhere => continue,
            };
            // A computed probe that names no core path at all is not one of core's (e.g. a helper's own body).
            if let ProbeKind::Dynamic { file: None, why } = &kind {
                if !blocks_without_file(why)
                    && !(line.contains("$tree/core")
                        || line.contains("$PWD/server")
                        || line.contains("core"))
                {
                    continue;
                }
            }
            out.push(kind);
        }
    }
    out
}

/// `read -r A B C` of one line with the default IFS: leading and trailing blanks dropped, one field per variable
/// split at blanks, the last variable taking the rest.
fn read_fields(row: &str, n: usize) -> Vec<String> {
    let mut rest = row.trim_matches([' ', '\t']);
    let mut out = Vec::new();
    for i in 0..n {
        if i + 1 == n {
            out.push(rest.to_string());
            break;
        }
        let end = rest.find([' ', '\t']).unwrap_or(rest.len());
        out.push(rest.get(..end).unwrap_or_default().to_string());
        rest = rest
            .get(end..)
            .unwrap_or_default()
            .trim_start_matches([' ', '\t']);
    }
    out
}

/// A table loop, `while read -r A B …; do BODY done <<'TAG'` + rows + `TAG` (the supervisor's ownership pairs): the
/// body's probes are read once per row with the variables bound to the row's fields, in place of the computed probes
/// [`line_probes`] gave the body. A body that assigns one of the variables, an unquoted tag whose rows hold `$`, `` ` ``
/// or `\`, or a loop with no closing tag is left as it was.
fn table_loops(name: &str, script: &str, ctx: &Ctx, out: &mut Vec<Probe>) {
    let lines: Vec<&str> = script.lines().collect();
    for (s, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        let indent = line.len() - t.len();
        let Some(names) = t
            .strip_prefix("while read -r ")
            .and_then(|r| r.trim_end().strip_suffix("; do"))
        else {
            continue;
        };
        let names: Vec<&str> = names.split_whitespace().collect();
        let ident = |w: &str| {
            !w.is_empty()
                && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !w.starts_with(|c: char| c.is_ascii_digit())
        };
        if names.is_empty() || !names.iter().all(|w| ident(w)) {
            continue;
        }
        let Some((m, close)) = lines.iter().enumerate().skip(s + 1).find(|(_, l)| {
            l.len() - l.trim_start().len() == indent && l.trim_start().starts_with("done <<")
        }) else {
            continue;
        };
        let spec = close
            .trim_start()
            .strip_prefix("done <<")
            .unwrap_or_default()
            .trim();
        if spec.starts_with('<') {
            // `done <<<"$x"`: a here-string, not a table.
            continue;
        }
        let (strip_tabs, spec) = match spec.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, spec),
        };
        let quoted = spec.starts_with(['\'', '"']);
        let tag = spec.trim_matches(['\'', '"']);
        if tag.is_empty() || !ident(tag) {
            continue;
        }
        let mut rows: Vec<&str> = Vec::new();
        let mut closed = false;
        for l in lines.iter().skip(m + 1) {
            let l = if strip_tabs {
                l.trim_start_matches('\t')
            } else {
                *l
            };
            if l == tag {
                closed = true;
                break;
            }
            rows.push(l);
        }
        if !closed || (!quoted && rows.iter().any(|r| r.contains(['$', '`', '\\']))) {
            continue;
        }
        let body: Vec<(usize, &str)> = (s + 1..m)
            .filter_map(|i| lines.get(i).map(|l| (i, *l)))
            .collect();
        let assigns = body.iter().any(|(_, l)| {
            names
                .iter()
                .any(|v| l.trim_start().starts_with(&format!("{v}=")))
        });
        if assigns {
            continue;
        }
        let mut expanded = Vec::new();
        for row in &rows {
            let mut vars = ctx.vars.clone();
            for (v, value) in names.iter().zip(read_fields(row, names.len())) {
                vars.insert((*v).to_string(), Some(vec![Part::Lit(value)]));
            }
            let row_ctx = Ctx {
                vars: &vars,
                all: ctx.all,
            };
            for (i, l) in &body {
                for kind in line_probes(&row_ctx, l, LineAt::default()) {
                    expanded.push(Probe {
                        script: name.to_string(),
                        line: i + 1,
                        text: format!("{} [row: {row}]", l.trim()),
                        kind,
                    });
                }
            }
        }
        out.retain(|p| !(s + 2..=m).contains(&p.line));
        out.extend(expanded);
    }
}

/// The flags after which `node` takes a program text.
const NODE_PROGRAM_FLAGS: &[&str] = &["--eval", "--print", "-e", "-p"];

/// `node -e '<program>' ARGS…` (also `-p`, `--eval`, `--print`), the program possibly spanning lines: every core
/// module it loads, as [`Test::Loads`] at the line of `node`. A `require('./server/X')` literal in the program
/// counts in the supervisor, whose working directory is core's root (it reads `$PWD/server/…`); an argument naming a
/// core file counts in any script (the program reads `process.argv[1]`). A positional argument (`"$1"`) is a
/// helper's own body (its callers are the probes); any other computed argument is a [`ProbeKind::Dynamic`].
fn node_evals(name: &str, script: &str, ctx: &Ctx, out: &mut Vec<Probe>) -> Vec<(usize, usize)> {
    let mut positionals: Vec<(usize, usize)> = Vec::new();
    let supervisor = name.ends_with("web-supervisor.sh");
    let mut from = 0usize;
    while let Some(rel) = script.get(from..).and_then(|s| s.find("node ")) {
        let at = from + rel;
        from = at + "node ".len();
        let before = script.get(..at).unwrap_or_default();
        if !before
            .chars()
            .next_back()
            .is_none_or(|c| matches!(c, ' ' | '\t' | '\n' | '(' | ';' | '|' | '&'))
        {
            continue;
        }
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let line_no = before.matches('\n').count() + 1;
        let line = script
            .get(line_start..)
            .unwrap_or_default()
            .split('\n')
            .next()
            .unwrap_or_default();
        if line.trim_start().starts_with('#') {
            continue;
        }
        let after = script.get(from..).unwrap_or_default();
        let Some(program_at) = node_program_start(after) else {
            continue;
        };
        let mut chars = program_at.chars();
        let Some(q) = chars.next().filter(|c| *c == '\'' || *c == '"') else {
            // `node -e "$prog"` is a quote too; a bare word program is not read.
            continue;
        };
        let rest = chars.as_str();
        let Some(end) = closing_quote(rest, q) else {
            continue;
        };
        let program = rest.get(..end).unwrap_or_default();
        let tail = continued(rest.get(end + 1..).unwrap_or_default());
        let tail = tail.as_str();
        let mut kinds: Vec<ProbeKind> = Vec::new();
        let computed = q == '"' && program.contains(['$', '`']);
        if computed && (supervisor || line.contains("core")) {
            kinds.push(ProbeKind::Dynamic {
                file: None,
                why: "node runs a program computed at run time".into(),
            });
        }
        let push_file = |file: String, kinds: &mut Vec<ProbeKind>| {
            let kind = ProbeKind::Known {
                file,
                filter: Filter::Raw,
                here: false,
                test: Test::Loads {
                    via: "node -e".into(),
                },
            };
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        };
        if supervisor {
            for spec in reach::requires(program) {
                if spec.contains(['$', '`']) {
                    continue;
                }
                match spec.strip_prefix("./") {
                    Some(path) if path.starts_with("server/") && !path.contains("..") => {
                        push_file(path.to_string(), &mut kinds);
                    }
                    _ if spec.contains("server/") => kinds.push(ProbeKind::Dynamic {
                        file: None,
                        why: format!("node requires {spec} (not a plain core path)"),
                    }),
                    _ => {}
                }
            }
        }
        let toks = tokens(tail);
        let mut j = 0usize;
        while let Some(t) = toks.get(j) {
            if is_end(t) {
                break;
            }
            match t {
                Tok::Op(_) => {
                    // A redirection and its target.
                    j += 2;
                    continue;
                }
                Tok::Word(w) => {
                    // `"$1"` reads as an empty literal then the variable.
                    if let Some(n) = positional(w) {
                        positionals.push((line_no, n));
                    } else {
                        // `local m="$1"; node -e '…' "$m"`: the helper's argument too (review F6 of #2878 item 6).
                        for n in carried(w, ctx.all, 0) {
                            positionals.push((line_no, n));
                        }
                        match ctx.core_path(w) {
                            Some(Some(file)) => push_file(file, &mut kinds),
                            Some(None) => {}
                            None if line.contains("core") || tail.contains("core") => {
                                kinds.push(ProbeKind::Dynamic {
                                    file: None,
                                    why: "node reads a file computed at run time".into(),
                                });
                            }
                            None => {}
                        }
                    }
                }
            }
            j += 1;
        }
        for kind in kinds {
            out.push(Probe {
                script: name.to_string(),
                line: line_no,
                text: line.trim().to_string(),
                kind,
            });
        }
    }
    positionals
}

/// The text of `node`'s program after `node ` (`after`), starting at its opening quote: past other options
/// (`--no-warnings`, `--input-type=commonjs`; `-r`/`--require`/`--import` and their module), at `-e`/`-p`/
/// `--eval`/`--print`, a cluster of `e`/`p` (`-pe`), or the flag with the quote attached (`-e'…'`). None for a
/// script path (`node x.js`) or no program (p22 review item 6).
fn node_program_start(after: &str) -> Option<&str> {
    let mut rest = after.trim_start_matches([' ', '\t']);
    for _ in 0..16 {
        let word_end = rest
            .find([' ', '\t', '\n', '\'', '"'])
            .unwrap_or(rest.len());
        let word = rest.get(..word_end)?;
        let next = rest.get(word_end..)?;
        let program_flag = NODE_PROGRAM_FLAGS.contains(&word)
            || word.strip_prefix('-').is_some_and(|c| {
                !c.is_empty() && !c.starts_with('-') && c.chars().all(|x| x == 'e' || x == 'p')
            });
        if program_flag {
            let at = next.trim_start_matches([' ', '\t']);
            return at.starts_with(['\'', '"']).then_some(at);
        }
        if !word.starts_with('-') || word.len() < 2 || next.starts_with(['\'', '"']) {
            return None;
        }
        rest = next.trim_start_matches([' ', '\t']);
        if matches!(word, "-r" | "--require" | "--import") {
            // The module word: a preload of a core file is not read here (none in the scripts).
            let end = rest.find([' ', '\t', '\n']).unwrap_or(rest.len());
            rest = rest.get(end..)?.trim_start_matches([' ', '\t']);
        }
    }
    None
}

/// `text` up to its line's end, with the lines a trailing `\` continues joined in (the `\` and newline dropped).
/// As bash: only a `\` that is the line's last character and not itself escaped continues it (`\ ` at the end is
/// an escaped blank, `\\` a literal backslash; p24 review #2878 item 5), and the pair is removed with nothing in
/// its place (`a\` + `b` is `ab`).
fn continued(text: &str) -> String {
    let mut out = String::new();
    for line in text.split('\n') {
        let escapes = line.chars().rev().take_while(|c| *c == '\\').count();
        match line.strip_suffix('\\').filter(|_| escapes % 2 == 1) {
            Some(head) => out.push_str(head),
            None => {
                out.push_str(line);
                break;
            }
        }
    }
    out
}

/// Whether a word is `"$@"` (also unquoted) or an unquoted `$*`: every argument of the helper it is in, one word each.
/// A quoted `"$*"` is ONE word (the arguments joined), so the words after it keep their places ([`carried`] reads it
/// as argument 1; review of the F6 change).
fn all_args(w: &[Part]) -> bool {
    match w {
        [Part::Var(v)] => v == "@" || v == "*",
        [Part::Lit(e), Part::Var(v)] => e.is_empty() && v == "@",
        _ => false,
    }
}

/// Whether a word is a quoted `"$*"`.
fn joined_args(w: &[Part]) -> bool {
    matches!(w, [Part::Lit(e), Part::Var(v)] if e.is_empty() && v == "*")
}

/// The positional parameters of the enclosing helper a word carries (review F6 of #2878 item 6): `"$1"` itself, or a
/// name the script assigns one (`local f="$1"`, also through another such name, as [`all_assignments`] records them;
/// a name of the same spelling in another helper counts too: stricter, never fail-open).
fn carried(w: &[Part], all: &BTreeMap<String, Vec<Vec<Part>>>, depth: usize) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    if let Some(m) = positional(w) {
        out.insert(m);
        return out;
    }
    if joined_args(w) {
        // `"$*"` starts with argument 1 (a path the caller passes as `$1` and nothing after it).
        out.insert(1);
        return out;
    }
    if depth >= 4 {
        return out;
    }
    let parts: Vec<&Part> = w
        .iter()
        .filter(|p| !matches!(p, Part::Lit(s) if s.is_empty()))
        .collect();
    if let [Part::Var(v)] = parts.as_slice() {
        for value in all.get(v.as_str()).map(Vec::as_slice).unwrap_or_default() {
            out.extend(carried(value, all, depth + 1));
        }
    }
    out
}

/// The enclosing helper's positional parameters the `a`-th argument of a call carries: `"$@"`/`"$*"` as word `i`
/// (0-based) hands on argument `a - i` for every `a` past it (review F6 of #2878 item 6), else [`carried`] of the
/// `a`-th word. A `shift` in the helper is not followed.
fn passed_on(
    words: &[&[Part]],
    a: usize,
    all: &BTreeMap<String, Vec<Vec<Part>>>,
) -> BTreeSet<usize> {
    let Some(at) = a.checked_sub(1) else {
        return BTreeSet::new();
    };
    if let Some(i) = words.iter().position(|w| all_args(w)).filter(|i| at >= *i) {
        return BTreeSet::from([a - i]);
    }
    words
        .get(at)
        .map(|w| carried(w, all, 0))
        .unwrap_or_default()
}

/// The positional parameter a word is (`"$1"`, `$2`), if it is nothing else.
fn positional(w: &[Part]) -> Option<usize> {
    let only = w.iter().any(|p| matches!(p, Part::Var(_)))
        && w.iter().all(|p| match p {
            Part::Lit(s) => s.is_empty(),
            Part::Var(v) => v.chars().all(|c| c.is_ascii_digit()),
            Part::Subst(_) => false,
        });
    match w {
        [.., Part::Var(v)] if only => v.parse().ok(),
        _ => None,
    }
}

/// The argument words of the command whose name is at `toks[k]`, up to the command's end: redirections and their
/// targets are not arguments (p24 review #2878 item 6: `f 2>/dev/null "$x"` passes `"$x"` as `$1`).
fn call_args(toks: &[Tok], k: usize) -> Vec<&[Part]> {
    let mut out = Vec::new();
    let mut j = k + 1;
    while let Some(t) = toks.get(j) {
        if is_end(t) {
            break;
        }
        match t {
            Tok::Op(_) => j += 2,
            Tok::Word(w) => {
                out.push(w.as_slice());
                j += 1;
            }
        }
    }
    out
}

/// A helper (`name() {` … `}`, not an evaluator nor `code_has`/`core_requires`) whose `node` program reads a
/// positional argument (`node -e '…' "$1"`, line `at` in `positionals`): each call whose N-th argument names a core
/// file is a [`Test::Loads`] probe of it at the call, a computed N-th argument a computed probe (p22 review item 4).
/// A helper whose body passes its own `"$M"` on as such an argument reads its M-th argument the same way (p24 review
/// #2878 item 6: before, the wrapper's calls were never read); a positional argument at a call is the caller's own
/// body, whose callers are the probes.
fn positional_node_helpers(
    name: &str,
    script: &str,
    ctx: &Ctx,
    positionals: &[(usize, usize)],
    out: &mut Vec<Probe>,
) {
    let lines: Vec<&str> = script.lines().collect();
    // Every helper definition: name, first and last line.
    let mut defs: Vec<(String, usize, usize)> = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        let fname: String = t
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if fname.is_empty()
            || !t.get(fname.len()..).is_some_and(|r| r.starts_with("() {"))
            || is_evaluator(&fname)
            || matches!(fname.as_str(), "code_has" | "core_requires")
        {
            continue;
        }
        defs.push((fname, n, function_end(&lines, n).unwrap_or(n)));
    }
    let mut helpers: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for (fname, first, last) in &defs {
        let args: BTreeSet<usize> = positionals
            .iter()
            .filter(|(at, _)| (first + 1..=last + 1).contains(at))
            .map(|(_, a)| *a)
            .filter(|a| *a >= 1)
            .collect();
        if !args.is_empty() {
            helpers.entry(fname.clone()).or_default().extend(args);
        }
    }
    // Wrappers, to a fixed point (bounded: each round adds an argument or stops).
    for _ in 0..16 {
        let mut added = false;
        for (outer, first, last) in &defs {
            for line in lines.get(*first..=*last).unwrap_or_default() {
                for toks in commands(line) {
                    for (k, t) in toks.iter().enumerate() {
                        let Some(inner) = lit(Some(t)) else { continue };
                        let Some(args) = helpers.get(inner) else {
                            continue;
                        };
                        if matches!(toks.get(k + 1), Some(Tok::Op(o)) if o == "(") {
                            continue;
                        }
                        let words = call_args(&toks, k);
                        let passed: Vec<usize> = args
                            .iter()
                            .flat_map(|a| passed_on(&words, *a, ctx.all))
                            .filter(|m| *m >= 1)
                            .collect();
                        for m in passed {
                            added |= helpers.entry(outer.clone()).or_default().insert(m);
                        }
                    }
                }
            }
        }
        if !added {
            break;
        }
    }
    for (fname, args) in &helpers {
        let ranges: Vec<(usize, usize)> = defs
            .iter()
            .filter(|(d, _, _)| d == fname)
            .map(|(_, f, l)| (*f, *l))
            .collect();
        for (n, line) in lines.iter().enumerate() {
            if ranges.iter().any(|(f, l)| (*f..=*l).contains(&n)) {
                continue;
            }
            for toks in commands(line) {
                for (k, t) in toks.iter().enumerate() {
                    if lit(Some(t)) != Some(fname.as_str())
                        || matches!(toks.get(k + 1), Some(Tok::Op(o)) if o == "(")
                    {
                        continue;
                    }
                    let words = call_args(&toks, k);
                    let inside = defs.iter().any(|(_, f, l)| (*f..=*l).contains(&n));
                    // The words that can be the helper's `a`-th argument: that word, or with `"$@"` (or an
                    // unquoted `$*`) at word i <= a - 1 every word after it, since the caller's own arguments come
                    // first (review of the F6 change: `mm "$@" "$tree/core/x.cjs"` must still read x.cjs).
                    let mut read: Vec<&[Part]> = Vec::new();
                    for a in args {
                        let Some(at) = a.checked_sub(1) else { continue };
                        match words.iter().position(|w| all_args(w)).filter(|i| at >= *i) {
                            Some(i) => read.extend(words.iter().skip(i + 1).copied()),
                            None => read.extend(words.get(at).copied()),
                        }
                    }
                    read.dedup();
                    for w in read {
                        if positional(w).is_some() || (inside && !carried(w, ctx.all, 0).is_empty())
                        {
                            // Another helper's body passing its own argument on (also through a local): its
                            // callers are read.
                            continue;
                        }
                        let kind = match ctx.core_path(w) {
                            Some(Some(file)) => ProbeKind::Known {
                                file,
                                filter: Filter::Raw,
                                here: false,
                                test: Test::Loads {
                                    via: format!("{fname} (node)"),
                                },
                            },
                            Some(None) => continue,
                            None if line.contains("core") => ProbeKind::Dynamic {
                                file: None,
                                why: format!(
                                    "{fname} runs node on an argument computed at run time"
                                ),
                            },
                            None => continue,
                        };
                        out.push(Probe {
                            script: name.to_string(),
                            line: n + 1,
                            text: line.trim().to_string(),
                            kind,
                        });
                    }
                }
            }
        }
    }
}

/// The byte offset of the quote that closes a shell `'…'` (the next `'`) or `"…"` (the next `"` not escaped by
/// `\`) whose text starts at `text`.
fn closing_quote(text: &str, q: char) -> Option<usize> {
    if q == '\'' {
        return text.find('\'');
    }
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return Some(i),
            _ => {}
        }
    }
    None
}

/// The module and every file its static relative requires reach in `tree` (what `node` runs when it loads it).
fn loaded(tree: &Tree, file: &str) -> BTreeSet<String> {
    let none = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut stack = vec![file.to_string()];
    // `require('./server/x')` names `server/x.cjs` (or `server/x/index.cjs`) to Node.
    if let Some(resolved) = reach::resolve(tree, &none, "", &format!("./{file}")) {
        stack.push(resolved);
    }
    while let Some(f) = stack.pop() {
        if !seen.insert(f.clone()) {
            continue;
        }
        let Some(text) = tree.get(&f) else {
            continue;
        };
        for spec in reach::requires(text) {
            if let Some(next) = reach::resolve(tree, &none, &f, spec) {
                stack.push(next);
            }
        }
    }
    seen
}

// ---------------------------------------------------------------------------------------------------------------
// Answers

/// grep's lines: split on `\n` only (a `\r` stays in the line), no empty line after a final newline.
fn grep_lines(text: &str) -> Vec<&str> {
    let mut v: Vec<&str> = text.split('\n').collect();
    if v.last() == Some(&"") {
        v.pop();
    }
    v
}

/// The lines grep reads from a here-string of `lines` (see [`ProbeKind::Known`]'s `here`): trailing empty lines
/// dropped, and one empty line when nothing is left.
pub fn here_lines(mut lines: Vec<&str>) -> Vec<&str> {
    while lines.last() == Some(&"") {
        lines.pop();
    }
    if lines.is_empty() {
        lines.push("");
    }
    lines
}

/// The lines a filter keeps.
pub fn filtered(text: &str, filter: Filter) -> Vec<&str> {
    let lines = grep_lines(text);
    match filter {
        Filter::Raw => lines,
        Filter::CodeLines => lines
            .into_iter()
            .filter(|l| {
                let t = l.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '\u{b}');
                !(t.starts_with("//")
                    || t.starts_with("/*")
                    || t.starts_with('*')
                    || t.starts_with('#'))
            })
            .collect(),
        Filter::CodeHas | Filter::CodeBody => {
            let body = filter == Filter::CodeBody;
            let (mut block, mut pend) = (false, false);
            let mut out = Vec::new();
            for l in lines {
                if block {
                    if l.contains("*/") {
                        block = false;
                    }
                    continue;
                }
                if body {
                    if l.starts_with("#[cfg(test)]") {
                        pend = true;
                        continue;
                    }
                    if pend && (l.starts_with("#[") || l.chars().all(|c| c == ' ' || c == '\t')) {
                        continue;
                    }
                    if pend {
                        pend = false;
                        if is_mod_line(l) {
                            break;
                        }
                    }
                }
                let t = l.trim_start_matches([' ', '\t']);
                if t.starts_with("//") {
                    continue;
                }
                if t.starts_with("/*") {
                    if !t.contains("*/") {
                        block = true;
                    }
                    continue;
                }
                out.push(l);
            }
            out
        }
    }
}

/// `^(pub(\([a-z]+\))? )?mod[ \t]`
fn is_mod_line(l: &str) -> bool {
    let mut rest = l;
    if let Some(r) = rest.strip_prefix("pub") {
        let r = match r.strip_prefix('(') {
            Some(inner) => match inner.find(')') {
                Some(close)
                    if close > 0
                        && inner
                            .get(..close)
                            .is_some_and(|w| w.chars().all(|c| c.is_ascii_lowercase())) =>
                {
                    inner.get(close + 1..).unwrap_or_default()
                }
                _ => return false,
            },
            None => r,
        };
        match r.strip_prefix(' ') {
            Some(r) => rest = r,
            None => return false,
        }
    }
    rest.strip_prefix("mod")
        .is_some_and(|r| r.starts_with([' ', '\t']))
}

/// The lines grep selects (`-v`: the ones that do not match), with their 1-based number among `lines`; Err when
/// the pattern cannot be decided here.
fn grep_selected(
    lines: &[&str],
    syntax: Syntax,
    pattern: &str,
    whole_line: bool,
    invert: bool,
) -> Result<Vec<(usize, String)>, Answer> {
    let hit = grep_matcher(syntax, pattern, whole_line)?;
    Ok(lines
        .iter()
        .enumerate()
        .filter(|(_, l)| hit(l) != invert)
        .map(|(n, l)| (n + 1, (*l).to_string()))
        .collect())
}

fn grep_output(
    lines: &[&str],
    syntax: Syntax,
    pattern: &str,
    whole_line: bool,
    invert: bool,
    out: Output,
) -> Answer {
    let selected = match grep_selected(lines, syntax, pattern, whole_line, invert) {
        Ok(s) => s,
        Err(a) => return a,
    };
    if invert && matches!(out, Output::Only | Output::OnlyNumbered) {
        // `-o -v` prints nothing at all.
        return Answer::Lines(Vec::new());
    }
    let parts = match out {
        Output::Only | Output::OnlyNumbered => match grep_parts(syntax, pattern, whole_line) {
            Ok(p) => Some(p),
            Err(a) => return a,
        },
        _ => None,
    };
    Answer::Lines(match (out, parts) {
        (Output::Count, _) => vec![selected.len().to_string()],
        (Output::Numbered, _) => selected
            .into_iter()
            .map(|(n, l)| format!("{n}:{l}"))
            .collect(),
        (Output::Selected, _) => selected.into_iter().map(|(_, l)| l).collect(),
        (Output::OnlyNumbered, Some(parts)) => selected
            .iter()
            .flat_map(|(n, l)| parts(l).into_iter().map(move |p| format!("{n}:{p}")))
            .collect(),
        (_, Some(parts)) => selected.iter().flat_map(|(_, l)| parts(l)).collect(),
        (_, None) => Vec::new(),
    })
}

type Parts = Box<dyn Fn(&str) -> Vec<String>>;

/// What `grep -o` prints for one line ([`ere::only_parts`]); with `-x` the whole line when it matches.
fn grep_parts(syntax: Syntax, pattern: &str, whole_line: bool) -> Result<Parts, Answer> {
    if whole_line {
        let hit = grep_matcher(syntax, pattern, true)?;
        return Ok(Box::new(move |l: &str| {
            if !l.is_empty() && hit(l) {
                vec![l.to_string()]
            } else {
                Vec::new()
            }
        }));
    }
    let parts: Parts = match syntax {
        Syntax::Fixed => {
            let pats: Vec<Vec<char>> = pattern.split('\n').map(|p| p.chars().collect()).collect();
            Box::new(move |l: &str| {
                ere::only_parts(l, |chars, at| {
                    pats.iter()
                        .filter(|p| chars.get(at..).is_some_and(|rest| rest.starts_with(p)))
                        .map(|p| at + p.len())
                        .max()
                })
            })
        }
        Syntax::Extended | Syntax::Basic => {
            let mut res = Vec::new();
            for p in pattern.split('\n') {
                let r = if syntax == Syntax::Extended {
                    Regex::ere(p)
                } else {
                    Regex::bre(p)
                };
                match r {
                    Ok(r) => res.push(r),
                    Err(ere::Error::Unsupported(why)) => return Err(Answer::Unchecked(why)),
                    Err(ere::Error::Invalid(why)) => {
                        return Err(Answer::Unchecked(format!("grep would fail: {why}")))
                    }
                }
            }
            Box::new(move |l: &str| {
                ere::only_parts(l, |chars, at| {
                    res.iter().filter_map(|r| r.longest_at(chars, at)).max()
                })
            })
        }
    };
    Ok(parts)
}

type Matcher = Box<dyn Fn(&str) -> bool>;

/// grep's line test for `pattern` (one pattern per `\n`-separated part, any of them).
fn grep_matcher(syntax: Syntax, pattern: &str, whole_line: bool) -> Result<Matcher, Answer> {
    let m: Matcher = match syntax {
        Syntax::Fixed => {
            let pats: Vec<String> = pattern.split('\n').map(str::to_string).collect();
            Box::new(move |l: &str| {
                pats.iter().any(|p| {
                    if whole_line {
                        l == p.as_str()
                    } else {
                        l.contains(p.as_str())
                    }
                })
            })
        }
        Syntax::Extended | Syntax::Basic => {
            let mut res = Vec::new();
            for p in pattern.split('\n') {
                let r = if syntax == Syntax::Extended {
                    Regex::ere(p)
                } else {
                    Regex::bre(p)
                };
                match r {
                    Ok(r) => res.push(r),
                    Err(ere::Error::Unsupported(why)) => return Err(Answer::Unchecked(why)),
                    Err(ere::Error::Invalid(why)) => {
                        return Err(Answer::Unchecked(format!("grep would fail: {why}")))
                    }
                }
            }
            Box::new(move |l: &str| res.iter().any(|r| r.is_match(l, whole_line)))
        }
    };
    Ok(m)
}

fn grep_answer(
    lines: &[&str],
    syntax: Syntax,
    pattern: &str,
    whole_line: bool,
    invert: bool,
) -> Answer {
    match grep_matcher(syntax, pattern, whole_line) {
        Ok(hit) => Answer::Match(lines.iter().any(|l| hit(l) != invert)),
        Err(a) => a,
    }
}

/// `core_requires`: a `require` that is code and not a property, then `(`, one quoted literal equal to `module`
/// (or a template without `${`), then `)`; whitespace between. A text that does not lex is "invalid"; a literal with
/// a backslash escape is unchecked (Node decodes it; this reader does not).
fn requires_answer(text: &str, module: &str) -> Answer {
    let lexed = jsspan::lex(text);
    if lexed.broken.is_some() {
        return Answer::Requires("invalid");
    }
    let bytes = text.as_bytes();
    let skip_ws = |mut i: usize| {
        while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
            i += 1;
        }
        i
    };
    for at in jsspan::word_positions(text, 0, text.len(), "require", false) {
        if !lexed.is_code(at) {
            continue;
        }
        let mut i = skip_ws(at + "require".len());
        if bytes.get(i) != Some(&b'(') {
            continue;
        }
        i = skip_ws(i + 1);
        let Some(&q) = bytes.get(i) else { continue };
        if !matches!(q, b'\'' | b'"' | b'`') {
            continue;
        }
        let start = i + 1;
        let mut j = start;
        while bytes.get(j).is_some_and(|b| *b != q && *b != b'\n') {
            j += 1;
        }
        if bytes.get(j) != Some(&q) {
            continue;
        }
        let value = text.get(start..j).unwrap_or_default();
        if q == b'`' && value.contains("${") {
            continue;
        }
        if value.contains('\\') {
            return Answer::Unchecked("a require literal with an escape".into());
        }
        if bytes.get(skip_ws(j + 1)) == Some(&b')') && value == module {
            return Answer::Requires("yes");
        }
    }
    Answer::Requires("no")
}

/// The probe's answer on `tree`; None for a dynamic probe.
pub fn answer(probe: &Probe, tree: &Tree) -> Option<Answer> {
    let ProbeKind::Known {
        file,
        filter,
        here,
        test,
    } = &probe.kind
    else {
        return None;
    };
    if let Test::Serves { path } = test {
        return Some(serves_answer(tree, file, path.as_deref()));
    }
    let Some(text) = tree.get(file) else {
        return Some(match test {
            Test::Requires { .. } => Answer::Requires("no"),
            Test::Grep { .. }
            | Test::GrepOut { .. }
            | Test::Evaluated { .. }
            | Test::Loads { .. }
            | Test::SedPrint { .. }
            | Test::SetHas { .. }
            | Test::Serves { .. } => Answer::Missing,
        });
    };
    Some(match test {
        Test::Grep {
            syntax,
            pattern,
            whole_line,
            invert,
        } => {
            let lines = filtered(text, *filter);
            let lines = if *here { here_lines(lines) } else { lines };
            grep_answer(&lines, *syntax, pattern, *whole_line, *invert)
        }
        Test::GrepOut {
            syntax,
            pattern,
            whole_line,
            invert,
            out,
        } => {
            let lines = filtered(text, *filter);
            let lines = if *here { here_lines(lines) } else { lines };
            grep_output(&lines, *syntax, pattern, *whole_line, *invert, *out)
        }
        Test::Requires { module } => requires_answer(text, module),
        Test::Evaluated { helper } => Answer::Unchecked(format!("{helper} evaluates the module")),
        Test::Loads { via } => {
            Answer::Unchecked(format!("{via} loads the module and its requires"))
        }
        Test::SedPrint { syntax, pattern } => {
            let re = if *syntax == Syntax::Extended {
                Regex::ere(pattern)
            } else {
                Regex::bre(pattern)
            };
            let lines = filtered(text, *filter);
            let lines = if *here { here_lines(lines) } else { lines };
            match re {
                Ok(re) => Answer::Lines(
                    lines
                        .into_iter()
                        .filter(|l| re.is_match(l, false))
                        .map(str::to_string)
                        .collect(),
                ),
                Err(ere::Error::Unsupported(why)) => Answer::Unchecked(why),
                Err(ere::Error::Invalid(why)) => {
                    Answer::Unchecked(format!("sed would fail: {why}"))
                }
            }
        }
        Test::SetHas { name, op } => {
            let lines = filtered(text, *filter);
            let lines = if *here { here_lines(lines) } else { lines };
            Answer::Match(set_has(&lines, name, op))
        }
        Test::Serves { .. } => Answer::Unchecked("unreachable".into()),
    })
}

/// `ex_set_has`' awk program over `lines`.
fn set_has(lines: &[&str], name: &str, op: &str) -> bool {
    let start = format!("const {name} = new Set([");
    let want = format!("'{op}'");
    let mut buf: Option<String> = None;
    for l in lines {
        if buf.is_none() && l.starts_with(&start) {
            buf = Some(String::new());
        }
        if let Some(b) = buf.as_mut() {
            b.push_str(l);
            if l.contains(']') {
                return b.contains(&want);
            }
        }
    }
    false
}

/// Whether core path `key` is one of the modules `ex_core_serves` reads under `dir` (given with its `/`): bash's
/// `"$dir"/*.cjs "$dir"/*/*.cjs` (no dot names), less `*.test.cjs` and `fixtures/`.
pub fn serves_file(dir: &str, key: &str) -> bool {
    let Some(rest) = key.strip_prefix(dir) else {
        return false;
    };
    let segs: Vec<&str> = rest.split('/').collect();
    (1..=2).contains(&segs.len())
        && segs.iter().all(|s| !s.is_empty() && !s.starts_with('.'))
        && rest.ends_with(".cjs")
        && !rest.ends_with(".test.cjs")
        && !rest.starts_with("fixtures/")
}

/// Every `'/…'` and `"/…"` in `line` (a quote, `/`, up to the next same quote), quotes kept.
fn slash_literals(line: &str, out: &mut BTreeSet<String>) {
    for q in ['\'', '"'] {
        for (i, c) in line.char_indices() {
            if c != q {
                continue;
            }
            let Some(rest) = line.get(i + 1..) else {
                continue;
            };
            if !rest.starts_with('/') {
                continue;
            }
            if let Some(end) = rest.find(q) {
                out.insert(format!("{q}{}{q}", rest.get(..end).unwrap_or_default()));
            }
        }
    }
}

fn serves_answer(tree: &Tree, dir: &str, path: Option<&str>) -> Answer {
    let mut literals = BTreeSet::new();
    let mut found = false;
    for (key, text) in tree {
        if !serves_file(dir, key) {
            continue;
        }
        for l in here_lines(filtered(text, Filter::CodeBody)) {
            match path {
                Some(p) => {
                    found |= l.contains(&format!("'{p}'")) || l.contains(&format!("\"{p}\""));
                }
                None => slash_literals(l, &mut literals),
            }
        }
    }
    match path {
        Some(_) => Answer::Match(found),
        None => Answer::Lines(literals.into_iter().collect()),
    }
}

/// A probe whose answer the edits change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flip {
    pub probe: Probe,
    pub before: Answer,
    pub after: Answer,
}

/// What the edits do to noevia's probes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Effect {
    /// Answers that change (the pairing block reads core differently after the train).
    pub flips: Vec<Flip>,
    /// Known probes of a changed file that could not be decided (an unsupported pattern): read them by hand.
    pub unchecked: Vec<(Probe, String)>,
    /// Computed probes of a changed file (a pattern or flag this reader cannot decide), and computed probes of no file
    /// whose file word has too many expansions to follow ([`TOO_MANY_FILES`], whenever any file changed): they block
    /// too.
    pub dynamic: Vec<Probe>,
    /// Computed probes of no known file (a helper's argument, a loop over modules), listed whenever any file
    /// changed: the pairing loops the train reads by hand (not blocking: they name no file to compare).
    pub unresolved: Vec<Probe>,
}

impl Effect {
    /// Whether nothing blocks an apply (flips, undecided probes and computed probes of an edited file do).
    pub fn clean(&self) -> bool {
        self.flips.is_empty() && self.unchecked.is_empty() && self.dynamic.is_empty()
    }
}

/// The probes whose answer differs between `before` and `after` (only files whose text changed are read).
pub fn flips(probes: &[Probe], before: &Tree, after: &Tree) -> Effect {
    let mut effect = Effect::default();
    let any_change = before != after;
    for p in probes {
        let changed = |f: &str| before.get(f) != after.get(f);
        match &p.kind {
            ProbeKind::Dynamic { file: Some(f), .. } => {
                if changed(f) {
                    effect.dynamic.push(p.clone());
                }
            }
            ProbeKind::Dynamic { file: None, why } => {
                if any_change && blocks_without_file(why) {
                    effect.dynamic.push(p.clone());
                } else if any_change {
                    effect.unresolved.push(p.clone());
                }
            }
            ProbeKind::Known { file, test, .. } => {
                let touched = match test {
                    Test::Loads { .. } => loaded(before, file)
                        .union(&loaded(after, file))
                        .any(|f| changed(f.as_str())),
                    Test::Serves { .. } => before
                        .keys()
                        .chain(after.keys())
                        .filter(|k| serves_file(file, k))
                        .any(|k| changed(k.as_str())),
                    _ => changed(file),
                };
                if !touched {
                    continue;
                }
                if let Test::Loads { via } = test {
                    // Both sides may read "no file" (an extensionless spec): a touched load blocks regardless.
                    let why = format!("{via} loads the module and its requires");
                    effect.unchecked.push((p.clone(), why));
                    continue;
                }
                let (Some(b), Some(a)) = (answer(p, before), answer(p, after)) else {
                    continue;
                };
                match (&b, &a) {
                    (Answer::Unchecked(why), _) | (_, Answer::Unchecked(why)) => {
                        effect.unchecked.push((p.clone(), why.clone()));
                    }
                    _ if b != a => effect.flips.push(Flip {
                        probe: p.clone(),
                        before: b,
                        after: a,
                    }),
                    _ => {}
                }
            }
        }
    }
    effect
}

fn answer_label(a: &Answer) -> String {
    match a {
        Answer::Missing => "no file".into(),
        Answer::Match(true) => "match".into(),
        Answer::Match(false) => "no match".into(),
        Answer::Requires(s) => format!("requires: {s}"),
        Answer::Unchecked(why) => format!("unchecked ({why})"),
        Answer::Lines(v) if v.len() <= 2 => format!("lines: {}", v.join(" / ")),
        Answer::Lines(v) => format!("{} lines", v.len()),
    }
}

/// Markdown for the train's dry run.
pub fn report(effect: &Effect) -> String {
    let mut out = String::from("## noevia content probes\n\n");
    if effect.clean() && effect.unresolved.is_empty() {
        out.push_str("No probe of a changed core file changes its answer.\n");
        return out;
    }
    if !effect.flips.is_empty() {
        out.push_str("| Probe | File | Before | After | Line |\n|---|---|---|---|---|\n");
        for f in &effect.flips {
            out.push_str(&format!(
                "| {}:{} | `{}` | {} | {} | `{}` |\n",
                f.probe.script,
                f.probe.line,
                f.probe.file().unwrap_or("?"),
                answer_label(&f.before),
                answer_label(&f.after),
                f.probe.text.replace('|', "\\|")
            ));
        }
        out.push('\n');
    }
    for (p, why) in &effect.unchecked {
        out.push_str(&format!(
            "- UNCHECKED {}:{} ({why}): `{}`\n",
            p.script, p.line, p.text
        ));
    }
    for p in &effect.dynamic {
        let why = match &p.kind {
            ProbeKind::Dynamic { why, .. } => why.as_str(),
            ProbeKind::Known { .. } => "",
        };
        out.push_str(&format!(
            "- COMPUTED (blocks; check by hand) {}:{} ({why}): `{}`\n",
            p.script, p.line, p.text
        ));
    }
    for p in &effect.unresolved {
        out.push_str(&format!(
            "- no known file (read with the pairing block) {}:{}: `{}`\n",
            p.script, p.line, p.text
        ));
    }
    out
}

/// The scripts of a noevia tree that probe core.
pub const SCRIPTS: &[&str] = &[
    "deploy/tools/assemble-release.sh",
    "build/web-supervisor.sh",
];

/// [`scan`] over [`SCRIPTS`] of a noevia tree (a missing script is skipped).
pub fn scan_noevia(noevia: &Tree) -> Vec<Probe> {
    let mut out = Vec::new();
    for s in SCRIPTS {
        if let Some(text) = noevia.get(*s) {
            out.extend(scan(s, text));
        }
    }
    out
}

#[cfg(test)]
#[path = "probes_tests.rs"]
mod tests;
