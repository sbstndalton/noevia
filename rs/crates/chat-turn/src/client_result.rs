//! `server/tool-result-client.cjs` (#3494): the client's copy of a tool result.
//!
//! The client was sent only the first 300 characters of each tool result (about 200 after the compaction note), so a
//! reply that cites a web search could not be checked against what the search returned. The client now gets up to
//! [`PER_RESULT`] units of each result (the client's own limit), with a total per reply of [`PER_TURN`] so a long tool
//! loop cannot grow the stream or the saved chat without bound. Once that total is spent, each further result keeps
//! [`FLOOR`]. The model's own copy is unchanged (`reduce_tool_result` with the tool result cap).
//!
//! Lengths and cuts count UTF-16 code units as `String.prototype.length` and `slice` do, and a cut never leaves half
//! of a surrogate pair.
//!
//! noevia-rs#976: a result that is JSON (as the tool sent it, or after `reduce_tool_result`'s one-line note) is never cut
//! mid-JSON. Over its allowance it is compacted ([`fit`]): long strings shortened, then whole entries dropped from the end
//! of its longest lists, then whole fields other than a link or a title, until the JSON fits. The client parses it (a web
//! search's pages for the Sources row), and the one limit it is held to is the allowance [`ClientResults::take`] gives.

use js_json::{wtf16, JValue};

/// `TOOL_RESULT_CLIENT_CHARS`.
pub const PER_RESULT: usize = 4000;
/// `TOOL_RESULT_CLIENT_TURN_CHARS`.
pub const PER_TURN: usize = 16000;
/// `TOOL_RESULT_CLIENT_FLOOR`.
pub const FLOOR: usize = 300;

/// `headUnits(text, max)`: the first `max` UTF-16 units of `text`, never ending on half of a surrogate pair.
#[must_use]
pub fn head_units(text: &str, max: usize) -> String {
    if wtf16::len(text) <= max {
        return text.to_owned();
    }
    // `slice` keeps the high surrogate of a pair it cuts in half, as JS does; that one goes too.
    let mut out = wtf16::slice(text, max);
    if out
        .chars()
        .next_back()
        .and_then(wtf16::lone_unit)
        .is_some_and(|u| (0xD800..=0xDBFF).contains(&u))
    {
        out.pop();
    }
    out
}

/// A string longer than this is shortened first (about a snippet; a link or a title is shorter).
const SHORT_UNITS: usize = 300;
/// Fields kept to the last, so the entries that stay still say where they came from.
const KEEP: [&str; 6] = ["url", "link", "href", "title", "name", "query"];

/// The client's copy of `text` in at most `max` UTF-16 units: `text` itself when it fits; JSON (alone, or after a
/// one-line `[...]` note) compacted to JSON that fits, the note kept when it takes at most half the allowance; anything else
/// [`head_units`].
#[must_use]
pub fn fit(text: &str, max: usize) -> String {
    if wtf16::len(text) <= max {
        return text.to_owned();
    }
    fit_json(text, max).unwrap_or_else(|| head_units(text, max))
}

fn fit_json(text: &str, max: usize) -> Option<String> {
    let (note, body) = match parse_container(text) {
        Some(v) => (None, v),
        None => {
            let (first, rest) = text.split_once('\n')?;
            if !(first.starts_with('[') && first.ends_with(']')) {
                return None;
            }
            (Some(first), parse_container(rest)?)
        }
    };
    // The note is kept when it takes at most half the allowance; the JSON gets the rest.
    let note = note.filter(|n| 2 * (wtf16::len(n) + 1) <= max);
    let room = note.map_or(max, |n| max - wtf16::len(n) - 1);
    let json = compact(body, room)?;
    Some(match note {
        Some(n) => format!("{n}\n{json}"),
        None => json,
    })
}

fn parse_container(text: &str) -> Option<JValue> {
    wtf16::parse(text.trim())
        .ok()
        .filter(|v| matches!(v, JValue::Obj(_) | JValue::Arr(_)))
}

fn units(v: &JValue) -> Option<usize> {
    wtf16::stringify(v).map(|s| wtf16::len(&s))
}

/// `value` as JSON in at most `max` units, made smaller step by step; `None` only when it cannot be written.
fn compact(mut value: JValue, max: usize) -> Option<String> {
    shorten(&mut value);
    // Whole entries from the end of the longest list down to one each, then whole fields (not a link or a title),
    // then the last entries, then nothing.
    while units(&value)? > max && drop_entries(&mut value, max, 1)? {}
    while units(&value)? > max && drop_field(&mut value) {}
    while units(&value)? > max && drop_entries(&mut value, max, 0)? {}
    if units(&value)? > max {
        value = match value {
            JValue::Arr(_) => JValue::Arr(Vec::new()),
            _ => JValue::Obj(Vec::new()),
        };
    }
    wtf16::stringify(&value)
}

/// Every string longer than [`SHORT_UNITS`] cut to it, with an ellipsis.
fn shorten(v: &mut JValue) {
    match v {
        JValue::Str(s) if wtf16::len(s) > SHORT_UNITS => {
            let mut short = head_units(s, SHORT_UNITS - 1);
            short.push('\u{2026}');
            *s = short;
        }
        JValue::Arr(items) => items.iter_mut().for_each(shorten),
        JValue::Obj(fields) => fields.iter_mut().for_each(|(_, f)| shorten(f)),
        _ => {}
    }
}

/// The path (indices into arrays and objects) and the written length of every list longer than `keep`.
fn lists(v: &JValue, keep: usize, path: &mut Vec<usize>, out: &mut Vec<(Vec<usize>, usize)>) {
    let children: Vec<&JValue> = match v {
        JValue::Arr(items) => {
            if items.len() > keep {
                if let Some(n) = units(v) {
                    out.push((path.clone(), n));
                }
            }
            items.iter().collect()
        }
        JValue::Obj(fields) => fields.iter().map(|(_, f)| f).collect(),
        _ => return,
    };
    for (i, c) in children.into_iter().enumerate() {
        path.push(i);
        lists(c, keep, path, out);
        path.pop();
    }
}

fn at<'v>(v: &'v mut JValue, path: &[usize]) -> Option<&'v mut JValue> {
    let Some((first, rest)) = path.split_first() else {
        return Some(v);
    };
    let child = match v {
        JValue::Arr(items) => items.get_mut(*first)?,
        JValue::Obj(fields) => &mut fields.get_mut(*first)?.1,
        _ => return None,
    };
    at(child, rest)
}

/// Drops entries from the end of the longest list (keeping `keep`) until the whole fits `max` or that list is down to
/// `keep`. `Some(false)`: no list has more than `keep` entries.
fn drop_entries(value: &mut JValue, max: usize, keep: usize) -> Option<bool> {
    let mut found = Vec::new();
    lists(value, keep, &mut Vec::new(), &mut found);
    let Some((path, _)) = found.into_iter().max_by_key(|(_, n)| *n) else {
        return Some(false);
    };
    let mut over = units(value)?.saturating_sub(max);
    let Some(JValue::Arr(items)) = at(value, &path) else {
        return Some(false);
    };
    while items.len() > keep && over > 0 {
        let last = items.pop()?;
        // The entry and the comma before it (or, for the last one left, none).
        over = over.saturating_sub(units(&last)? + usize::from(!items.is_empty()));
    }
    Some(true)
}

/// Drops the longest field holding no list or object that is not one of [`KEEP`] (anywhere in `value`). False when
/// there is none.
fn drop_field(value: &mut JValue) -> bool {
    fn longest(v: &JValue, path: &mut Vec<usize>, best: &mut Option<(Vec<usize>, usize)>) {
        match v {
            JValue::Arr(items) => {
                for (i, c) in items.iter().enumerate() {
                    path.push(i);
                    longest(c, path, best);
                    path.pop();
                }
            }
            JValue::Obj(fields) => {
                for (i, (k, f)) in fields.iter().enumerate() {
                    path.push(i);
                    if !KEEP.contains(&k.as_str()) && !matches!(f, JValue::Arr(_) | JValue::Obj(_))
                    {
                        let n = units(f).unwrap_or(0) + wtf16::len(k);
                        if best.as_ref().is_none_or(|(_, b)| n > *b) {
                            *best = Some((path.clone(), n));
                        }
                    }
                    longest(f, path, best);
                    path.pop();
                }
            }
            _ => {}
        }
    }
    let mut best = None;
    longest(value, &mut Vec::new(), &mut best);
    let Some((mut path, _)) = best else {
        return false;
    };
    let Some(field) = path.pop() else {
        return false;
    };
    match at(value, &path) {
        Some(JValue::Obj(fields)) if field < fields.len() => {
            fields.remove(field);
            true
        }
        _ => false,
    }
}

/// One reply's budget (`createClientResultBudget`): gives the client's text for each tool result in turn.
#[derive(Debug, Clone)]
pub struct ClientResults {
    per_result: usize,
    floor: usize,
    left: usize,
}

impl Default for ClientResults {
    fn default() -> Self {
        Self::new(PER_RESULT, PER_TURN, FLOOR)
    }
}

impl ClientResults {
    #[must_use]
    pub fn new(per_result: usize, per_turn: usize, floor: usize) -> Self {
        Self {
            per_result,
            floor,
            left: per_turn,
        }
    }

    /// The client's text for one tool result, charged to the reply's total.
    pub fn take(&mut self, result: &str) -> String {
        let out = fit(result, self.floor.max(self.per_result.min(self.left)));
        self.left = self.left.saturating_sub(wtf16::len(&out));
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_never_splits_a_pair() {
        assert_eq!(head_units("ab\u{1F600}", 3), "ab");
        assert_eq!(head_units("ab\u{1F600}", 4), "ab\u{1F600}");
        assert_eq!(head_units("short", 3), "sho");
        assert_eq!(head_units("short", 9), "short");
    }

    #[test]
    fn the_reply_budget_is_spent_then_the_floor_applies() {
        let big = "a".repeat(10000);
        let mut take = ClientResults::default();
        let lens: Vec<usize> = (0..5).map(|_| take.take(&big).len()).collect();
        assert_eq!(lens, [4000, 4000, 4000, 4000, 300]);
        let mut part = ClientResults::new(4000, 5000, 300);
        assert_eq!(part.take(&big).len(), 4000);
        assert_eq!(part.take(&big).len(), 1000, "what is left of the total");
        assert_eq!(part.take(&big).len(), 300, "the floor");
    }

    /// A synthetic web search result, `n` pages of `snippet` units each.
    fn search(n: usize, snippet: usize) -> String {
        let results: Vec<String> = (0..n)
            .map(|i| {
                format!(
                    r#"{{"title":"QA page {i}","url":"https://qa.example/{i}","content":"{}","score":0.5,"raw_content":null}}"#,
                    "x".repeat(snippet)
                )
            })
            .collect();
        format!(
            r#"{{"query":"qa synthetic","answer":"{}","results":[{}],"response_time":1.2}}"#,
            "y".repeat(snippet),
            results.join(",")
        )
    }

    #[test]
    fn json_over_the_allowance_stays_json_within_it() {
        for (n, snippet) in [(12, 1200), (40, 250), (3, 9000), (1, 20000)] {
            let raw = search(n, snippet);
            assert!(wtf16::len(&raw) > PER_RESULT);
            let out = ClientResults::default().take(&raw);
            assert!(
                wtf16::len(&out) <= PER_RESULT,
                "{n}x{snippet}: {}",
                out.len()
            );
            let v = wtf16::parse(&out).expect("valid JSON");
            assert_eq!(v.get("query").as_str(), Some("qa synthetic"));
            let JValue::Arr(pages) = v.get("results") else {
                panic!("results kept: {out}")
            };
            assert!(!pages.is_empty(), "{n}x{snippet}");
            for (i, p) in pages.iter().enumerate() {
                assert_eq!(
                    p.get("url").as_str(),
                    Some(format!("https://qa.example/{i}").as_str())
                );
            }
        }
    }

    #[test]
    fn a_reduced_note_is_kept_when_there_is_room_and_never_breaks_the_json() {
        let raw = format!("[compacted: empty fields removed and long values shortened; 14981 → 5218 characters.]\n{}", search(12, 400));
        let out = fit(&raw, PER_RESULT);
        assert!(wtf16::len(&out) <= PER_RESULT);
        let (note, json) = out.split_once('\n').expect("note kept");
        assert!(note.starts_with("[compacted:"));
        assert!(wtf16::parse(json).is_ok(), "{json}");
        // The floor: still JSON after the note; with no room for the note, JSON alone.
        let small = fit(&raw, FLOOR);
        assert!(wtf16::len(&small) <= FLOOR);
        let (_, json) = small.split_once("\n").expect("note kept");
        assert!(wtf16::parse(json).is_ok(), "{small}");
        let tiny = fit(&raw, 150);
        assert!(wtf16::len(&tiny) <= 150);
        assert!(wtf16::parse(&tiny).is_ok(), "{tiny}");
    }

    #[test]
    fn text_that_is_not_json_is_cut_as_before() {
        let text = format!("plain {}", "z".repeat(5000));
        assert_eq!(fit(&text, PER_RESULT), head_units(&text, PER_RESULT));
        let broken = format!("{{\"a\":\"{}", "z".repeat(5000));
        assert_eq!(fit(&broken, PER_RESULT), head_units(&broken, PER_RESULT));
    }
}
