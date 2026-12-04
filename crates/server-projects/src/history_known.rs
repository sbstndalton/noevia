//! Bounds on the **known** chat-history fields (sbstndalton/noevia-rs#763, the follow-up to B5a in
//! [`crate::history_bounds`], plan section 4).
//!
//! B5a bounded only the keys the app does not write. The keys it does write (`content`,
//! `reasoning`, `toolCalls`, ...) stayed unbounded, so a client could still store up to the 32 MiB
//! save limit through them, and a reply the server appends ([`crate::transcript::append_if_last`])
//! could grow a chat past even that. Each known key now has a cap, and the whole chat has one.
//! They are applied in [`crate::history_bounds::bound`], on every write, after the sanitiser.
//!
//! ## The caps, and why they are where they are
//!
//! A cap is a [`Shape`]: the longest string anywhere inside the value (UTF-16 units, as the client
//! counts), the longest array, the most keys in one object, how deep containers may nest (the
//! field's own value is level 0), and the value's serialised size in bytes.
//!
//! | key | string | array | keys | depth | bytes | what the app writes |
//! |---|---|---|---|---|---|---|
//! | `content` | 2 Mi | 1,024 | 64 | 8 | 8 MiB | a string; a reply cannot outgrow the model's context (a 256k-token window is about 1 Mi units), and a pasted question must fit the same window |
//! | `reasoning` | 1 Mi | 1,024 | 64 | 8 | 4 MiB | a string, also bounded by the context window |
//! | `toolCalls` | 256 Ki | 512 | 32 | 8 | 8 MiB | `{name, args, result, status, target, targetKind, applied}`; a result is cut to 4,000 units by the server and the web (`TOOL_RESULT_LIMIT`), `args` is the call's JSON and for a file write holds the file; the stream allows 32 calls a round, real answers make about 25 |
//! | `routingDecision`, `routeFallbacks` | 4 Ki | 64 | 64 | 6 | 64 KiB | a target, a reason and at most 8 fallbacks |
//! | `sources` | 4 Ki | 64 | 32 | 4 | 64 KiB | the sanitiser already keeps 12, with 200-unit snippets |
//! | every other known key (`role`, `model`, `senderLabel`, `routeTarget`, `reasoningMs`, `stats`, `coworkTask`, `skill`, `paused`, `failure`, `failureAction`, `interrupted`, `stopped`, `answer`, `branch`, `savedAt`, `truncated`) | 4 Ki | 64 | 64 | 4 | 16 KiB | a word, a number, a flag or a small object (`stats` is five numbers, `coworkTask` three ids, `paused` at most 8 tool names, `failure` at most 1,000 units after the sanitiser) |
//! | `answers`, `branches`, `tail` | – | – | – | – | – | structure, not a value: the sanitiser keeps 10 alternatives and 16 levels, every item inside passes these same caps, and all of it counts towards the chat total |
//!
//! **The whole chat: [`CHAT_MAX_BYTES`] (30 MiB)** of compact JSON, the form the client sends. No
//! production chat was read to size it (it is the owner's data): it was sized from synthetic chats
//! shaped as the app writes them. The longest real-shaped one in the tests, 600 entries with 25 tool
//! calls on every answer, each with a 3,000-unit result, reasoning and stats, is about 25 MiB and is
//! stored unchanged. A chat whose every one of 7,500 tool results is at the 4,000-unit limit is about
//! 31 MiB, so it is within 1 MiB of the 32 MiB save limit, past which the client cannot save it at all.
//!
//! ## What happens past a cap: cut, as B5a does, never a refusal
//!
//! The save still answers 200 with what it stored, as for an unknown key.
//!
//! - A key over its shape is cut to fit: a string to its unit cap, an array to its first items, an
//!   object to its first keys, containers past the depth removed. Still over its bytes, a string is
//!   cut further and an array loses items from its end; an object is dropped as a whole.
//! - A chat over the total keeps its newest entries, as the 5,000-entry cap ([`crate::transcript::HISTORY_CAP`])
//!   already does: the oldest turns are the ones that go.
//!
//! **A chat already on disk is grandfathered**, as B5a grandfathers unknown keys. A known value over
//! its cap that the transcript already holds, byte for byte, is kept (counted as a multiset, so one
//! stored copy covers one value in the save). A chat already over the total may keep its stored size:
//! sending it back keeps every entry, and a new turn on it rolls the oldest off rather than growing it.
//! Reads are never bounded.
//!
//! Privacy: only counts are reported (see [`crate::history_bounds::Report`]); no key, value or size
//! of one entry is logged.

use js_json::wtf16;
use js_json::JValue;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

const KIB: usize = 1024;
const MIB: usize = 1024 * 1024;

/// The most a known key may hold (see the module).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    /// The longest string anywhere inside, object keys included, in UTF-16 units.
    pub string_units: usize,
    /// The longest array anywhere inside.
    pub items: usize,
    /// The most keys in one object anywhere inside.
    pub keys: usize,
    /// Containers nest at most this deep; the value itself is level 0.
    pub depth: usize,
    /// The serialised value, in bytes.
    pub bytes: usize,
}

/// `content`.
pub const CONTENT: Shape = Shape {
    string_units: 2 * MIB,
    items: 1024,
    keys: 64,
    depth: 8,
    bytes: 8 * MIB,
};
/// `reasoning`.
pub const REASONING: Shape = Shape {
    string_units: MIB,
    items: 1024,
    keys: 64,
    depth: 8,
    bytes: 4 * MIB,
};
/// `toolCalls`.
pub const TOOL_CALLS: Shape = Shape {
    string_units: 256 * KIB,
    items: 512,
    keys: 32,
    depth: 8,
    bytes: 8 * MIB,
};
/// `routingDecision` and `routeFallbacks`.
pub const ROUTING: Shape = Shape {
    string_units: 4 * KIB,
    items: 64,
    keys: 64,
    depth: 6,
    bytes: 64 * KIB,
};
/// `sources`.
pub const SOURCES: Shape = Shape {
    string_units: 4 * KIB,
    items: 64,
    keys: 32,
    depth: 4,
    bytes: 64 * KIB,
};
/// Every other known key that holds a value.
pub const SMALL: Shape = Shape {
    string_units: 4 * KIB,
    items: 64,
    keys: 64,
    depth: 4,
    bytes: 16 * KIB,
};
/// The whole chat, compact JSON.
pub const CHAT_MAX_BYTES: usize = 30 * MIB;

/// The cap of a known key; `None` for the alternatives (`answers`, `branches`, `tail`), which are
/// walked item by item instead.
pub fn shape_of(key: &str) -> Option<Shape> {
    match key {
        "answers" | "branches" | "tail" => None,
        "content" => Some(CONTENT),
        "reasoning" => Some(REASONING),
        "toolCalls" => Some(TOOL_CALLS),
        "routingDecision" | "routeFallbacks" => Some(ROUTING),
        "sources" => Some(SOURCES),
        _ => Some(SMALL),
    }
}

/// An upper bound on `v`'s serialised size, without serialising it: a UTF-16 unit is at most six
/// bytes (`\uXXXX`), a number at most 25.
fn upper(v: &JValue) -> usize {
    match v {
        JValue::Str(s) => wtf16::len(s).saturating_mul(6).saturating_add(2),
        JValue::Arr(items) => items
            .iter()
            .fold(2usize, |n, x| n.saturating_add(upper(x)).saturating_add(1)),
        JValue::Obj(fields) => fields.iter().fold(2usize, |n, (k, x)| {
            n.saturating_add(wtf16::len(k).saturating_mul(6))
                .saturating_add(4)
                .saturating_add(upper(x))
        }),
        _ => 25,
    }
}

/// `v` serialised, in bytes.
fn size(v: &JValue) -> usize {
    wtf16::stringify(v).map_or(0, |t| t.len())
}

fn is_container(v: &JValue) -> bool {
    matches!(v, JValue::Arr(_) | JValue::Obj(_))
}

/// Whether `v`, at `depth`, is within `s` apart from its bytes.
fn within(v: &JValue, s: &Shape, depth: usize) -> bool {
    match v {
        JValue::Str(x) => wtf16::len(x) <= s.string_units,
        JValue::Arr(items) => {
            depth < s.depth
                && items.len() <= s.items
                && items.iter().all(|x| within(x, s, depth + 1))
        }
        JValue::Obj(fields) => {
            depth < s.depth
                && fields.len() <= s.keys
                && fields
                    .iter()
                    .all(|(k, x)| wtf16::len(k) <= s.string_units && within(x, s, depth + 1))
        }
        _ => true,
    }
}

/// Whether `v` is within `s`, its bytes included (serialised only when the cheap bound says it may
/// not be).
pub fn fits(v: &JValue, s: &Shape) -> bool {
    within(v, s, 0) && (upper(v) <= s.bytes || size(v) <= s.bytes)
}

/// Cuts `v`, at `depth`, to `s` apart from its bytes.
fn cut(v: &mut JValue, s: &Shape, depth: usize) {
    match v {
        JValue::Str(x) => {
            if wtf16::len(x) > s.string_units {
                *x = wtf16::slice(x, s.string_units);
            }
        }
        JValue::Arr(items) => {
            items.truncate(s.items);
            if depth + 1 >= s.depth {
                items.retain(|x| !is_container(x));
            }
            for x in items.iter_mut() {
                cut(x, s, depth + 1);
            }
        }
        JValue::Obj(fields) => {
            fields.retain(|(k, _)| wtf16::len(k) <= s.string_units);
            fields.truncate(s.keys);
            if depth + 1 >= s.depth {
                fields.retain(|(_, x)| !is_container(x));
            }
            for (_, x) in fields.iter_mut() {
                cut(x, s, depth + 1);
            }
        }
        _ => {}
    }
}

/// Brings an already shape-cut `v` within `s.bytes`; `false` when it has to go as a whole.
fn cut_bytes(v: &mut JValue, s: &Shape) -> bool {
    let mut n = size(v);
    if n <= s.bytes {
        return true;
    }
    match v {
        JValue::Str(x) => {
            let mut units = wtf16::len(x);
            while n > s.bytes && units > 0 {
                // Proportionally shorter, and always at least one unit shorter.
                let want = (units as u128 * s.bytes as u128 / n.max(1) as u128) as usize;
                units = want.min(units - 1);
                *x = wtf16::slice(x, units);
                n = x_size(x);
            }
            true
        }
        JValue::Arr(items) => {
            let sizes: Vec<usize> = items.iter().map(size).collect();
            let mut total = list_size(&sizes);
            while total > s.bytes && !items.is_empty() {
                items.pop();
                total = list_size(sizes.get(..items.len()).unwrap_or(&[]));
            }
            true
        }
        _ => false,
    }
}

fn x_size(s: &str) -> usize {
    wtf16::stringify(&JValue::Str(s.to_owned())).map_or(0, |t| t.len())
}

/// The size of a compact JSON array whose items serialise to `sizes`.
pub(crate) fn list_size(sizes: &[usize]) -> usize {
    sizes
        .iter()
        .fold(2usize, |n, s| n.saturating_add(*s))
        .saturating_add(sizes.len().saturating_sub(1))
}

fn digest(key: &str, text: &str) -> Vec<u8> {
    let mut h = Sha256::new();
    h.update(key.as_bytes());
    h.update([0u8]);
    h.update(text.as_bytes());
    h.finalize().to_vec()
}

/// What the known-field caps did, counts only.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct KnownReport {
    /// Known values cut to their cap.
    pub cut: usize,
    /// Known values dropped as a whole (an object still over its bytes once cut).
    pub dropped: usize,
    /// Known values over their cap kept because the transcript already held them.
    pub grandfathered: usize,
    /// Oldest entries dropped to bring the chat within [`CHAT_MAX_BYTES`].
    pub entries_dropped: usize,
    /// Their size.
    pub entries_dropped_bytes: usize,
}

/// The known-field caps for one save; `existing` is the transcript on disk now.
pub(crate) struct Known<'a> {
    existing: Option<&'a [JValue]>,
    /// Stored known values over their cap, per (key, value). Built on first need.
    over: Option<HashMap<Vec<u8>, usize>>,
    pub report: KnownReport,
}

impl<'a> Known<'a> {
    pub fn new(existing: Option<&'a [JValue]>) -> Self {
        Known {
            existing,
            over: None,
            report: KnownReport::default(),
        }
    }

    /// One known key of an item: as given when within its cap or stored before, else cut; `None`
    /// when it has to go.
    pub fn field(&mut self, key: &str, mut value: JValue) -> Option<JValue> {
        let Some(shape) = shape_of(key) else {
            return Some(value);
        };
        if fits(&value, &shape) {
            return Some(value);
        }
        if self.take(key, &value) {
            self.report.grandfathered += 1;
            return Some(value);
        }
        cut(&mut value, &shape, 0);
        if cut_bytes(&mut value, &shape) {
            self.report.cut += 1;
            Some(value)
        } else {
            self.report.dropped += 1;
            None
        }
    }

    /// Spends one stored occurrence of this over-cap value, if one is left.
    fn take(&mut self, key: &str, value: &JValue) -> bool {
        let Some(history) = self.existing else {
            return false;
        };
        let over = self.over.get_or_insert_with(|| {
            let mut out = HashMap::new();
            for entry in history {
                collect(entry, 0, &mut out);
            }
            out
        });
        let text = wtf16::stringify(value).unwrap_or_default();
        match over.get_mut(&digest(key, &text)) {
            Some(n) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => false,
        }
    }

    /// Keeps the newest entries of `history` that fit the chat total (see the module).
    pub fn cap_chat(&mut self, history: &mut Vec<JValue>) {
        if list_size(&history.iter().map(upper).collect::<Vec<_>>()) <= CHAT_MAX_BYTES {
            return;
        }
        let sizes: Vec<usize> = history.iter().map(size).collect();
        let total = list_size(&sizes);
        if total <= CHAT_MAX_BYTES {
            return;
        }
        let allowed = match self.existing {
            Some(old) => CHAT_MAX_BYTES.max(list_size(&old.iter().map(size).collect::<Vec<_>>())),
            None => CHAT_MAX_BYTES,
        };
        if total <= allowed {
            return;
        }
        // Newest first, while the kept entries (with their commas) still fit.
        let mut from = history.len();
        let mut kept = 2usize;
        while let Some(prev) = from.checked_sub(1) {
            let comma = usize::from(from != history.len());
            let add = sizes.get(prev).copied().unwrap_or(0).saturating_add(comma);
            if kept.saturating_add(add) > allowed {
                break;
            }
            kept += add;
            from = prev;
        }
        history.drain(..from);
        self.report.entries_dropped += from;
        self.report.entries_dropped_bytes = total.saturating_sub(kept);
    }
}

/// Every known value over its cap in `v` and in the alternatives inside it, hashed.
fn collect(v: &JValue, depth: usize, out: &mut HashMap<Vec<u8>, usize>) {
    let JValue::Obj(fields) = v else { return };
    for (key, value) in fields {
        if !crate::history_bounds::is_known(key) {
            continue;
        }
        if let Some(shape) = shape_of(key) {
            if !fits(value, &shape) {
                *out.entry(digest(key, &wtf16::stringify(value).unwrap_or_default()))
                    .or_insert(0) += 1;
            }
        }
    }
    if depth >= 64 {
        return;
    }
    for list in ["answers", "branches", "tail"] {
        if let JValue::Arr(items) = v.get(list) {
            for item in items {
                collect(item, depth + 1, out);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn s(text: &str) -> JValue {
        JValue::Str(text.to_owned())
    }

    #[test]
    fn a_value_within_its_cap_is_kept_as_given() {
        let mut k = Known::new(None);
        let calls = wtf16::parse(
            r#"[{"name":"read_project_file","args":"{\"file\":\"a.md\"}","result":"ok","status":"done"}]"#,
        )
        .unwrap();
        assert_eq!(k.field("toolCalls", calls.clone()), Some(calls));
        assert_eq!(k.field("content", s("hi")), Some(s("hi")));
        assert_eq!(k.report, KnownReport::default());
    }

    #[test]
    fn every_string_cap_at_its_limit_stays_and_one_over_is_cut() {
        for (key, shape) in [
            ("content", CONTENT),
            ("reasoning", REASONING),
            ("model", SMALL),
            ("failureAction", SMALL),
        ] {
            let mut k = Known::new(None);
            let at = s(&"x".repeat(shape.string_units));
            assert_eq!(k.field(key, at.clone()), Some(at), "{key}");
            let over = s(&"x".repeat(shape.string_units + 1));
            let got = k.field(key, over).unwrap();
            assert_eq!(
                got.as_str().map(wtf16::len),
                Some(shape.string_units),
                "{key}"
            );
            assert_eq!(k.report.cut, 1, "{key}");
        }
    }

    #[test]
    fn tool_calls_keep_their_first_512_and_long_args_are_cut() {
        let call = r#"{"name":"t","args":"{}","result":"r","status":"done"}"#;
        let list = |n: usize| wtf16::parse(&format!("[{}]", vec![call; n].join(","))).unwrap();
        let mut k = Known::new(None);
        assert_eq!(k.field("toolCalls", list(512)), Some(list(512)));
        assert_eq!(k.field("toolCalls", list(513)), Some(list(512)));
        let big = "a".repeat(TOOL_CALLS.string_units + 10);
        let one = wtf16::parse(&format!(r#"[{{"name":"write","args":"{big}"}}]"#)).unwrap();
        let got = k.field("toolCalls", one).unwrap();
        let JValue::Arr(items) = got else { panic!() };
        assert_eq!(
            items[0].get("args").as_str().map(wtf16::len),
            Some(TOOL_CALLS.string_units)
        );
        assert_eq!(k.report.cut, 2);
    }

    #[test]
    fn tool_calls_over_their_bytes_lose_calls_from_the_end() {
        // 64 calls of 200 Ki units each: every string within the cap, 12.5 MiB in all.
        let r = "r".repeat(200 * 1024);
        let call = format!(r#"{{"name":"t","result":"{r}"}}"#);
        let list = wtf16::parse(&format!("[{}]", vec![call; 64].join(","))).unwrap();
        let mut k = Known::new(None);
        let got = k.field("toolCalls", list).unwrap();
        assert!(size(&got) <= TOOL_CALLS.bytes);
        let JValue::Arr(items) = &got else { panic!() };
        assert_eq!(items.len(), TOOL_CALLS.bytes / (200 * 1024 + 24));
    }

    #[test]
    fn small_objects_nest_four_deep_and_an_oversize_one_is_dropped() {
        let mut k = Known::new(None);
        let ok = wtf16::parse(r#"{"a":{"b":{"c":{"d":1}}}}"#).unwrap();
        assert_eq!(k.field("stats", ok.clone()), Some(ok));
        let deep = wtf16::parse(r#"{"a":{"b":{"c":{"d":{"e":1}},"x":2}}}"#).unwrap();
        assert_eq!(
            wtf16::stringify(&k.field("stats", deep).unwrap()).unwrap(),
            r#"{"a":{"b":{"c":{},"x":2}}}"#
        );
        // 64 keys of 1,000 units: within the shape, over 16 KiB: an object goes as a whole.
        let fat = (0..64)
            .map(|i| format!(r#""k{i}":"{}""#, "z".repeat(1000)))
            .collect::<Vec<_>>()
            .join(",");
        let fat = wtf16::parse(&format!("{{{fat}}}")).unwrap();
        assert_eq!(k.field("coworkTask", fat), None);
        assert_eq!(k.report.dropped, 1);
        // A string escaped to six bytes a unit is cut on its bytes.
        let ctl = s(&"\u{1}".repeat(4000));
        let got = k.field("failure", ctl).unwrap();
        assert!(size(&got) <= SMALL.bytes);
        assert!(got.as_str().map(wtf16::len).unwrap() > 2000);
    }

    #[test]
    fn a_cut_value_is_not_cut_again() {
        let mut k = Known::new(None);
        let once = k
            .field("reasoning", s(&"\u{1}é".repeat(REASONING.string_units)))
            .unwrap();
        let mut again = Known::new(None);
        assert_eq!(again.field("reasoning", once.clone()), Some(once));
        assert_eq!(again.report, KnownReport::default());
    }

    #[test]
    fn a_stored_over_cap_value_is_kept_once() {
        let big = s(&"x".repeat(CONTENT.string_units + 5));
        let stored = vec![JValue::obj([("role", s("user")), ("content", big.clone())])];
        let mut k = Known::new(Some(&stored));
        assert_eq!(k.field("content", big.clone()), Some(big.clone()));
        // The same value a second time in the save is not covered.
        let second = k.field("content", big).unwrap();
        assert_eq!(second.as_str().map(wtf16::len), Some(CONTENT.string_units));
        assert_eq!(k.report.grandfathered, 1);
        assert_eq!(k.report.cut, 1);
    }

    #[test]
    fn the_chat_total_keeps_the_newest_entries() {
        let entry = |i: usize| {
            JValue::obj([
                ("role", s("user")),
                ("content", s(&format!("{i:02}{}", "c".repeat(MIB)))),
            ])
        };
        let mut h: Vec<JValue> = (0..40).map(entry).collect();
        let mut k = Known::new(None);
        k.cap_chat(&mut h);
        assert!(size(&JValue::Arr(h.clone())) <= CHAT_MAX_BYTES);
        assert_eq!(h.len() + k.report.entries_dropped, 40);
        assert!(h.len() >= 29);
        assert!(h[h.len() - 1]
            .get("content")
            .as_str()
            .unwrap()
            .starts_with("39"));
        // An over-total chat already on disk keeps its size: sent back, nothing goes.
        let stored: Vec<JValue> = (0..40).map(entry).collect();
        let mut same = stored.clone();
        let mut k = Known::new(Some(&stored));
        k.cap_chat(&mut same);
        assert_eq!(same, stored);
        // One more turn on it rolls the oldest off instead of growing it.
        same.push(entry(40));
        k.cap_chat(&mut same);
        assert_eq!(same.len(), 40);
        assert!(same[0].get("content").as_str().unwrap().starts_with("01"));
    }
}
