//! Literal request paths core names that a parameter pin would answer (council p33, the sbstndalton/noevia#2929
//! class).
//!
//! A pin key is a routes.toml pattern. A stub's `owned()` reads the concrete path, so it can refuse every path the
//! recorder probed under a pattern and still let one exact path through to a Node handler: core
//! `rust-residual-fallbacks.cjs` refuses `/api/models/qa-seg` but not `POST /api/models/pull`, and routes.toml has no
//! row of its own for `pull`, so both resolve to `/api/models/{*}`. [`crate::PinTable::early`] no longer pins
//! wildcard keys at all, but a `{name}` key has the same exposure: a probe filled with `qa-1` and a UUID says nothing
//! about `/api/x/search` if core handles that literal itself.
//!
//! This check reads every quoted `/api/…` or `/internal/…` literal in a core tree and reports the ones a pinned
//! parameter key covers that are neither a recorded probe of that key nor taken by a more specific routes.toml row
//! (the front's matcher prefers the row with more literal segments). Each hit means: with the pins on, the front
//! would answer that literal path with the stub's refusal, although core may serve it. Drop the pin (or record the
//! literal as a probe and show it is refused) before the switch goes on. No I/O: the caller passes the tree.

use crate::recheck::Tree;
use crate::{PinKey, PinTable, Recording};
use std::collections::{BTreeMap, BTreeSet};

/// One literal core path a pinned parameter key would answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shadow {
    pub key: PinKey,
    /// The literal as written in core (no query, no `${…}`).
    pub literal: String,
    /// Every `file:line` naming it, sorted.
    pub at: Vec<String>,
}

/// Prefixes of the literals worth reading: the request paths the pins can cover.
const PREFIXES: &[&str] = &["/api/", "/internal/"];

/// The quoted path literals in `text` with their 1-based lines: a `'`, `"` or `` ` `` directly followed by a
/// [`PREFIXES`] entry, then only path characters up to the same quote. Each opening quote is read on its own, so an
/// apostrophe in a comment cannot shift the pairing and hide a literal. A template with `${` or a literal with a
/// query, a space or a regex character is not a request path the front would see whole, so it is skipped.
pub fn literal_paths(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        for (i, quote) in line
            .char_indices()
            .filter(|(_, c)| matches!(*c, '\'' | '"' | '`'))
        {
            let after = line.get(i + quote.len_utf8()..).unwrap_or("");
            if !PREFIXES.iter().any(|p| after.starts_with(p)) {
                continue;
            }
            let end = after.find(|c: char| !path_char(c)).unwrap_or(after.len());
            if after.get(end..).and_then(|t| t.chars().next()) == Some(quote) {
                out.push((n + 1, after.get(..end).unwrap_or("").to_string()));
            }
        }
    }
    out
}

fn path_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.' | '~' | '%' | ':' | '@' | '!')
}

/// The number of literal segments `pattern` shares with `path` when the front's matcher (noevia-server
/// `routes::pattern_matches`) would match them: one trailing slash trimmed on each side, `{*?}` removed, and every
/// `{…}` segment (including `{*}`) standing for one non-empty segment. `None` when they do not match.
pub fn covers(pattern: &str, path: &str) -> Option<usize> {
    let pattern = pattern.replace("{*?}", "");
    let trim = |s: &str| -> String {
        if s.len() > 1 {
            s.strip_suffix('/').unwrap_or(s).to_string()
        } else {
            s.to_string()
        }
    };
    let pat = trim(&pattern);
    let p = trim(path);
    let ps: Vec<&str> = pat.split('/').collect();
    let xs: Vec<&str> = p.split('/').collect();
    if ps.len() != xs.len() {
        return None;
    }
    let mut literal = 0;
    for (a, b) in ps.iter().zip(xs.iter()) {
        if a.starts_with('{') && a.ends_with('}') {
            if b.is_empty() {
                return None;
            }
        } else if a == b {
            literal += 1;
        } else {
            return None;
        }
    }
    Some(literal)
}

/// Whether a pattern has any `{…}` segment (only those can cover a path other than their own).
fn has_param(pattern: &str) -> bool {
    pattern.contains('{')
}

/// Whether a core path is a test or fixture (its literals are probes, not handlers).
fn is_test(path: &str) -> bool {
    path.contains(".test.")
        || path.contains("/test/")
        || path.contains("/tests/")
        || path.starts_with("test/")
        || path.starts_with("tests/")
        || path.contains("/fixtures/")
}

/// Every literal path in the non-test `.cjs`/`.js`/`.mjs` files of `tree` that a parameter key of `pins` covers,
/// is not a recorded probe path of that key in `rec`, and is not taken by a more specific pattern of `routes`
/// (routes.toml's patterns; pass the recording's own patterns when the table is not at hand).
pub fn shadowed(pins: &PinTable, rec: &Recording, tree: &Tree, routes: &[String]) -> Vec<Shadow> {
    let mut probed: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for s in &rec.stubs {
        let all = s
            .refusals
            .iter()
            .chain(s.switched.iter().flat_map(|w| w.refusals.iter()));
        for r in all {
            if let Some(p) = &r.pattern {
                probed
                    .entry((r.method.clone(), p.clone()))
                    .or_default()
                    .insert(r.path.clone());
            }
        }
    }
    let mut named: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (file, text) in tree {
        let source = file.ends_with(".cjs") || file.ends_with(".js") || file.ends_with(".mjs");
        if !source || is_test(file) {
            continue;
        }
        for (line, lit) in literal_paths(text) {
            named
                .entry(lit)
                .or_default()
                .insert(format!("{file}:{line}"));
        }
    }
    let mut out = Vec::new();
    for key in pins.keys() {
        let (method, pattern, slash) = key;
        if !has_param(pattern) {
            continue;
        }
        for (lit, at) in &named {
            if (lit.len() > 1 && lit.ends_with('/')) != *slash {
                continue;
            }
            let Some(score) = covers(pattern, lit) else {
                continue;
            };
            let recorded = probed
                .get(&(method.clone(), pattern.clone()))
                .is_some_and(|s| s.contains(lit));
            let taken = routes
                .iter()
                .filter(|r| *r != pattern)
                .any(|r| covers(r, lit).is_some_and(|s| s > score));
            if recorded || taken {
                continue;
            }
            out.push(Shadow {
                key: key.clone(),
                literal: lit.clone(),
                at: at.iter().cloned().collect(),
            });
        }
    }
    out
}

/// The Markdown section for route-pins-recheck.
pub fn report(shadows: &[Shadow]) -> String {
    let mut md = String::from(
        "\n## Pins that would answer a literal path core names (council p33, #2929 class)\n\n",
    );
    if shadows.is_empty() {
        md.push_str("None: no parameter pin covers a quoted core path it was not probed with.\n");
        return md;
    }
    md.push_str(&format!(
        "{} hit(s). Each is a path the front would answer with the pinned refusal when `NOEVIA_RUST_REFUSAL_PINS=1`, \
         although core may serve it: drop the pin or record the path as a probe first.\n\n\
         | Method | Pin | Literal | Named at |\n|---|---|---|---|\n",
        shadows.len()
    ));
    for s in shadows {
        let slash = if s.key.2 { " (slash)" } else { "" };
        md.push_str(&format!(
            "| {} | `{}`{slash} | `{}` | {} |\n",
            s.key.0,
            s.key.1,
            s.literal,
            s.at.join(", ")
        ));
    }
    md
}

#[cfg(test)]
#[path = "shadowed_tests.rs"]
mod tests;
