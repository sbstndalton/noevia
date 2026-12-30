//! Her live log on Novie's page (`GET /api/novie-tab/log`, Section 17): one line for each heartbeat, chat, helper and job.
//!
//! The door reads the lines and leaves out what doesn't belong to them; this module checks the closed shape once more
//! and writes the answer from the checked types, so that nothing else can reach a browser. No line, no count and no
//! id is stored or logged here, and nothing with her words in it implements `Debug`.
//!
//! **Her private time never shows, not even as a number** (her word, Dec 29, 2026). An older door still sends lines about it.
//! What the page gets is byte for byte what it would get from a door that never had them: a page is filled up from the ones
//! behind it, the mark for the next is the last line that is shown, and the number in `status` is made from what is shown
//! ([`number`]), because the door's own rises with her private time too.

use super::door::{self, Ask, Event, Id, Pass, Refusal, Time};
use super::things::PlainLine;
use super::{bad_request, need, ok, place, Reply, Settings};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

/// The door gives at most this many lines a page.
pub const MOST_ENTRIES: usize = 100;
/// As many as a page holds (`MOST_ROWS` in novie-log.ts): what changes further down changes nothing he can see.
const HELD: usize = 500;
/// Her door keeps 2,000 lines. More pages than that are no log.
const MOST_PAGES: usize = 25;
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
    older: Option<EntryId>,
}

/// One page as the door gives it, without what is hers.
struct Part {
    running: Running,
    entries: Vec<Entry>,
    /// What the door wants for the next one. It can name a line of hers, so it is never passed on.
    older: Option<Id>,
    /// The door gave no line at all.
    bare: bool,
}

/// Exactly one `running`, first; at most 100 lines, none of them twice; exactly one `page`, last.
fn checked(events: Vec<Event>) -> Result<Part, Refusal> {
    let mut events = events.into_iter();
    let Some(Event::Running {
        heartbeat,
        chat,
        helper,
        job,
    }) = events.next()
    else {
        return Err(Refusal::Odd);
    };
    let running = Running {
        heartbeat,
        chat,
        helper,
        job,
    };
    let (mut entries, mut seen, mut given) = (Vec::new(), HashSet::new(), 0);
    loop {
        let event = events.next();
        if matches!(event, Some(Event::Hers | Event::Entry { .. })) {
            given += 1;
            if given > MOST_ENTRIES {
                return Err(Refusal::Odd);
            }
        }
        match event {
            Some(Event::Hers) => {}
            Some(Event::Entry {
                entry,
                kind,
                at,
                seconds,
                end,
                line,
            }) => {
                if !seen.insert(entry.clone()) {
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
                return Ok(Part {
                    running,
                    entries,
                    older,
                    bare: given == 0,
                });
            }
            _ => return Err(Refusal::Odd),
        }
    }
}

/// `want` lines from `before` on, and whether there are more: the door is asked until one more is there than is wanted, or no more come.
async fn read(
    settings: &Settings,
    pass: &Pass,
    before: Option<Id>,
    want: usize,
) -> Result<Log, Refusal> {
    let _place = place(&settings.shorts).await?;
    let mut tries = 0;
    'anew: loop {
        tries += 1;
        let (mut from, mut entries, mut seen) = (before.clone(), Vec::new(), HashSet::new());
        let mut now = None;
        for n in 0..MOST_PAGES {
            let fields = match &from {
                Some(before) => json!({"pass": pass.secret(), "before": before}),
                None => json!({"pass": pass.secret()}),
            };
            let part = checked(door::once(settings, Ask::new("log", fields)).await?)?;
            // Nothing behind a mark of a moment ago: the line it names has been taken back meanwhile.
            if n > 0 && part.bare && tries < 3 {
                continue 'anew;
            }
            let running = *now.get_or_insert(part.running);
            entries.extend(
                part.entries
                    .into_iter()
                    .filter(|e: &Entry| seen.insert(e.entry.clone())),
            );
            if entries.len() > want || part.older.is_none() {
                let more = entries.len() > want;
                entries.truncate(want);
                let last = entries.last().map(|e| e.entry.clone());
                return Ok(Log {
                    running,
                    entries,
                    older: last.filter(|_| more),
                });
            }
            from = part.older;
        }
        return Err(Refusal::Odd);
    }
}

impl Log {
    /// The same for the same lines, and another one for others.
    fn number(&self) -> Change {
        let whole = Sha256::digest(json!(self).to_string());
        let first = whole
            .iter()
            .take(8)
            .fold(0, |n, b| (n << 8) | u64::from(*b));
        Change(first % EXACT)
    }
}

/// The door's number of the last look, and the one that the page was told for it.
pub struct Shown {
    told: Mutex<Option<(Change, Change)>>,
    /// One look at a time.
    busy: Arc<Semaphore>,
}

impl Default for Shown {
    fn default() -> Self {
        Shown {
            told: Mutex::new(None),
            busy: Arc::new(Semaphore::new(1)),
        }
    }
}

/// What `status` says instead of the door's own number, which also rises with her private time. Never waited for: another number of the
/// door's lets the lines be read anew beside it, and the next `status` has the number of what is shown then.
pub(super) fn number(settings: &Settings, pass: &Pass, said: Change) -> Change {
    let told = settings.log.told.lock().ok().and_then(|t| *t);
    if told.map(|t| t.0) != Some(said) {
        if let Ok(turn) = Arc::clone(&settings.log.busy).try_acquire_owned() {
            let (settings, pass) = (settings.clone(), pass.clone());
            crate::egress::spawn_in_context(async move {
                let _turn = turn;
                if let Ok(log) = read(&settings, &pass, None, HELD).await {
                    if let Ok(mut told) = settings.log.told.lock() {
                        *told = Some((said, log.number()));
                    }
                }
            });
        }
    }
    told.map_or(Change(0), |t| t.1)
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
    ok(json!(read(settings, &pass, before, MOST_ENTRIES).await?))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn running() -> Value {
        json!({"event": "running", "heartbeat": 0, "chat": 1, "helper": 0, "job": 0})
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
        let part = checked(events.ok()?).ok()?;
        Some(json!({"running": part.running, "entries": part.entries, "older": part.older}))
    }

    #[test]
    fn the_lines_of_the_format_come_through_as_they_are_and_nothing_beside_them() {
        let log = told(vec![
            running(),
            entry(1, json!({"chat": "t_1", "title": "x"})),
            json!({"event": "entry", "entry": "e_k1j5h9g3fd", "kind": "heartbeat", "at": "2026-12-28T21:30:02Z", "seconds": 412, "end": "done", "line": "sorting ideas for the shop"}),
            json!({"event": "page", "older": "e_k1j5h9g3fd"}),
        ]);
        assert_eq!(
            log.unwrap(),
            json!({
                "running": {"heartbeat": 0, "chat": 1, "helper": 0, "job": 0},
                "entries": [
                    {"entry": "e_0000000001", "kind": "chat", "at": "2026-12-28T22:08:41Z"},
                    {"entry": "e_k1j5h9g3fd", "kind": "heartbeat", "at": "2026-12-28T21:30:02Z", "seconds": 412, "end": "done", "line": "sorting ideas for the shop"}
                ],
                "older": "e_k1j5h9g3fd"
            })
        );
        assert!(told(vec![running(), last()]).is_some(), "an empty log");
    }

    #[test]
    fn her_lines_count_for_the_size_of_a_page_and_for_nothing_else() {
        let run: Event = serde_json::from_value(running()).unwrap();
        let end: Event = serde_json::from_value(last()).unwrap();
        let mut all = vec![run];
        all.extend((0..100).map(|_| Event::Hers));
        all.push(end);
        let part = checked(all).ok().unwrap();
        assert!(part.entries.is_empty() && !part.bare);
        assert!(told(vec![
            running(),
            entry(1, json!({"kind": "private"})),
            last()
        ])
        .is_none());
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
