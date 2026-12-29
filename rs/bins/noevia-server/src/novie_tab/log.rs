//! Her live log on Novie's page (`GET /api/novie-tab/log`, Section 17): one line for each heartbeat, chat, helper and job.
//!
//! The door reads the lines and leaves out what doesn't belong to them; this module checks the closed shape once more
//! and writes the answer from the checked types, so that nothing else can reach a browser. Private time has a beginning
//! and a length and nothing more: a line that says more about it is refused, never passed on. No line, no count and no
//! id is stored or logged here, and nothing with her words in it implements `Debug`.

use super::door::{self, Ask, Event, Id, Pass, Refusal, Time};
use super::things::PlainLine;
use super::{bad_request, need, ok, place, Reply, Settings};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;

/// The door gives at most this many lines a page.
pub const MOST_ENTRIES: usize = 100;
/// The longest a line can say it took, as the door has it.
const LONGEST: u64 = 10_000_000;
/// A whole number that a page can hold exactly.
const EXACT: u64 = 1 << 53;

/// Rises with every line that begins, changes or ends. 0 before anything.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u64")]
pub struct Change(u64);

impl TryFrom<u64> for Change {
    type Error = &'static str;
    fn try_from(v: u64) -> Result<Self, Self::Error> {
        (v < EXACT)
            .then_some(Change(v))
            .ok_or("not a change number")
    }
}

/// `e_` and 10 of `a-z0-9`: the same while it runs and after.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct EntryId(String);

impl TryFrom<String> for EntryId {
    type Error = &'static str;
    fn try_from(v: String) -> Result<Self, Self::Error> {
        let good = v.strip_prefix("e_").is_some_and(|rest| {
            rest.len() == 10
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        });
        good.then_some(EntryId(v)).ok_or("not an entry")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Doing {
    Heartbeat,
    Chat,
    Helper,
    Job,
    Private,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Done,
    Stopped,
    Failed,
}

/// How long it took, in seconds.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(try_from = "u64")]
pub struct Seconds(u64);

impl TryFrom<u64> for Seconds {
    type Error = &'static str;
    fn try_from(v: u64) -> Result<Self, Self::Error> {
        (v < LONGEST).then_some(Seconds(v)).ok_or("not a length")
    }
}

/// How many run now, by kind.
#[derive(Clone, Copy, Serialize)]
pub struct Running {
    pub heartbeat: u16,
    pub chat: u16,
    pub helper: u16,
    pub job: u16,
    pub private: u16,
}

#[derive(Clone, Serialize)]
struct Entry {
    entry: EntryId,
    kind: Doing,
    at: Time,
    #[serde(skip_serializing_if = "Option::is_none")]
    seconds: Option<Seconds>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end: Option<End>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<PlainLine<80>>,
}

#[derive(Serialize)]
struct Log {
    running: Running,
    entries: Vec<Entry>,
    older: Option<Id>,
}

/// Exactly one `running`, first; at most 100 lines, none of them twice; exactly one `page`, last.
fn checked(events: Vec<Event>) -> Result<Log, Refusal> {
    let mut events = events.into_iter();
    let Some(Event::Running {
        heartbeat,
        chat,
        helper,
        job,
        private,
    }) = events.next()
    else {
        return Err(Refusal::Odd);
    };
    let running = Running {
        heartbeat,
        chat,
        helper,
        job,
        private,
    };
    let (mut entries, mut seen) = (Vec::new(), HashSet::new());
    loop {
        match events.next() {
            Some(Event::Entry {
                entry,
                kind,
                at,
                seconds,
                end,
                line,
            }) => {
                let tells = kind == Doing::Private && (end.is_some() || line.is_some());
                if tells || entries.len() == MOST_ENTRIES || !seen.insert(entry.clone()) {
                    return Err(Refusal::Odd);
                }
                entries.push(Entry {
                    entry,
                    kind,
                    at,
                    seconds,
                    end,
                    line,
                });
            }
            Some(Event::Page { older }) if events.next().is_none() => {
                return Ok(Log {
                    running,
                    entries,
                    older,
                });
            }
            _ => return Err(Refusal::Odd),
        }
    }
}

/// `GET /api/novie-tab/log`, with `before` for the lines before these.
pub async fn page(settings: &Settings, pass: Option<Pass>, query: &str) -> Reply {
    let pass = need(pass)?;
    let mut asked = url::form_urlencoded::parse(query.as_bytes());
    let before = match (asked.next(), asked.next()) {
        (None, None) => None,
        (Some((name, id)), None) if name == "before" => {
            Some(Id::try_from(id.into_owned()).map_err(|_| bad_request())?)
        }
        _ => return Err(bad_request()),
    };
    let _place = place(&settings.shorts).await?;
    let fields = match before {
        Some(before) => json!({"pass": pass.secret(), "before": before}),
        None => json!({"pass": pass.secret()}),
    };
    let log = checked(door::once(settings, Ask::new("log", fields)).await?)?;
    ok(json!(log))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn running() -> Value {
        json!({"event": "running", "heartbeat": 0, "chat": 1, "helper": 0, "job": 0, "private": 1})
    }
    fn entry(n: usize, more: Value) -> Value {
        let mut v = json!({"event": "entry", "entry": format!("e_{n:010}"), "kind": "chat", "at": "2026-12-28T22:08:41Z"});
        for (k, x) in more.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }
    fn last() -> Value {
        json!({"event": "page", "older": null})
    }
    /// What the page gets, or nothing at all.
    fn told(lines: Vec<Value>) -> Option<Value> {
        let events: Result<Vec<Event>, _> = lines.into_iter().map(serde_json::from_value).collect();
        checked(events.ok()?).ok().map(|log| json!(log))
    }

    #[test]
    fn the_lines_of_the_format_come_through_as_they_are_and_nothing_beside_them() {
        let log = told(vec![
            running(),
            json!({"event": "entry", "entry": "e_q7m2x9k4ta", "kind": "private", "at": "2026-12-28T22:10:00Z", "chat": "t_1", "title": "x"}),
            entry(1, json!({})),
            json!({"event": "entry", "entry": "e_k1j5h9g3fd", "kind": "heartbeat", "at": "2026-12-28T21:30:02Z", "seconds": 412, "end": "done", "line": "sorting ideas for the shop"}),
            json!({"event": "page", "older": "e_k1j5h9g3fd"}),
        ]);
        assert_eq!(
            log.unwrap(),
            json!({
                "running": {"heartbeat": 0, "chat": 1, "helper": 0, "job": 0, "private": 1},
                "entries": [
                    {"entry": "e_q7m2x9k4ta", "kind": "private", "at": "2026-12-28T22:10:00Z"},
                    {"entry": "e_0000000001", "kind": "chat", "at": "2026-12-28T22:08:41Z"},
                    {"entry": "e_k1j5h9g3fd", "kind": "heartbeat", "at": "2026-12-28T21:30:02Z", "seconds": 412, "end": "done", "line": "sorting ideas for the shop"}
                ],
                "older": "e_k1j5h9g3fd"
            })
        );
        assert!(told(vec![running(), last()]).is_some(), "an empty log");
    }

    #[test]
    fn private_time_that_says_more_than_its_length_is_refused_whole() {
        let private = |more: Value| told(vec![running(), entry(1, more), last()]);
        assert!(private(json!({"kind": "private", "seconds": 60})).is_some());
        for more in [
            json!({"kind": "private", "line": "a secret"}),
            json!({"kind": "private", "end": "done"}),
            json!({"kind": "private", "seconds": 60, "end": "failed", "line": "a secret"}),
        ] {
            assert!(private(more).is_none());
        }
    }

    #[test]
    fn another_shape_order_or_number_of_lines_is_refused() {
        let many = |n: usize| {
            let mut all = vec![running()];
            all.extend((0..n).map(|i| entry(i, json!({}))));
            all.push(last());
            told(all)
        };
        assert_eq!(many(100).unwrap()["entries"].as_array().unwrap().len(), 100);
        assert!(many(101).is_none());
        for (why, lines) in [
            ("nothing", vec![]),
            ("no running", vec![entry(1, json!({})), last()]),
            ("two running", vec![running(), running(), last()]),
            (
                "running later",
                vec![entry(1, json!({})), running(), last()],
            ),
            ("no page", vec![running(), entry(1, json!({}))]),
            ("two pages", vec![running(), last(), last()]),
            (
                "a line after the page",
                vec![running(), last(), entry(1, json!({}))],
            ),
            (
                "the same line twice",
                vec![running(), entry(1, json!({})), entry(1, json!({})), last()],
            ),
            (
                "another event",
                vec![running(), json!({"event": "read"}), last()],
            ),
        ] {
            assert!(told(lines).is_none(), "{why}");
        }
    }

    #[test]
    fn a_field_that_is_not_what_it_should_be_is_refused() {
        let one = |more: Value| told(vec![running(), entry(1, more), last()]);
        for good in [
            json!({"line": "<img src=x onerror=alert(1)> **x** https://elsewhere.invalid"}),
            json!({"line": "x".repeat(80)}),
            json!({"line": "\u{1f468}\u{200d}\u{1f469}"}),
            json!({"seconds": 0}),
            json!({"seconds": 9_999_999, "end": "stopped"}),
        ] {
            assert!(one(good).is_some());
        }
        for bad in [
            json!({"line": "x".repeat(81)}),
            json!({"line": "   "}),
            json!({"line": ""}),
            json!({"line": "a\u{202e}b"}),
            json!({"line": "a\nb"}),
            json!({"line": 7}),
            json!({"seconds": -1}),
            json!({"seconds": 1.5}),
            json!({"seconds": 10_000_000}),
            json!({"end": "kept"}),
            json!({"kind": "dream"}),
            json!({"at": "yesterday"}),
            json!({"entry": "e_ABCDEFGHIJ"}),
            json!({"entry": "e_123"}),
            json!({"entry": "h_0123456789"}),
        ] {
            assert!(one(bad.clone()).is_none(), "{bad}");
        }
        for bad in [json!(-1), json!("1"), json!(70_000), json!(null)] {
            let mut r = running();
            r["job"] = bad;
            assert!(told(vec![r, last()]).is_none());
        }
    }

    #[test]
    fn the_change_number_is_a_whole_number_that_a_page_can_hold() {
        for (raw, good) in [
            (json!(0), true),
            (json!(9_007_199_254_740_991u64), true),
            (json!(9_007_199_254_740_992u64), false),
            (json!(-1), false),
            (json!("17"), false),
        ] {
            assert_eq!(serde_json::from_value::<Change>(raw).is_ok(), good);
        }
    }
}
