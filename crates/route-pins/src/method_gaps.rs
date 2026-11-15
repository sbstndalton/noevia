//! What the front still hands to Node, per route-table row and method (council p30, pool item 8; research p30
//! note 2 item 3: "method-limited" rows).
//!
//! All but three routes.toml rows are `owner = "rust"` (the `node` rows forward every method), and 130 of the
//! others list `methods` (plus the catch-all): the front answers those methods and proxies every other one to Node (bins/noevia-server legacy_proxy.rs). Such a forwarded request is
//! answered in core by one of three things, and only the first can be pinned in the front without porting anything:
//!
//! * a recorded refusal stub ([`Answer::Refused`]): core's request chain refuses it with a fixed reply before any
//!   handler runs. The front could answer the same bytes itself ([`crate::PinTable`]), which makes the stub dead;
//! * a core handler line that names the route for that method ([`Answer::Handler`]): real Node behaviour. It must be
//!   ported (or proven unreachable) before the row can lose its Node fallback, and before any stub in front of it is
//!   deleted;
//! * nothing ([`Answer::Unnamed`]): no refusal and no core line naming the pattern for that method, so Node answers
//!   with whatever its fallthrough gives (by reading: not found). Record it before pinning: "named nowhere" is a
//!   text search, not a probe.
//!
//! The rules are the recorder's and [`crate::handlers_behind`]'s: a handler line counts for a method when
//! [`crate::methods_near`] reads no method on it, reads that method, or reads `GET` for a `HEAD` (Node answers HEAD
//! through the GET handler). Over-reporting a handler is the safe side: it only keeps a Node fallback.
//!
//! Which methods the front answers comes from the caller (`owns`): the front's own `--owned-routes` manifest
//! ([`crate::Manifest::owns`]) for a release, or the route table's own claim ([`Row::claims`]) when no binary is at
//! hand. The core facts come from a core tree ([`crate::recheck::handler_facts`]) or, for the recorded patterns
//! only, from the recording ([`recorded_facts`]).
//!
//! No I/O and no production caller: the routes.toml text is passed in.

use crate::{normalised, Recording, METHODS};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// One `[[route]]` block of contracts/http/routes.toml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub pattern: String,
    /// `rust` or `node`.
    pub owner: String,
    /// The methods a `rust` row answers; `None` = every method.
    pub methods: Option<Vec<String>>,
    /// The bundle + SPA fallback for every non-/api path no other row names (not a route of its own).
    pub catch_all: bool,
}

impl Row {
    /// Whether the route table itself says the front answers `method` on this row (routes.toml's header: a `rust` row
    /// answers its listed `methods`, every method when there is no list).
    pub fn claims(&self, method: &str) -> bool {
        self.owner == "rust"
            && self
                .methods
                .as_ref()
                .is_none_or(|l| l.iter().any(|m| m == method))
    }
}

/// A quoted TOML basic string without escapes (routes.toml uses none; an escape is refused, not guessed).
fn quoted(v: &str) -> Result<String, String> {
    let inner = v
        .strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .ok_or_else(|| format!("not a quoted string: {v}"))?;
    if inner.contains('"') || inner.contains('\\') {
        return Err(format!("unsupported string: {v}"));
    }
    Ok(inner.to_string())
}

/// A one-line `["GET", "POST"]` list of known methods.
fn method_list(v: &str) -> Result<Vec<String>, String> {
    let inner = v
        .strip_prefix('[')
        .and_then(|r| r.strip_suffix(']'))
        .ok_or_else(|| format!("not a one-line list: {v}"))?;
    let mut out = Vec::new();
    for item in inner.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let m = quoted(item)?;
        if !METHODS.contains(&m.as_str()) {
            return Err(format!("unknown method {m}"));
        }
        if out.contains(&m) {
            return Err(format!("method {m} listed twice"));
        }
        out.push(m);
    }
    if out.is_empty() {
        return Err("empty methods list".to_string());
    }
    Ok(out)
}

/// Strips a `# comment` after a value (outside the quotes; routes.toml values hold no `#`).
fn value_part(v: &str) -> &str {
    let mut in_str = false;
    for (i, c) in v.char_indices() {
        match c {
            '"' => in_str = !in_str,
            '#' if !in_str => return v.get(..i).unwrap_or(v).trim_end(),
            _ => {}
        }
    }
    v.trim_end()
}

/// Parses routes.toml's `[[route]]` blocks. Strict on purpose: another table, a key outside a block, a block without
/// `path` or `owner`, a repeated path, a multi-line value or an unknown method is an error, so a format change fails
/// loudly instead of reading as "fewer rows". Keys this module does not use (`client`, `executor`, …) are skipped.
pub fn parse_routes(text: &str) -> Result<Vec<Row>, String> {
    struct Open {
        line: usize,
        pattern: Option<String>,
        owner: Option<String>,
        methods: Option<Vec<String>>,
        catch_all: bool,
    }
    fn close(open: Open, rows: &mut Vec<Row>, seen: &mut BTreeSet<String>) -> Result<(), String> {
        let at = open.line;
        let pattern = open
            .pattern
            .ok_or_else(|| format!("line {at}: [[route]] without path"))?;
        let owner = open
            .owner
            .ok_or_else(|| format!("line {at}: [[route]] {pattern} without owner"))?;
        if owner != "rust" && owner != "node" {
            return Err(format!("line {at}: {pattern}: unknown owner {owner}"));
        }
        if !pattern.starts_with('/') {
            return Err(format!("line {at}: path {pattern} does not start with /"));
        }
        if !seen.insert(pattern.clone()) {
            return Err(format!("line {at}: path {pattern} listed twice"));
        }
        rows.push(Row {
            pattern,
            owner,
            methods: open.methods,
            catch_all: open.catch_all,
        });
        Ok(())
    }
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    let mut open: Option<Open> = None;
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[route]]" {
            if let Some(o) = open.take() {
                close(o, &mut rows, &mut seen)?;
            }
            open = Some(Open {
                line: n,
                pattern: None,
                owner: None,
                methods: None,
                catch_all: false,
            });
            continue;
        }
        if line.starts_with('[') {
            return Err(format!("line {n}: unexpected table {line}"));
        }
        let Some(o) = open.as_mut() else {
            return Err(format!("line {n}: key outside a [[route]] block: {line}"));
        };
        let (key, value) = line
            .split_once('=')
            .map(|(k, v)| (k.trim(), value_part(v.trim())))
            .ok_or_else(|| format!("line {n}: not `key = value`: {line}"))?;
        let dup = |had: bool| -> Result<(), String> {
            if had {
                Err(format!("line {n}: {key} set twice"))
            } else {
                Ok(())
            }
        };
        match key {
            "path" => {
                dup(o.pattern.is_some())?;
                o.pattern = Some(quoted(value).map_err(|e| format!("line {n}: {e}"))?);
            }
            "owner" => {
                dup(o.owner.is_some())?;
                o.owner = Some(quoted(value).map_err(|e| format!("line {n}: {e}"))?);
            }
            "methods" => {
                dup(o.methods.is_some())?;
                o.methods = Some(method_list(value).map_err(|e| format!("line {n}: {e}"))?);
            }
            "catch_all" => {
                o.catch_all = match value {
                    "true" => true,
                    "false" => false,
                    _ => return Err(format!("line {n}: catch_all is not a boolean: {value}")),
                };
            }
            _ => {
                // A multi-line value (`[` or `"""` left open) would make later lines look like keys.
                if (value.starts_with('[') && !value.ends_with(']')) || value.starts_with("\"\"\"")
                {
                    return Err(format!("line {n}: multi-line value for {key}"));
                }
            }
        }
    }
    if let Some(o) = open.take() {
        close(o, &mut rows, &mut seen)?;
    }
    Ok(rows)
}

/// What core does with one request the front forwards (see the module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The first stub in core's chain order that was recorded refusing this method on the pattern's plain (no
    /// trailing slash) probe. `gated`: the stub reads a deployment switch, so its answer depends on the deployment
    /// and [`crate::PinTable`] leaves it out. `late`: the stub runs inside handleRequestScoped with the parsed
    /// pathname, after the pre-authentication chain, so a signed-out request may meet the sign-in check first.
    /// `behind`: the handler lines a deletion of that stub would expose for this method.
    Refused {
        stub: String,
        status: u16,
        gated: bool,
        late: bool,
        behind: Vec<String>,
    },
    /// No recorded refusal; these core handler lines name the pattern for this method.
    Handler { lines: Vec<String> },
    /// No recorded refusal and no core handler line names the pattern for this method.
    Unnamed,
}

impl Answer {
    pub fn label(&self) -> &'static str {
        match self {
            Answer::Refused { gated: false, .. } => "refusal (pinnable)",
            Answer::Refused { gated: true, .. } => "refusal (switch-gated)",
            Answer::Handler { .. } => "Node handler (port first)",
            Answer::Unnamed => "named nowhere (record first)",
        }
    }
}

/// One forwarded `(method, row)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    pub method: String,
    pub pattern: String,
    pub answer: Answer,
}

/// Core's handler lines per pattern and the methods each line compares ([`crate::recheck::handler_facts`]).
#[derive(Debug, Clone, Default)]
pub struct CoreFacts {
    pub behind: BTreeMap<String, Vec<String>>,
    pub methods: BTreeMap<String, Vec<String>>,
}

impl CoreFacts {
    /// The lines behind `pattern` that count for `method`: no method read on the line, `method` read, or `GET` read
    /// for a `HEAD`.
    pub fn lines_for(&self, method: &str, pattern: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .behind
            .iter()
            .filter(|(p, _)| normalised(p) == normalised(pattern))
            .flat_map(|(_, hits)| hits.iter())
            .filter(|hit| {
                self.methods.get(*hit).is_none_or(|named| {
                    named
                        .iter()
                        .any(|m| m == method || (m == "GET" && method == "HEAD"))
                })
            })
            .cloned()
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

/// The core facts the recording itself holds: the union of every stub's `behind` and `behind_methods`. They cover the
/// refused patterns only, so a pattern no stub refuses reads as [`Answer::Unnamed`] here; use
/// [`crate::recheck::handler_facts`] over a core tree for the whole table.
pub fn recorded_facts(rec: &Recording) -> CoreFacts {
    let mut facts = CoreFacts::default();
    for s in &rec.stubs {
        for (p, hits) in &s.behind {
            let e = facts.behind.entry(p.clone()).or_default();
            e.extend(hits.iter().cloned());
            e.sort();
            e.dedup();
        }
        for (hit, ms) in &s.behind_methods {
            facts
                .methods
                .entry(hit.clone())
                .or_insert_with(|| ms.clone());
        }
    }
    facts
}

/// The patterns a gap list may need core facts for: every non-catch-all row's.
pub fn patterns(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .filter(|r| !r.catch_all)
        .map(|r| r.pattern.clone())
        .collect()
}

fn trailing_slash(path: &str) -> bool {
    path.len() > 1 && path.ends_with('/')
}

/// The first stub (chain order) recorded refusing `method` on `pattern`'s plain probe.
fn refused(rec: &Recording, facts: &CoreFacts, method: &str, pattern: &str) -> Option<Answer> {
    let want = normalised(pattern);
    rec.stubs.iter().find_map(|s| {
        if s.error.is_some() {
            return None;
        }
        let r = s.refusals.iter().find(|r| {
            r.error.is_none()
                && r.method == method
                && !trailing_slash(&r.path)
                && r.pattern.as_deref().map(normalised).as_deref() == Some(want.as_str())
        })?;
        Some(Answer::Refused {
            stub: s.file.clone(),
            status: r.status,
            gated: !s.env.is_empty() || !s.switched.is_empty(),
            late: s.pathname_arg,
            behind: facts.lines_for(method, pattern),
        })
    })
}

/// Every `(method, row)` the front does not answer, in table order then [`METHODS`] order, with what core does with
/// it. The catch-all row is skipped (it is the bundle + SPA fallback, not a route).
pub fn gaps(
    rows: &[Row],
    owns: &dyn Fn(&str, &str) -> bool,
    rec: &Recording,
    facts: &CoreFacts,
) -> Vec<Gap> {
    let mut out = Vec::new();
    for row in rows.iter().filter(|r| !r.catch_all) {
        for m in METHODS {
            if owns(m, &row.pattern) {
                continue;
            }
            let answer = refused(rec, facts, m, &row.pattern).unwrap_or_else(|| {
                let lines = facts.lines_for(m, &row.pattern);
                if lines.is_empty() {
                    Answer::Unnamed
                } else {
                    Answer::Handler { lines }
                }
            });
            out.push(Gap {
                method: m.to_string(),
                pattern: row.pattern.clone(),
                answer,
            });
        }
    }
    out
}

/// Counts per kind of answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GapTotals {
    pub gaps: usize,
    pub rows: usize,
    pub pinnable: usize,
    pub gated: usize,
    pub handler: usize,
    pub unnamed: usize,
}

pub fn totals(gaps: &[Gap]) -> GapTotals {
    let rows: BTreeSet<&str> = gaps.iter().map(|g| g.pattern.as_str()).collect();
    let mut t = GapTotals {
        gaps: gaps.len(),
        rows: rows.len(),
        ..GapTotals::default()
    };
    for g in gaps {
        match g.answer {
            Answer::Refused { gated: false, .. } => t.pinnable += 1,
            Answer::Refused { gated: true, .. } => t.gated += 1,
            Answer::Handler { .. } => t.handler += 1,
            Answer::Unnamed => t.unnamed += 1,
        }
    }
    t
}

/// Rows with at least one [`Answer::Handler`] gap, each with its methods: the Node behaviour still to port before
/// the row can lose its Node fallback.
pub fn to_port(gaps: &[Gap]) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for g in gaps {
        if matches!(g.answer, Answer::Handler { .. }) {
            out.entry(g.pattern.clone())
                .or_default()
                .push(g.method.clone());
        }
    }
    out
}

/// The gap list as Markdown: a summary line, then one table row per gap that is not [`Answer::Unnamed`] (those are
/// counted and listed compactly per row, as they are most of the table and say nothing but "record me").
pub fn report(gaps: &[Gap], front: &str) -> String {
    let t = totals(gaps);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Front: {front}. {} forwarded (method, row) pairs over {} rows: {} answered by a refusal stub (pinnable), \
         {} by a switch-gated stub, {} by a Node handler (port first), {} named nowhere (Node's fallthrough; record \
         before pinning).",
        t.gaps, t.rows, t.pinnable, t.gated, t.handler, t.unnamed
    );
    out.push('\n');
    if gaps.iter().any(|g| g.answer != Answer::Unnamed) {
        out.push_str("| Method | Pattern | Node answers | Where |\n|---|---|---|---|\n");
        for g in gaps {
            let where_ = match &g.answer {
                Answer::Refused {
                    stub,
                    status,
                    late,
                    behind,
                    ..
                } => {
                    let mut w = format!("`{stub}` {status}");
                    if *late {
                        w.push_str(", after sign-in");
                    }
                    if !behind.is_empty() {
                        let _ = write!(w, "; behind it: {}", behind.join(", "));
                    }
                    w
                }
                Answer::Handler { lines } => lines.join(", "),
                Answer::Unnamed => continue,
            };
            let _ = writeln!(
                out,
                "| {} | `{}` | {} | {} |",
                g.method,
                g.pattern,
                g.answer.label(),
                where_
            );
        }
        out.push('\n');
    }
    let mut unnamed: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for g in gaps.iter().filter(|g| g.answer == Answer::Unnamed) {
        unnamed
            .entry(g.pattern.as_str())
            .or_default()
            .push(g.method.as_str());
    }
    if !unnamed.is_empty() {
        out.push_str("Named nowhere:\n\n");
        for (p, ms) in unnamed {
            let _ = writeln!(out, "- `{p}`: {}", ms.join(", "));
        }
    }
    out
}

#[cfg(test)]
#[path = "method_gaps_tests.rs"]
mod tests;
