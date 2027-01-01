//! His tasks for Novie (`/api/novie-tab/tasks`, off unless `NOEVIA_NOVIE_TASKS=1`; docs/novie-tab.md, "Her tasks").
//!
//! A task is the one thing said to her that this app keeps, and only when he adds it as one. An ordinary message is
//! never looked at here.
//!
//! - Each task has a talk of its own at her door, under a key that is made here ([`own_key`]) and that no page gets. A
//!   door that has no such talks is sent nothing, and nothing goes into his open talk instead.
//! - Saved before it is sent. When it can't be saved nothing is sent. Its number (`message_id`) is saved with it, and
//!   her door takes a number once.
//! - The answer is read to its end by a task of its own ([`follow`]), whether or not a page listens. What it saw is the
//!   state. When nobody saw the end (the line broke, the app restarted), it is "checking" until her door has said what
//!   became of that very message ([`settle`]). Nothing is guessed, and nothing is sent to find out.
//! - Asking her door takes his unlock, which is stored nowhere. So checking waits until he opens her page.
//! - Kept: his first words, the state, the runs and the times. Her question with its choices, his answers and what she
//!   said are in memory ([`Live`]) and gone with a restart; then they are read from her talk again ([`remember`]). They
//!   would be in the file only if her door vouched that nothing of the Diary can be in that talk ([`VOUCHED`]).

use super::door::{
    self, Ask, Became, Card, Code, Ending, Event, Id, Kind, NotYet, Pass, Progress, Refusal, Who, Why, Words,
};
use super::{body_of, is_uuid, need, only, place, too_many, Settings};
use crate::{egress, identity, reply};
use axum::body::Body;
use axum::http::{Response, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use server_store::rusqlite::{self, params, Connection, OptionalExtension, Row};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// `1` turns it on; unset, empty or `0` is off. Needs the tab itself and `UI_DATA_DIR`. Who sees it is `try_new.rs`.
pub const ENABLE_ENV: &str = "NOEVIA_NOVIE_TASKS";
/// The file in `UI_DATA_DIR`. A backup of that folder has it.
pub const FILE: &str = "novie-tasks.db";
const SCHEMA: i64 = 1;
/// The most of her answer that is kept, in letters.
pub const RESULT: usize = 500;
/// The longest task or answer of his.
const WORDS: usize = 16 * 1024;
const QUESTION: usize = 300;
const CHOICE: usize = 80;
/// So many of her choices become buttons. The others are shown as text, and he can write one of them himself.
const BUTTONS: usize = 3;
/// More lines than these are no list of choices.
const CHOICES: usize = 8;
/// How many finished tasks the page gets.
const OLD: i64 = 50;
/// Her door is asked at most so often about tasks nobody reads along with, and about one nobody could say more of.
const AGAIN: Duration = Duration::from_secs(5);
/// Her door's word for: it says after a Stop what became of her helpers, when it is asked for that. One that doesn't have this
/// word refuses such a Stop altogether, so it is asked only when the door has just said it.
const COUNTS: &str = "stop_helpers";
/// So long "a helper is still at it" is believed of a stopped task. She is asked more often than that.
const HELPS: Duration = Duration::from_secs(30);
const LATER_MS: i64 = 10 * 60_000;
/// So long her door surely knows a number it once got. After that "not found" says nothing.
const KNOWN_MS: i64 = 40 * 3_600_000;
/// And so long one may still be on its way to it: before that "never came" is believed of nothing.
const COMES_MS: i64 = 60_000;

/// Whether her door vouches that nothing of the Diary can be in a task's talk. None does: its `diary: false` knows only
/// what was opened in that talk, and her own memory may bring lines of Our talk into it (Dec 30, 2026). So every task
/// counts as touched from its first moment. A word of the door's own for this isn't agreed yet; until then it is no.
///
/// ONLY SECURITY'S WORD FLIPS THIS, and not before they have checked that new word at her door themselves.
const VOUCHED: bool = false;

/// Whether an answer of hers may be written down: Security has switched it on, her door saw nothing of the Diary, and it says
/// that nothing of it can have come in. What is missing or can't be read is a no, each time.
fn untouched(vouched: bool, diary: Option<bool>, clean: Option<bool>) -> bool {
    vouched && diary == Some(false) && clean == Some(true)
}

const SCHEMA_SQL: &str = "
CREATE TABLE tasks (
  id TEXT PRIMARY KEY, user_id TEXT NOT NULL, own TEXT NOT NULL UNIQUE, request TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('waiting','working','needs_you','ready','checking','unclear','failed','stopped','done')),
  why TEXT, question TEXT, choices TEXT, result TEXT, cut INTEGER NOT NULL DEFAULT 0,
  touched INTEGER NOT NULL DEFAULT 0, stopping INTEGER NOT NULL DEFAULT 0,
  since INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);
CREATE INDEX tasks_of ON tasks (user_id, updated_at);
CREATE TABLE turns (
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE, n INTEGER NOT NULL,
  message_id TEXT NOT NULL UNIQUE, run TEXT, words TEXT, at INTEGER NOT NULL,
  PRIMARY KEY (task_id, n)
);
CREATE TABLE writes (
  id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE, at INTEGER NOT NULL
);";

// ── What she is told, and how her question is read ──

const HEAD: &str = "[Noevia task ";
const MARK: &str = "TASK-QUESTION:";
const MARK_NOT_NOW: &str = "TASK-NOT-NOW:";
// Novie said yes to the TASK-NOT-NOW line word for word (Dec 30, 2026); any change needs her yes again.
const FOOT: &str = "\n\n[Noevia: If you need one answer from me first, end with a last block: a line TASK-QUESTION: <question>, then up to 3 lines starting with \"- \". If you'd rather not now, end with a line TASK-NOT-NOW: and your words, with a time if you like. Otherwise finish the task.]";

/// His words as she gets them. This is the only place that says how; she has been told, and he can open it on the page.
fn framed(task: &str, words: &str) -> String {
    format!("{HEAD}{task}]\n{words}{FOOT}")
}

/// What stands before his words, his words, and what stands after them, letter for letter. `None`: nothing was added.
/// Read by its shape and not by today's wording, so that an older message comes apart, too.
fn unframed(text: &str) -> Option<(&str, &str, &str)> {
    let rest = text.strip_prefix(HEAD)?;
    let from = text.len() - rest.len() + rest.find("]\n")? + 2;
    let (head, body) = text.split_at_checked(from)?;
    let at = body.rfind("\n\n[Noevia: ").unwrap_or(body.len());
    let (words, foot) = body.split_at_checked(at)?;
    Some((head, words, foot))
}

/// What came of one answer of hers.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Said {
    pub text: String,
    pub question: Option<(String, Vec<String>)>,
    pub put_off: Option<String>,
}

/// Whether `above` opens a fenced code block that has not been closed yet.
fn in_fence(above: &[&str]) -> bool {
    let mut fence: Option<&str> = None;
    for l in above {
        let l = l.trim_start();
        match fence {
            Some(open) if l.starts_with(open) => fence = None,
            None if l.starts_with("```") => fence = Some("```"),
            None if l.starts_with("~~~") => fence = Some("~~~"),
            _ => {}
        }
    }
    fence.is_some()
}

/// A line without what can't be seen and with single spaces, to tell whether two say the same.
fn bare_line(line: &str) -> String {
    let seen: String = line
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !door::is_invisible(*c))
        .collect();
    seen.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Her question or "not now", when her whole answer ends with exactly the block she was told about, outside of a quote
/// and of code. Both in one answer, or anything else, is simply her answer. `his`: his own messages in this task. A
/// line that stands in one of them is one she gives back, and not hers. What she copies from a page she has opened
/// herself can't be told apart: then a wrong question stands there, and its buttons can only answer.
pub fn read(text: &str, cut: bool, his: &[String]) -> Said {
    let plain = || Said {
        text: text.trim().to_owned(),
        question: None,
        put_off: None,
    };
    if cut {
        return plain();
    }
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let mut marked = lines.iter().enumerate().filter(|(_, l)| l.contains(MARK));
    let mut not_now = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.contains(MARK_NOT_NOW));
    // As she wrote it, or not at all: nothing in it that he couldn't see, and nothing cut off.
    let one = |s: &str, most: usize| {
        let s = s.trim();
        let clean = String::from(Words::<QUESTION>::from(s.to_owned()));
        (!s.is_empty() && s.chars().count() <= most && clean == s).then_some(clean)
    };
    let echoed = |line: &str| {
        let mark = bare_line(line);
        his.iter()
            .flat_map(|m| m.lines())
            .any(|l| bare_line(l).contains(&mark))
    };
    match (
        (marked.next(), marked.next()),
        (not_now.next(), not_now.next()),
    ) {
        ((Some((at, line)), None), (None, None)) => {
            let above = lines.get(..at).unwrap_or_default();
            let asked = line.strip_prefix(MARK).and_then(|q| one(q, QUESTION));
            let Some(question) = asked.filter(|_| !in_fence(above)) else {
                return plain();
            };
            if echoed(line) {
                return plain();
            }
            let choices: Option<Vec<String>> = lines
                .get(at + 1..)
                .unwrap_or_default()
                .iter()
                .map(|l| l.strip_prefix("- ").and_then(|c| one(c, CHOICE)))
                .collect();
            let twice = |all: &[String]| {
                all.iter()
                    .enumerate()
                    .any(|(i, c)| all.iter().take(i).any(|d| d == c))
            };
            match choices {
                Some(choices) if choices.len() <= CHOICES && !twice(&choices) => Said {
                    text: above.join("\n").trim().to_owned(),
                    question: Some((question, choices)),
                    put_off: None,
                },
                _ => plain(),
            }
        }
        ((None, None), (Some((at, line)), None)) => {
            let above = lines.get(..at).unwrap_or_default();
            if at != lines.len().saturating_sub(1) || in_fence(above) {
                return plain();
            }
            let Some(words) = line
                .strip_prefix(MARK_NOT_NOW)
                .and_then(|w| one(w, QUESTION))
            else {
                return plain();
            };
            if echoed(line) {
                return plain();
            }
            Said {
                text: above.join("\n").trim().to_owned(),
                question: None,
                put_off: Some(words),
            }
        }
        _ => plain(),
    }
}

// ── The file ──

/// It couldn't be written down or read. Never why: that could name a path or a word of his.
#[derive(Debug)]
pub struct Unkept;

impl From<rusqlite::Error> for Unkept {
    fn from(_: rusqlite::Error) -> Self {
        Unkept
    }
}

/// What only this process knows about a task, and writes nowhere.
#[derive(Default)]
struct Live {
    /// Its answer is being read right now.
    followed: bool,
    /// What she said, and which message of his it answers.
    said: Option<(i64, Said, bool)>,
    /// His words that aren't written down, by their number.
    words: HashMap<i64, String>,
    /// The command she wants to run, as her door sent it.
    card: Option<Card>,
    /// The message whose answer was looked for in her talk again. Once is enough: what isn't there now won't come.
    looked: Option<i64>,
    /// Stopped, and when her door last said that a helper she had sent out is still at it. Older than [`HELPS`] it says
    /// nothing any more.
    helps: Option<Instant>,
    /// Stopped while she waited for an answer of his: whether a helper is still at it hasn't been asked yet.
    asks_helps: bool,
    /// What his Stop did to her helpers, as her door said it, and at which message of his that was.
    count: Option<(i64, Count)>,
    /// What kind of step she is at, and in which message's answer: for a picture, never her words. It is gone with the step.
    step: Option<(i64, Id, Kind)>,
}

/// How many helpers a Stop ended, and how many still work for that task. `None`: nobody can say, and that is never "none".
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Count {
    ended: Option<u32>,
    left: Option<u32>,
}

/// The tasks, and what only this process knows about them.
pub struct Tasks {
    dir: PathBuf,
    db: Mutex<Option<Connection>>,
    live: Mutex<HashMap<String, Live>>,
    /// Another one with every change, for the page: it asks for the list only then.
    number: AtomicI64,
    /// Starting one is looking and writing: one at a time.
    begins: tokio::sync::Mutex<()>,
    /// Her door is asked by one at a time; when it was asked last.
    asked: Mutex<(bool, Option<Instant>)>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
struct Task {
    id: String,
    own: String,
    request: String,
    state: String,
    why: Option<String>,
    question: Option<String>,
    choices: Vec<String>,
    result: Option<String>,
    cut: bool,
    touched: bool,
    stopping: i64,
    since: i64,
    updated_at: i64,
    /// The newest message of his in it.
    n: i64,
    message_id: String,
    run: Option<String>,
    words: Option<String>,
    sent_at: i64,
    /// When he last allowed a command in this very message's run.
    allowed: Option<i64>,
}

const TASK: &str = "SELECT t.id,t.own,t.request,t.state,t.why,t.question,t.choices,t.result,t.cut,t.touched,t.stopping,t.since,t.updated_at,u.n,u.message_id,u.run,u.words,u.at,u.allowed \
 FROM tasks t JOIN turns u ON u.task_id=t.id AND u.n=(SELECT max(n) FROM turns WHERE task_id=t.id) WHERE t.user_id=?1";

/// How "put off by her" stands in the file: as an answer of hers, and why. So the table is the one it has always been, and an
/// older app takes it for just that, an answer, with all its buttons.
const PUT_OFF: (&str, &str) = ("ready", "put_off");

/// What a task is called in here, from the two words in the file.
fn stands(state: String, why: Option<String>) -> (String, Option<String>) {
    if (state.as_str(), why.as_deref()) == (PUT_OFF.0, Some(PUT_OFF.1)) {
        return ("put_off".to_owned(), None);
    }
    (state, why)
}

fn task(r: &Row<'_>) -> rusqlite::Result<Task> {
    let (state, why) = stands(r.get(3)?, r.get(4)?);
    let choices: Option<String> = r.get(6)?;
    Ok(Task {
        id: r.get(0)?,
        own: r.get(1)?,
        request: r.get(2)?,
        state,
        why,
        question: r.get(5)?,
        choices: choices
            .and_then(|c| serde_json::from_str(&c).ok())
            .unwrap_or_default(),
        result: r.get(7)?,
        cut: r.get(8)?,
        touched: r.get(9)?,
        stopping: r.get(10)?,
        since: r.get(11)?,
        updated_at: r.get(12)?,
        n: r.get(13)?,
        message_id: r.get(14)?,
        run: r.get(15)?,
        words: r.get(16)?,
        sent_at: r.get(17)?,
        allowed: r.get(18)?,
    })
}

impl Task {
    /// She has it, or may have it.
    fn with_her(&self) -> bool {
        matches!(self.state.as_str(), "waiting" | "working" | "checking")
            || (self.state == "needs_you" && self.why.as_deref() == Some("approval"))
    }
    /// Her own work at it is over, and only a helper goes on: there is nothing to stop, and it is in no other's way.
    fn only_helpers(&self) -> bool {
        self.state == "working" && self.why.as_deref() == Some("helpers")
    }
    /// Stopped, and a helper was still at it when her door was last asked.
    fn stopped_helped(&self) -> bool {
        self.state == "stopped" && self.why.as_deref() == Some("helpers")
    }
    fn asks(&self) -> bool {
        self.state == "needs_you" && !self.with_her()
    }
}

/// The new state of a task. What isn't said is emptied: a question doesn't outlive its answer.
#[derive(Default)]
struct Now<'a> {
    state: &'a str,
    why: Option<&'a str>,
    said: Option<Said>,
    cut: bool,
    /// Her door hasn't said for sure that the Diary was not touched.
    touched: bool,
}

impl Now<'_> {
    fn with_her(&self) -> bool {
        matches!(self.state, "waiting" | "working" | "checking") || self.why == Some("approval")
    }
}

fn bare<'a>(state: &'a str, why: Option<&'a str>) -> Now<'a> {
    Now {
        state,
        why,
        ..Now::default()
    }
}

/// The name of a task's own talk at her door: 32 bytes of chance, one for each task.
fn own_key() -> String {
    use base64::Engine as _;
    use rand_core::RngCore;
    let mut b = [0u8; 32];
    rand_core::OsRng.fill_bytes(&mut b);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

impl Tasks {
    /// `Ok(None)` when off.
    pub fn read(
        value: &impl Fn(&str) -> String,
        data: Option<String>,
    ) -> Result<Option<Arc<Tasks>>, String> {
        match value(ENABLE_ENV).as_str() {
            "" | "0" => return Ok(None),
            "1" => {}
            _ => return Err(format!("{ENABLE_ENV}: expected 0, 1 or empty")),
        }
        let dir = data.filter(|d| !d.is_empty());
        let dir = dir.ok_or_else(|| format!("{ENABLE_ENV}=1 requires UI_DATA_DIR"))?;
        Ok(Some(Arc::new(Tasks {
            dir: dir.into(),
            db: Mutex::default(),
            live: Mutex::default(),
            number: AtomicI64::new(identity::now_ms()),
            begins: tokio::sync::Mutex::default(),
            asked: Mutex::default(),
        })))
    }

    /// The number the page compares. It rises with every change, over a restart, too.
    pub fn number(&self) -> i64 {
        self.number.load(Ordering::SeqCst)
    }

    fn changed(&self) {
        self.number.fetch_add(1, Ordering::SeqCst);
        self.number.fetch_max(identity::now_ms(), Ordering::SeqCst);
    }

    /// The file is made at the first use, for the app's user alone. Whatever was with her then was read by nobody since.
    async fn with<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, Unkept> {
        let it = Arc::clone(self);
        let done = tokio::task::spawn_blocking(move || {
            let mut db = held(&it.db);
            if db.is_none() {
                let c = open(&it.dir)?;
                c.execute(
                    "UPDATE tasks SET state='checking',why=NULL,since=?1,stopping=CASE stopping WHEN 2 THEN 2 ELSE 0 END \
                     WHERE state IN ('waiting','working') OR (state='needs_you' AND why='approval')",
                    [identity::now_ms()],
                )?;
                *db = Some(c);
            }
            f(db.as_mut().ok_or(Unkept)?).map_err(Unkept::from)
        });
        done.await.unwrap_or(Err(Unkept))
    }

    /// The door key of one task belonging to `user`, if it exists and `id` is a valid UUID.
    pub(super) async fn own_of(self: &Arc<Self>, user: &str, id: &str) -> Option<String> {
        if !is_uuid(id) {
            return None;
        }
        self.one(user, id).await.ok().flatten().map(|t| t.own)
    }

    async fn one(self: &Arc<Self>, user: &str, id: &str) -> Result<Option<Task>, Unkept> {
        let (user, id) = (user.to_owned(), id.to_owned());
        self.with(move |c| {
            c.query_row(&format!("{TASK} AND t.id=?2"), [user, id], task)
                .optional()
        })
        .await
    }

    async fn all(self: &Arc<Self>, user: &str, which: &'static str) -> Result<Vec<Task>, Unkept> {
        let user = user.to_owned();
        self.with(move |c| {
            let mut q = c.prepare(&format!("{TASK} AND {which}"))?;
            let all: rusqlite::Result<Vec<Task>> = q.query_map([user], task)?.collect();
            all
        })
        .await
    }

    fn live<T>(&self, id: &str, f: impl FnOnce(&mut Live) -> T) -> T {
        f(held(&self.live).entry(id.to_owned()).or_default())
    }

    /// One step at a time: the newest that has begun, until that one is over.
    fn at_step(&self, id: &str, n: i64, step: Id, kind: Kind, state: &Progress) {
        let over = matches!(state, Progress::Done | Progress::Failed);
        let news = self.live(id, |l| {
            let was = l.step.take().filter(|(at, ..)| *at == n);
            let before = was.as_ref().map(|(_, _, kind)| *kind);
            l.step = match was {
                // Another one is over, and she is still at this.
                Some(was) if over && was.1 != step => Some(was),
                _ => (!over).then_some((n, step, kind)),
            };
            before != l.step.as_ref().map(|(_, _, kind)| *kind)
        });
        if news {
            self.changed();
        }
    }

    /// What a Stop did to her helpers. Late it comes in any case, and it is about that message of his alone: when he has
    /// gone on since, it changes nothing. His next message is written under the same lock, so it can't come in between.
    async fn counted(self: &Arc<Self>, id: &str, n: i64, count: Count) {
        let (it, id) = (Arc::clone(self), id.to_owned());
        let still = self.with(move |c| {
            let last = "SELECT max(n) FROM turns WHERE task_id=?1";
            let last: Option<i64> = c.query_row(last, [&id], |r| r.get(0))?;
            if last == Some(n) {
                it.live(&id, |l| {
                    l.count = Some((n, count));
                    // One that still works is asked about with every look, as any other. None does: then nobody asks any more.
                    l.asks_helps = count.left != Some(0);
                    l.helps = count.left.filter(|left| *left > 0).map(|_| Instant::now());
                });
            }
            Ok(last == Some(n))
        });
        if matches!(still.await, Ok(true)) {
            self.changed();
        }
    }

    /// A helper nobody has heard of for [`HELPS`] isn't at it any more, for all anybody knows. The page hears of that by
    /// the number: it wouldn't ask again by itself.
    fn helps_no_more(&self) {
        let mut any = false;
        for l in held(&self.live).values_mut() {
            if l.helps.is_some_and(|at| at.elapsed() >= HELPS) {
                (l.helps, any) = (None, true);
            }
        }
        if any {
            self.changed();
        }
    }

    /// How the task stands, as long as it still stands at the message `n`: what is heard late about an older one
    /// changes nothing. Touched once, nothing of hers and no answer of his stays in the file.
    async fn put(self: &Arc<Self>, id: &str, n: i64, now: Now<'_>) -> Result<(), Unkept> {
        let which = id.to_owned();
        let (state, why) = match now.state {
            "put_off" => (PUT_OFF.0, Some(PUT_OFF.1)),
            state => (state, now.why),
        };
        let (state, why, cut, touched) = (
            state.to_owned(),
            why.map(str::to_owned),
            now.cut,
            now.touched,
        );
        let said = now.said;
        let whole = said.clone();
        let result = said
            .as_ref()
            .map(|s| s.text.chars().take(RESULT).collect::<String>())
            .filter(|t| !t.is_empty());
        let long = said
            .as_ref()
            .is_some_and(|s| s.text.chars().count() > RESULT);
        let (question, choices) = match said.and_then(|s| s.question) {
            Some((q, c)) => (Some(q), Some(json!(c).to_string())),
            None => (None, None),
        };
        let it = Arc::clone(self);
        let done = self
            .with(move |c| {
                let (tx, at) = (c.transaction()?, identity::now_ms());
                let was: Option<bool> = tx
                    .query_row(
                        "SELECT touched FROM tasks WHERE id=?1 AND state<>'done' AND ?2=(SELECT max(n) FROM turns WHERE task_id=?1)",
                        params![which, n],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(was) = was else { return Ok(false) };
                let touched = was || touched;
                let (question, choices, result) = if touched {
                    (None, None, None)
                } else {
                    (question, choices, result)
                };
                if touched && !was {
                    tx.execute("UPDATE turns SET words=NULL WHERE task_id=?1", [&which])?;
                }
                tx.execute(
                    "UPDATE tasks SET since=CASE WHEN state=?2 AND why IS ?3 THEN since ELSE ?9 END,state=?2,why=?3,question=?4,choices=?5,result=?6,cut=?7,touched=?8,updated_at=?9,\
                     stopping=CASE WHEN ?2 IN ('waiting','working','checking') OR ?3='approval' THEN stopping ELSE 0 END WHERE id=?1",
                    params![which, state, why, question, choices, result, cut || long, touched, at],
                )?;
                // Publish in-memory words before committing while holding both locks (db -> live),
                // so a concurrent poll never sees needs_you/ready/put_off without its question/result.
                let mut live = whole.as_ref().map(|_| held(&it.live));
                let prev = if let (Some(said), Some(live)) = (whole, live.as_mut()) {
                    let entry = live.entry(which.clone()).or_default();
                    Some(std::mem::replace(&mut entry.said, Some((n, said, cut))))
                } else {
                    None
                };
                match tx.commit() {
                    Ok(()) => Ok(true),
                    Err(err) => {
                        if let (Some(prev), Some(live)) = (prev, live.as_mut()) {
                            if let Some(entry) = live.get_mut(&which) {
                                entry.said = prev;
                            }
                        }
                        Err(err.into())
                    }
                }
            })
            .await?;
        if done {
            self.changed();
        }
        Ok(())
    }

    /// Nothing of them stays in memory either.
    pub fn forgotten(&self) {
        held(&self.live).clear();
        self.changed();
    }

    async fn ran(self: &Arc<Self>, id: &str, n: i64, run: &Id) -> Result<(), Unkept> {
        let (id, run) = (id.to_owned(), String::from(run.clone()));
        self.with(move |c| {
            c.execute(
                "UPDATE turns SET run=?3 WHERE task_id=?1 AND n=?2",
                params![id, n, run],
            )
            .map(|_| ())
        })
        .await
    }

    /// Everything he has said in this task, as far as it is known here.
    async fn his(self: &Arc<Self>, id: &str) -> Vec<String> {
        let which = id.to_owned();
        let kept = self.with(move |c| {
            let mut q = c.prepare("SELECT request FROM tasks WHERE id=?1 UNION ALL SELECT words FROM turns WHERE task_id=?1 AND words IS NOT NULL")?;
            let all: rusqlite::Result<Vec<String>> = q.query_map([which], |r| r.get(0))?.collect();
            all
        });
        let mut all = kept.await.unwrap_or_default();
        self.live(id, |l| all.extend(l.words.values().cloned()));
        all
    }

    /// He allows a command in this run at `at`. What stood there before comes back, for a clear no.
    pub async fn allowed(
        self: &Arc<Self>,
        id: &str,
        run: &Id,
        at: i64,
    ) -> Result<Option<i64>, Refusal> {
        let (id, run) = (id.to_owned(), String::from(run.clone()));
        let was = self.with(move |c| {
            let tx = c.transaction()?;
            let of = "SELECT allowed FROM turns WHERE task_id=?1 AND run=?2";
            let was: Option<i64> = tx.query_row(of, params![id, run], |r| r.get(0))?;
            let to = "UPDATE turns SET allowed=?3 WHERE task_id=?1 AND run=?2";
            tx.execute(to, params![id, run, at])?;
            tx.commit().map(|()| was)
        });
        let was = was.await.map_err(|_| Refusal::Lost)?;
        self.changed();
        Ok(was)
    }

    /// Her door has clearly said no to the one of `mine`. If another device has allowed since, that time stays.
    pub async fn not_allowed(
        self: &Arc<Self>,
        id: &str,
        run: &Id,
        mine: i64,
        was: Option<i64>,
    ) -> Result<(), Refusal> {
        let (id, run) = (id.to_owned(), String::from(run.clone()));
        let back = "UPDATE turns SET allowed=?4 WHERE task_id=?1 AND run=?2 AND allowed=?3";
        let done = self.with(move |c| c.execute(back, params![id, run, mine, was]).map(|_| ()));
        done.await.map_err(|_| Refusal::Lost)?;
        self.changed();
        Ok(())
    }

    /// She has said something in this task that he should see, and this process doesn't know it.
    fn lacks(&self, t: &Task) -> bool {
        let shown = t.asks()
            || (t.state == "ready" && t.why.as_deref() != Some("no_words"))
            || t.state == "put_off";
        let known = |l: &mut Live| {
            l.looked == Some(t.n) || l.said.as_ref().is_some_and(|(n, ..)| *n == t.n)
        };
        shown && t.touched && !self.live(&t.id, known)
    }

    /// It is about the message `n`. If he has gone on since, it says nothing of what is at it now.
    async fn stops(self: &Arc<Self>, id: &str, n: i64, how: i64) -> Result<(), Unkept> {
        let id = id.to_owned();
        let done = self
            .with(move |c| {
                let one = "UPDATE tasks SET stopping=?2 WHERE id=?1 AND ?3=(SELECT max(n) FROM turns WHERE task_id=?1)";
                c.execute(one, params![id, how, n]).map(|_| ())
            })
            .await;
        self.changed();
        done
    }

    /// How many wait for his answer: a question, or a command she wants to run. Known here alone, also after a restart.
    pub async fn needs_him(self: &Arc<Self>, user: &str) -> Option<usize> {
        let waits = self.all(user, "t.state='needs_you'").await.ok()?;
        Some(waits.len())
    }

    /// The command she wants to run in a task right now, with the task it belongs to. It counts nowhere else.
    pub async fn card(self: &Arc<Self>, user: &str) -> Option<Value> {
        let waits = self
            .all(user, "t.state='needs_you' AND t.why='approval'")
            .await
            .ok()?;
        waits.iter().find_map(|t| {
            let mut card = self.live(&t.id, |l| l.card.as_ref().map(|c| json!(c)))?;
            card.as_object_mut()?.insert("task".into(), json!(t.id));
            Some(card)
        })
    }

    /// Which of his tasks these talks belong to, by their keys. One that is no task of his any more, or that can't be
    /// looked up now, is not in it.
    pub async fn named(self: &Arc<Self>, user: &str, owns: Vec<String>) -> HashMap<String, String> {
        let user = user.to_owned();
        let found = self.with(move |c| {
            let mut q = c.prepare("SELECT id FROM tasks WHERE user_id=?1 AND own=?2")?;
            let mut named = HashMap::new();
            for own in owns {
                let id: Option<String> = q.query_row([&user, &own], |r| r.get(0)).optional()?;
                if let Some(id) = id {
                    named.insert(own, id);
                }
            }
            Ok(named)
        });
        found.await.unwrap_or_default()
    }

    /// The talk an answer to a command belongs to. `Ok(None)`: his open talk. A run of a task without that task, a task
    /// without its own run, and a task of somebody else are nothing at all, before her door is even asked.
    pub async fn talk_of(
        self: &Arc<Self>,
        user: &str,
        named: Option<&str>,
        run: &Id,
    ) -> Result<Option<String>, Refusal> {
        let gone = || Refusal::code(Code::NotFound);
        let (user, run) = (user.to_owned(), String::from(run.clone()));
        let whose: Result<Option<(String, String)>, Unkept> = self
            .with(move |c| {
                c.query_row(
                    "SELECT t.id,t.own FROM turns u JOIN tasks t ON t.id=u.task_id WHERE t.user_id=?1 AND u.run=?2",
                    [user, run],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
            })
            .await;
        // Our talk goes on when the tasks can't be read: her door checks for itself that the run is one of that talk.
        let whose = match whose {
            Ok(whose) => whose,
            Err(_) if named.is_none() => return Ok(None),
            Err(_) => return Err(Refusal::Lost),
        };
        match (named, whose) {
            (None, None) => Ok(None),
            (Some(named), Some((id, own))) if named == id => Ok(Some(own)),
            _ => Err(gone()),
        }
    }
}

/// The account is gone, and its tasks with it at once, also when the switch is off now. No file is made for it.
pub fn forget(dir: &Path, user: &str) -> bool {
    let there = dir.join(FILE).exists();
    !there
        || open(dir).is_ok_and(|c| {
            c.execute("DELETE FROM tasks WHERE user_id=?1", [user])
                .is_ok()
        })
}

fn open(dir: &Path) -> Result<Connection, Unkept> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = dir.join(FILE);
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(nix::fcntl::OFlag::O_NOFOLLOW.bits())
        .open(&path)
        .map_err(|_| Unkept)?;
    let mut c = Connection::open(&path)?;
    c.busy_timeout(Duration::from_secs(5))?;
    // One file and nothing beside it that would still hold what was taken out of it.
    c.pragma_update(None, "journal_mode", "TRUNCATE")?;
    c.pragma_update(None, "synchronous", "FULL")?;
    c.pragma_update(None, "foreign_keys", "ON")?;
    c.pragma_update(None, "secure_delete", "ON")?;
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    // A newer app's file is left as it is.
    if version > SCHEMA {
        return Err(Unkept);
    }
    if version < 1 {
        tx.execute_batch(SCHEMA_SQL)?;
        tx.pragma_update(None, "user_version", SCHEMA)?;
    }
    // Came later. The number stays: an app from before it goes on with this file, and doesn't miss it.
    let there = "SELECT 1 FROM pragma_table_info('turns') WHERE name='allowed'";
    if !tx.prepare(there)?.exists([])? {
        tx.execute_batch("ALTER TABLE turns ADD COLUMN allowed INTEGER")?;
    }
    // What an app from before that rule had written down goes, too.
    if !VOUCHED {
        tx.execute_batch(
            "UPDATE turns SET words=NULL WHERE words<>'';
             UPDATE tasks SET touched=1,question=NULL,choices=NULL,result=NULL WHERE touched=0;",
        )?;
    }
    tx.commit()?;
    Ok(c)
}

// ── The routes ──

/// Why there is no good answer: the door's words, or one of these.
pub enum Not {
    Door(Refusal),
    /// It couldn't be saved, so nothing was sent.
    NotKept,
    /// She works at another task. One at a time.
    OneAtATime,
    /// There is no such task.
    Gone,
    /// The task has moved on; the page shows how it stands.
    MovedOn,
    /// The same number with other words.
    OtherText,
}

impl From<Refusal> for Not {
    fn from(why: Refusal) -> Self {
        Not::Door(why)
    }
}

impl From<Unkept> for Not {
    fn from(_: Unkept) -> Self {
        Not::NotKept
    }
}

impl Not {
    pub fn word(&self) -> &'static str {
        match self {
            Not::Door(why) => why.word(),
            Not::NotKept => "not_kept",
            Not::OneAtATime => "one_at_a_time",
            Not::Gone => "not_found",
            Not::MovedOn => "moved_on",
            Not::OtherText => "other_text",
        }
    }

    pub fn for_page(&self) -> Response<Body> {
        let status = match self {
            Not::Door(why) => return super::refuse(why),
            Not::NotKept => StatusCode::SERVICE_UNAVAILABLE,
            Not::Gone | Not::OneAtATime | Not::MovedOn | Not::OtherText => StatusCode::CONFLICT,
        };
        reply::json(
            status,
            &json!({"event": "error", "code": self.word(), "retry_after": null}),
            true,
        )
    }
}

type Answer = Result<Value, Not>;

/// What he does. `write` is a number of the page's for this one press: the same one again is the same press.
#[derive(Deserialize)]
#[serde(tag = "act", rename_all = "snake_case", deny_unknown_fields)]
enum Act {
    Add {
        write: String,
        text: String,
    },
    /// More words for a task that has ended.
    Reply {
        write: String,
        task: String,
        text: String,
    },
    /// To the question of the round `question`: the place of a choice, or his own words. Nothing else fits in here.
    Answer {
        write: String,
        task: String,
        question: i64,
        choice: Option<usize>,
        text: Option<String>,
    },
    Retry {
        write: String,
        task: String,
    },
    Done {
        write: String,
        task: String,
    },
    Stop {
        write: String,
        task: String,
    },
}

impl Act {
    fn write(&self) -> &str {
        match self {
            Act::Add { write, .. }
            | Act::Reply { write, .. }
            | Act::Answer { write, .. }
            | Act::Retry { write, .. }
            | Act::Done { write, .. }
            | Act::Stop { write, .. } => write,
        }
    }
}

/// Whether this unlock opens her now, and whether her door has talks for tasks. Asked each time: an unlock that has run
/// out or was taken back shows nothing, and out of reach nobody can say.
async fn let_in(settings: &Settings, pass: &Pass) -> Result<bool, Refusal> {
    let _place = place(&settings.shorts).await?;
    let ask = Ask::new("status", json!({"pass": pass.secret()}));
    match only(door::once(settings, ask).await?)? {
        Event::State {
            unlocked: true,
            own: Some(true),
            own_has,
            ..
        } => Ok(own_has.is_some_and(|all| all.iter().any(|one| one == COUNTS))),
        // The page knows this word as "her side has no tasks".
        Event::State { unlocked: true, .. } => Err(super::bad_request()),
        Event::State { .. } => Err(Refusal::code(Code::Locked)),
        _ => Err(Refusal::Odd),
    }
}

/// `GET /tasks`: all that are open and the last that are done.
pub async fn list(settings: &Settings, tasks: &Arc<Tasks>, pass: Option<Pass>) -> Answer {
    let_in(settings, &need(pass)?).await?;
    let (user, number) = (settings.account.clone(), tasks.number());
    let all = tasks
        .with(move |c| {
            let mut q = c.prepare(&format!(
                "{TASK} AND (t.state<>'done' OR t.id IN (SELECT id FROM tasks WHERE user_id=?1 AND state='done' ORDER BY updated_at DESC LIMIT ?2)) ORDER BY t.updated_at DESC"
            ))?;
            let all: rusqlite::Result<Vec<Task>> = q.query_map(params![user, OLD], task)?.collect();
            all
        })
        .await?;
    let needs = all.iter().filter(|t| t.state == "needs_you").count();
    let all: Vec<Value> = all.iter().map(|t| told(tasks, t)).collect();
    Ok(json!({"tasks": all, "needs_you": needs, "number": number}))
}

/// `GET /task?task=…`: one of them, with its talk. The talk is read from her door and kept nowhere; when that fails, the
/// task is there without it.
pub async fn whole(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    pass: Option<Pass>,
    query: &str,
) -> Answer {
    let (mut id, mut before) = (None, None);
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        match k.as_ref() {
            "task" => id = Some(v.into_owned()),
            "before" => {
                before = Some(Id::try_from(v.into_owned()).map_err(|_| super::bad_request())?);
            }
            _ => return Err(super::bad_request().into()),
        }
    }
    let pass = need(pass)?;
    let_in(settings, &pass).await?;
    let id = id.ok_or_else(super::bad_request)?;
    let t = tasks.one(&settings.account, &id).await?.ok_or(Not::Gone)?;
    let mut said = told(tasks, &t);
    let screen_shown = if before.is_none() {
        super::screen_card::check_shown(
            settings,
            &pass,
            Some(&t.own),
            super::screen_card::LATE_AFTER,
        )
        .await
    } else {
        false
    };
    let read = talk(settings, &pass, &t.own, before).await.ok();
    let (lines, older) = read.map_or((None, None), |(l, o)| (Some(l), o));
    if let Some(o) = said.as_object_mut() {
        o.insert("talk".into(), json!(lines));
        o.insert("older".into(), json!(older));
        if screen_shown {
            o.insert("screen".into(), json!({"shown": true}));
        }
    }
    Ok(json!({"task": said}))
}

/// `GET /task-write?write=…`: whether that press of his has arrived.
pub async fn arrived(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    pass: Option<Pass>,
    query: &str,
) -> Answer {
    let mut all = url::form_urlencoded::parse(query.as_bytes());
    let write = match (all.next(), all.next()) {
        (Some((k, v)), None) if k == "write" && is_uuid(&v) => v.into_owned(),
        _ => return Err(super::bad_request().into()),
    };
    let_in(settings, &need(pass)?).await?;
    let there = written(tasks, &settings.account, &write).await?.is_some();
    Ok(json!({"arrived": there}))
}

/// One task as the page gets it. Her key for its talk is never in it.
fn told(tasks: &Tasks, t: &Task) -> Value {
    let (mut question, mut choices, mut put_off) = (t.question.clone(), t.choices.clone(), None);
    let (mut result, mut cut, mut again) = (t.result.clone(), t.cut, false);
    tasks.live(&t.id, |l| {
        again = t.n == 1 || t.words.is_some() || l.words.contains_key(&t.n);
        let Some((_, s, c)) = l.said.as_ref().filter(|(n, ..)| t.touched && *n == t.n) else {
            return;
        };
        if let Some((q, all)) = s.question.clone().filter(|_| t.asks()) {
            (question, choices) = (Some(q), all);
        }
        if t.state == "put_off" {
            put_off = s.put_off.clone();
        }
        result = Some(s.text.chars().take(RESULT).collect()).filter(|r: &String| !r.is_empty());
        cut = *c || s.text.chars().count() > RESULT;
    });
    // A Stop ends her turn, and no helper she has sent out. Whether one is still at it is said only while it is known.
    let helps = tasks.live(&t.id, |l| l.helps.is_some_and(|at| at.elapsed() < HELPS));
    let count = tasks.live(&t.id, |l| l.count).filter(|(n, _)| *n == t.n && t.state == "stopped");
    let count = count.map(|(_, c)| Count { left: c.left.filter(|left| *left == 0 || helps), ..c });
    let none = count.is_some_and(|c| c.left == Some(0));
    let why = t.why.as_ref().filter(|_| !t.stopped_helped() || helps && !none);
    let helpers = count.map(|c| json!({"ended": c.ended, "left": c.left}));
    // Only while somebody reads along and she works. Of the Diary not even that much, and of a kind without a name nothing.
    let step = tasks.live(&t.id, |l| {
        let at = l.step.as_ref().filter(|(n, ..)| l.followed && *n == t.n);
        at.map(|(_, _, kind)| *kind)
    });
    let shown = t.state == "working" && !t.only_helpers();
    let step = step.filter(|kind| shown && !matches!(kind, Kind::Diary | Kind::Tool));
    let over = matches!(
        t.state.as_str(),
        "ready" | "put_off" | "failed" | "stopped" | "unclear"
    );
    json!({"task": t.id, "title": t.request, "state": t.state, "why": why, "round": t.n, "question": question, "choices": choices, "put_off": put_off, "result": result, "cut": cut,
        "kept": !t.touched, "stopping": t.stopping > 0 && t.with_her() && !t.only_helpers(), "since": t.since, "updated": t.updated_at, "allowed": t.allowed, "helpers": helpers, "step": step,
        "can": {"reply": over, "stop": (t.with_her() && !t.only_helpers()) || t.asks(), "retry": again && over && t.state != "ready", "done": over}})
}

/// A page of the task's own talk: his words without what was sent along, and beside them exactly that.
async fn talk(
    settings: &Settings,
    pass: &Pass,
    own: &str,
    before: Option<Id>,
) -> Result<(Vec<Value>, Option<Id>), Refusal> {
    let _place = place(&settings.shorts).await?;
    let (mut lines, older) = super::lines(settings, pass, Some(own), before, 100).await?;
    for line in &mut lines {
        let Some(o) = line.as_object_mut() else {
            continue;
        };
        let his = o.get("who").and_then(Value::as_str) == Some("him");
        let text = o.get("text").and_then(Value::as_str).map(str::to_owned);
        if let Some((head, words, foot)) = text.as_deref().filter(|_| his).and_then(unframed) {
            o.insert("text".into(), json!(words));
            o.insert("along".into(), json!([head, foot]));
        }
    }
    Ok((lines, older))
}

fn his_words(text: &str) -> Result<String, Refusal> {
    if text.trim().is_empty() || text.contains('\0') {
        return Err(super::bad_request());
    }
    if text.len() > WORDS {
        return Err(Refusal::code(Code::TooLarge));
    }
    Ok(text.trim().to_owned())
}

/// The task this press belongs to, when it has been here before.
async fn written(tasks: &Arc<Tasks>, user: &str, write: &str) -> Result<Option<String>, Unkept> {
    let (user, write) = (user.to_owned(), write.to_owned());
    tasks
        .with(move |c| {
            c.query_row(
                "SELECT t.id FROM writes w JOIN tasks t ON t.id=w.task_id WHERE t.user_id=?1 AND w.id=?2",
                [user, write],
                |r| r.get(0),
            )
            .optional()
        })
        .await
}

/// `POST /task`: everything he does with them.
pub async fn act(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    pass: Option<Pass>,
    body: Body,
) -> Answer {
    let act: Act = body_of(body).await?;
    if !is_uuid(act.write()) {
        return Err(super::bad_request().into());
    }
    // Stop needs no unlock, so that it never fails because the hours are over. Then the page hears only that it stops.
    if let Act::Stop { write, task } = act {
        let has = match &pass {
            Some(pass) => let_in(settings, pass).await.ok(),
            None => None,
        };
        let (open, counts) = (has.is_some(), has == Some(true));
        stop(settings, tasks, pass.as_ref(), counts, &write, &task).await?;
        let t = tasks
            .one(&settings.account, &task)
            .await?
            .ok_or(Not::Gone)?;
        return Ok(if open {
            json!({"task": told(tasks, &t)})
        } else {
            json!({"stopping": true})
        });
    }
    let pass = need(pass)?;
    let_in(settings, &pass).await?;
    let _one = tasks.begins.lock().await;
    let user = settings.account.clone();
    if let Some(id) = written(tasks, &user, act.write()).await? {
        let t = tasks.one(&user, &id).await?.ok_or(Not::Gone)?;
        return match &act {
            Act::Add { text, .. } if text.trim() != t.request => Err(Not::OtherText),
            _ => Ok(json!({"task": told(tasks, &t)})),
        };
    }
    let id = match act {
        Act::Add { write, text } => {
            let id = door::new_uuid();
            let words = his_words(&text)?;
            begin(settings, tasks, &pass, &write, &id, None, words).await?;
            id
        }
        Act::Reply { write, task, text } => {
            let words = his_words(&text)?;
            let t = tasks.one(&user, &task).await?.ok_or(Not::Gone)?;
            if t.with_her() || t.asks() || t.state == "done" {
                return Err(Not::MovedOn);
            }
            begin(settings, tasks, &pass, &write, &task, Some(&t), words).await?;
            task
        }
        Act::Answer {
            write,
            task,
            question,
            choice,
            text,
        } => {
            let t = tasks.one(&user, &task).await?.ok_or(Not::Gone)?;
            if !t.asks() || t.n != question {
                return Err(Not::MovedOn);
            }
            let words = match (choice, text) {
                (None, Some(text)) => his_words(&text)?,
                (Some(i), None) if i < BUTTONS => {
                    let live = |l: &mut Live| {
                        let (_, said, _) = l.said.as_ref().filter(|(n, ..)| *n == t.n)?;
                        said.question.as_ref()?.1.get(i).cloned()
                    };
                    let kept = t.choices.get(i).cloned();
                    kept.or_else(|| tasks.live(&t.id, live))
                        .ok_or(Not::MovedOn)?
                }
                _ => return Err(super::bad_request().into()),
            };
            begin(settings, tasks, &pass, &write, &task, Some(&t), words).await?;
            task
        }
        Act::Retry { write, task } => {
            let t = tasks.one(&user, &task).await?.ok_or(Not::Gone)?;
            if !matches!(
                t.state.as_str(),
                "failed" | "stopped" | "unclear" | "put_off"
            ) {
                return Err(Not::MovedOn);
            }
            let first = (t.n == 1).then(|| t.request.clone());
            let words = first
                .or_else(|| t.words.clone())
                .or_else(|| tasks.live(&t.id, |l| l.words.get(&t.n).cloned()))
                .ok_or(Not::MovedOn)?;
            begin(settings, tasks, &pass, &write, &task, Some(&t), words).await?;
            task
        }
        Act::Done { write, task } => {
            let t = tasks.one(&user, &task).await?.ok_or(Not::Gone)?;
            if t.with_her() || t.asks() {
                return Err(Not::MovedOn);
            }
            let id = task.clone();
            tasks
                .with(move |c| {
                    let (tx, now) = (c.transaction()?, identity::now_ms());
                    tx.execute("INSERT INTO writes(id,task_id,at) VALUES(?1,?2,?3)", params![write, id, now])?;
                    tx.execute("UPDATE tasks SET state='done',why=CASE WHEN why IN ('helpers','put_off') THEN NULL ELSE why END,since=?2,updated_at=?2 WHERE id=?1 AND state<>'done'", params![id, now])?;
                    tx.commit()
                })
                .await?;
            tasks.changed();
            task
        }
        Act::Stop { .. } => return Err(super::bad_request().into()),
    };
    let t = tasks.one(&user, &id).await?.ok_or(Not::Gone)?;
    Ok(json!({"task": told(tasks, &t)}))
}

/// His next message in a task, or the first one (`was` is `None`): saved, and only then sent. One of his tasks at a
/// time is with her.
async fn begin(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    pass: &Pass,
    write: &str,
    id: &str,
    was: Option<&Task>,
    words: String,
) -> Result<(), Not> {
    let others = "t.state IN ('waiting','working','checking','needs_you')";
    let busy = tasks.all(&settings.account, others).await?;
    let holds = |t: &Task| t.with_her() && !t.only_helpers() && t.id != id;
    if busy.iter().any(holds) {
        return Err(Not::OneAtATime);
    }
    let place = Arc::clone(&settings.talks);
    let place = place.try_acquire_owned().map_err(|_| too_many())?;
    let n = was.map_or(1, |t| t.n + 1);
    let own = was.map_or_else(own_key, |t| t.own.clone());
    // His first words are the task. A later answer of his stays out of the file once the Diary was touched.
    let kept = was.filter(|t| !t.touched).map(|_| words.clone());
    let begun = Followed::new(tasks, id);
    let row = (
        id.to_owned(),
        settings.account.clone(),
        own.clone(),
        words.clone(),
        write.to_owned(),
    );
    tasks
        .with(move |c| {
            let (tx, now) = (c.transaction()?, identity::now_ms());
            if n == 1 {
                tx.execute("INSERT INTO tasks(id,user_id,own,request,state,since,created_at,updated_at,touched) VALUES(?1,?2,?3,?4,'waiting',?5,?5,?5,?6)", params![row.0, row.1, row.2, row.3, now, !VOUCHED])?;
            } else {
                tx.execute("UPDATE tasks SET state='waiting',why=NULL,question=NULL,choices=NULL,result=NULL,cut=0,stopping=0,since=?2,updated_at=?2 WHERE id=?1", params![row.0, now])?;
            }
            tx.execute("INSERT INTO turns(task_id,n,message_id,words,at) VALUES(?1,?2,?3,?4,?5)", params![row.0, n, row.4, kept, now])?;
            tx.execute("INSERT INTO writes(id,task_id,at) VALUES(?1,?2,?3)", params![row.4, row.0, now])?;
            tx.commit()
        })
        .await?;
    // Only now: when it couldn't be saved, her question is still there.
    tasks.live(id, |l| {
        (l.said, l.card, l.step) = (None, None, None);
        if n > 1 {
            l.words.insert(n, words.clone());
        }
    });
    tasks.changed();
    let fields =
        json!({"pass": pass.secret(), "own": own, "message_id": write, "text": framed(id, &words)});
    let (settings, ask) = (settings.clone(), Ask::new("send", fields));
    egress::spawn_in_context(async move {
        let _place = place;
        let since = Instant::now();
        let how = follow(&settings, &begun, &own, n, ask).await;
        super::note("task", how, since);
    });
    Ok(())
}

/// Never "stopped" before her door has said so. When it can't be told, nothing stays behind that would say it later.
async fn stop(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    pass: Option<&Pass>,
    counts: bool,
    write: &str,
    id: &str,
) -> Result<(), Not> {
    let asks = pass.filter(|_| counts);
    // An answer of his in the same moment is either there before this looks, and then its run is stopped, or it comes after
    // it and finds her question gone. Nothing is asked of her door while this is held.
    let one = tasks.begins.lock().await;
    let t = tasks.one(&settings.account, id).await?.ok_or(Not::Gone)?;
    if written(tasks, &settings.account, write).await?.is_some() {
        return Ok(());
    }
    let mark = (write.to_owned(), t.id.clone());
    let marked = tasks.with(move |c| {
        c.execute(
            "INSERT OR IGNORE INTO writes(id,task_id,at) VALUES(?1,?2,?3)",
            params![mark.0, mark.1, identity::now_ms()],
        )
        .map(|_| ())
    });
    if t.asks() {
        tasks.put(&t.id, t.n, bare("stopped", None)).await?;
        tasks.live(&t.id, |l| l.asks_helps = true);
        return Ok(marked.await?);
    }
    drop(one);
    if !t.with_her() || t.only_helpers() {
        return Err(Not::MovedOn);
    }
    let followed = tasks.live(&t.id, |l| l.followed);
    match t.run.clone().and_then(|r| Id::try_from(r).ok()) {
        Some(run) => stop_run(settings, tasks, &t.id, t.n, &t.own, &run, asks).await?,
        // She hasn't said yet that she has it. Whoever reads her answer stops it with her first word.
        None if followed => {
            tasks.stops(&t.id, t.n, 1).await?;
            // Or she has said it in this very moment, and whoever reads had looked just before.
            let now = tasks.one(&settings.account, id).await?;
            let run = now.filter(|now| now.n == t.n && now.with_her()).and_then(|now| now.run);
            if let Some(run) = run.and_then(|r| Id::try_from(r).ok()) {
                stop_run(settings, tasks, &t.id, t.n, &t.own, &run, asks).await?;
            }
        }
        // Nobody read along when she took it, as after a restart: her door knows the run and is asked for it now, not later
        // at a moment he has long forgotten. Without his unlock it can't be, and then he hears that it didn't get through.
        None => {
            let pass = pass.ok_or(Refusal::Lost)?;
            let asked = settle(settings, tasks, pass, &t).await;
            asked.map_err(|_| Refusal::Lost)?;
            let now = tasks.one(&settings.account, id).await?;
            // She is done, and only a helper goes on: nothing is left to stop.
            let now = now.filter(|now| now.n == t.n && now.with_her() && !now.only_helpers());
            let run = now.ok_or(Not::MovedOn)?.run;
            let run = run.and_then(|r| Id::try_from(r).ok()).ok_or(Refusal::Lost)?;
            stop_run(settings, tasks, &t.id, t.n, &t.own, &run, asks).await?;
        }
    }
    Ok(marked.await?)
}

/// `asks`: her door can say what became of her helpers, and this is his unlock. It says so seconds after it has taken the Stop,
/// and he doesn't wait for that.
async fn stop_run(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    id: &str,
    n: i64,
    own: &str,
    run: &Id,
    asks: Option<&Pass>,
) -> Result<(), Refusal> {
    let _place = place(&settings.urgent).await?;
    // Whoever listens on has a place of its own. Without one it is a Stop like any other.
    let listens = asks.and_then(|pass| Some((pass, Arc::clone(&settings.shorts).try_acquire_owned().ok()?)));
    let plain = json!({"own": own, "run": run});
    let mut said = match &listens {
        Some((pass, _)) => {
            let fields = json!({"own": own, "run": run, "pass": pass.secret(), "helpers": true});
            door::first_of(settings, Ask::new("stop", fields)).await
        }
        None => door::first_of(settings, Ask::new("stop", plain.clone())).await,
    };
    let refused = matches!(&said, Err(Refusal::Door { code: Code::BadRequest, .. }));
    let counted = listens.is_some() && !refused;
    if listens.is_some() && refused {
        // It doesn't know the question after all, and has stopped nothing: the Stop goes out without it.
        said = door::first_of(settings, Ask::new("stop", plain)).await;
    }
    match said {
        Ok((Event::Stopping { .. }, rest)) => {
            if let Some((_, place)) = listens.filter(|_| counted) {
                let (tasks, id) = (Arc::clone(tasks), id.to_owned());
                egress::spawn_in_context(async move {
                    let _place = place;
                    tasks.counted(&id, n, count_of(rest).await).await;
                });
            }
            tasks.stops(id, n, 2).await.map_err(|_| Refusal::Lost)
        }
        // It was over already: how it ended is what whoever reads along writes down, or what is asked for next.
        Err(Refusal::Door {
            code: Code::NotFound,
            ..
        }) => tasks.stops(id, n, 0).await.map_err(|_| Refusal::Lost),
        other => {
            let _ = tasks.stops(id, n, 0).await;
            Err(other.err().unwrap_or(Refusal::Odd))
        }
    }
}

/// The one line after `stopping`. Without it, or when it can't be read, nobody can say.
async fn count_of(mut rest: door::Answer) -> Count {
    match rest.next(door::SHORT).await {
        Ok(Event::Helpers { ended, left }) => Count { ended, left },
        _ => Count::default(),
    }
}

// ── While she is at it ──

/// This process reads the answer of this task. It ends with the reading, however that ends.
struct Followed {
    tasks: Arc<Tasks>,
    id: String,
}

impl Followed {
    fn new(tasks: &Arc<Tasks>, id: &str) -> Self {
        tasks.live(id, |l| l.followed = true);
        Followed {
            tasks: Arc::clone(tasks),
            id: id.to_owned(),
        }
    }
}

impl Drop for Followed {
    fn drop(&mut self) {
        self.tasks.live(&self.id, |l| (l.followed, l.step) = (false, None));
    }
}

/// Like [`read`]. `stays`: this answer puts nothing off (a command was still open when it came, or she had reached her step
/// limit). Then her `TASK-NOT-NOW:` line is a part of what she said, and nothing of it is left out.
fn reply_said(text: &str, cut: bool, his: &[String], stays: bool) -> Said {
    let said = read(text, cut, his);
    if stays && said.put_off.is_some() {
        Said {
            text: text.trim().to_owned(),
            question: None,
            put_off: None,
        }
    } else {
        said
    }
}

/// Reads her answer to its end and writes down how the task stands. A state that can't be written stays as it was;
/// nobody follows it then, so it is asked about.
async fn follow(
    settings: &Settings,
    begun: &Followed,
    own: &str,
    n: i64,
    ask: Ask,
) -> &'static str {
    let (tasks, id) = (&begun.tasks, begun.id.as_str());
    let until = Instant::now() + super::LONGEST_TALK;
    // She has begun with her first sign, and not when she has it.
    let (mut arrived, mut begun_it, mut diary, mut asleep) = (false, false, false, false);
    let mut answer = match door::open(settings, ask).await {
        Ok(answer) => answer,
        Err(why) => return broke(tasks, id, n, why).await,
    };
    loop {
        let next = if Instant::now() < until {
            answer.next(settings.silence).await
        } else {
            Err(Refusal::Lost)
        };
        let event = match next {
            Ok(Event::Error {
                code,
                retry_after,
                run,
                left,
                ..
            }) if !arrived => {
                let why = Refusal::Door {
                    code,
                    retry_after,
                    run,
                    left,
                };
                return broke(tasks, id, n, why).await;
            }
            Ok(Event::Error { .. } | Event::End) | Err(_) => {
                return broke(tasks, id, n, Refusal::Lost).await
            }
            Ok(event) => event,
        };
        let now = match event {
            Event::Accepted { run } | Event::Queued { run } => {
                arrived = true;
                let _ = tasks.ran(id, n, &run).await;
                // He pressed Stop before she had said that she has it.
                let asked = tasks.one(&settings.account, id).await;
                if matches!(asked, Ok(Some(t)) if t.stopping == 1 && t.n == n) {
                    let _ = stop_run(settings, tasks, id, n, own, &run, None).await;
                }
                bare("waiting", None)
            }
            Event::Asleep { .. } => {
                asleep = true;
                let has = if begun_it { "working" } else { "waiting" };
                bare(has, Some("asleep"))
            }
            Event::Approval(card) => {
                begun_it = true;
                tasks.live(id, |l| l.card = Some(card));
                bare("needs_you", Some("approval"))
            }
            Event::ApprovalOver { .. } => {
                tasks.live(id, |l| l.card = None);
                bare("working", None)
            }
            Event::Step {
                step, kind, state, ..
            } => {
                tasks.at_step(id, n, step, kind, &state);
                let first = matches!(kind, Kind::Diary) && !diary;
                diary |= first;
                let woke = std::mem::take(&mut asleep);
                let begins = !std::mem::replace(&mut begun_it, true);
                if !woke && !first && !begins {
                    continue;
                }
                bare("working", None)
            }
            Event::Text { .. } | Event::Aside { .. } => {
                let woke = std::mem::take(&mut asleep);
                let begins = !std::mem::replace(&mut begun_it, true);
                if !woke && !begins {
                    continue;
                }
                bare("working", None)
            }
            Event::Reply {
                result,
                text,
                cut,
                code,
                helpers,
                diary: said,
                clean,
                ..
            } => {
                let open_card = tasks.live(id, |l| l.card.take().is_some());
                diary |= !untouched(VOUCHED, said, clean);
                let stays = open_card || code == Some(Why::Limit);
                let said = reply_said(&text, cut, &tasks.his(id).await, stays);
                let now = helped(helpers, ended(&result, code, said, cut, diary));
                if now.state == "stopped" && now.why.is_some() {
                    tasks.live(id, |l| l.helps = Some(Instant::now()));
                }
                let _ = tasks.put(id, n, now).await;
                return "ok";
            }
            _ => continue,
        };
        let now = Now {
            touched: diary,
            ..now
        };
        let _ = tasks.put(id, n, now).await;
    }
}

/// The line ended before she had answered.
async fn broke(tasks: &Arc<Tasks>, id: &str, n: i64, why: Refusal) -> &'static str {
    tasks.live(id, |l| l.card = None);
    let now = match &why {
        // She has it already: how it went, her door says.
        Refusal::Door {
            code: Code::AlreadySent,
            run,
            ..
        } => {
            if let Some(run) = run {
                let _ = tasks.ran(id, n, run).await;
            }
            bare("checking", None)
        }
        // Too much waits or runs with her already, also what a helper is at.
        Refusal::Door {
            code: Code::TooMany,
            ..
        } => bare("failed", Some("busy")),
        // Her door said no before she had it.
        Refusal::Door { code, .. } if *code != Code::DoorFailed => bare("failed", Some("not_sent")),
        _ => bare("checking", None),
    };
    let _ = tasks.put(id, n, now).await;
    why.word()
}

/// How a task stands after her answer.
fn ended(result: &Ending, code: Option<Why>, said: Said, cut: bool, touched: bool) -> Now<'static> {
    let with = |state, why, said| Now {
        state,
        why,
        said: Some(said),
        cut,
        touched,
    };
    let now = match (result, code) {
        (Ending::Completed, _) if said.question.is_some() => {
            with("needs_you", Some("question"), said)
        }
        (Ending::Completed, _) if said.put_off.is_some() => with("put_off", None, said),
        (Ending::Completed, _) => with("ready", None, said),
        (Ending::Stopped, _) => bare("stopped", None),
        (Ending::Failed, Some(Why::Limit)) => {
            let said = Said {
                question: None,
                put_off: None,
                ..said
            };
            with("ready", Some("limit"), said)
        }
        // She has it and answers later. Nobody reads along then, so her door is asked.
        (Ending::Failed, Some(Why::Kept)) => bare("waiting", Some("kept")),
        (Ending::Failed, Some(Why::Away)) => bare("checking", None),
        (Ending::Failed, Some(Why::Model)) => bare("failed", Some("model")),
        (Ending::Failed, Some(Why::TooLong)) => bare("failed", Some("too_long")),
        (Ending::Failed, _) => bare("failed", Some("failed")),
    };
    Now { touched, ..now }
}

/// Her answer is over, and somebody she has sent out is still at it: then nothing is ready yet. After a Stop it is over
/// for her all the same, and only said.
fn helped(helpers: Option<u32>, now: Now<'static>) -> Now<'static> {
    if helpers.is_some_and(|n| n > 0) && now.state == "stopped" {
        return Now {
            why: Some("helpers"),
            ..now
        };
    }
    if helpers.is_some_and(|n| n > 0) && matches!(now.state, "ready" | "put_off") {
        Now {
            touched: now.touched,
            ..bare("working", Some("helpers"))
        }
    } else {
        now
    }
}

// ── When nobody read along ──

/// With every look at her while she is open: her door is asked about the tasks nobody follows, not more often than
/// [`AGAIN`], and nobody waits for it.
pub fn settle_soon(settings: &Settings, tasks: &Arc<Tasks>, pass: &Pass) {
    // With every look, also while her door is slow or another task can't be read: what follows may not come to this one.
    tasks.helps_no_more();
    {
        let mut asked = held(&tasks.asked);
        if asked.0 || asked.1.is_some_and(|at| at.elapsed() < AGAIN) {
            return;
        }
        *asked = (true, Some(Instant::now()));
    }
    struct Over(Arc<Tasks>);
    impl Drop for Over {
        fn drop(&mut self) {
            held(&self.0.asked).0 = false;
        }
    }
    let (settings, tasks, pass) = (settings.clone(), Arc::clone(tasks), pass.clone());
    egress::spawn_in_context(async move {
        let _over = Over(Arc::clone(&tasks));
        let open = "t.state IN ('waiting','working','checking','needs_you','unclear') ORDER BY t.updated_at";
        for t in tasks.all(&settings.account, open).await.unwrap_or_default() {
            let old = identity::now_ms() - t.updated_at > LATER_MS;
            let lost = t.with_her() && !tasks.live(&t.id, |l| l.followed);
            if (lost || (t.state == "unclear" && old))
                && settle(&settings, &tasks, &pass, &t).await.is_err()
            {
                return;
            }
        }
        // Of a stopped one only whether a helper is still at it. When nobody can say, nothing is said.
        let stopped = "t.state='stopped' ORDER BY t.updated_at DESC";
        for t in tasks.all(&settings.account, stopped).await.unwrap_or_default() {
            if !t.stopped_helped() && !tasks.live(&t.id, |l| l.asks_helps) {
                continue;
            }
            match still_helped(&settings, &tasks, &pass, &t).await {
                // What her door says of this one can't be understood: looked at, and the next one gets its turn.
                Ok(()) | Err(Refusal::Odd) => {}
                Err(_) => return,
            }
        }
        // Only after that, and the newest first: one that is still with her keeps every new one waiting.
        let said = "t.state IN ('needs_you','ready') ORDER BY t.updated_at DESC";
        for t in tasks.all(&settings.account, said).await.unwrap_or_default() {
            if tasks.lacks(&t) && remember(&settings, &tasks, &pass, &t).await.is_err() {
                return;
            }
        }
    });
}

/// Whether a helper she has sent out is still at a task that was stopped. Nothing else of it changes.
async fn still_helped(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    pass: &Pass,
    t: &Task,
) -> Result<(), Refusal> {
    let _place = place(&settings.shorts).await?;
    let fields = json!({"pass": pass.secret(), "own": t.own, "message_id": t.message_id});
    let said = match door::once(settings, Ask::new("answer", fields)).await {
        Ok(events) => only(events),
        Err(why) => Err(why),
    };
    let helpers = match said {
        Ok(Event::Answer { helpers, .. }) => helpers,
        // She doesn't know the message any more: nobody will ever say.
        Err(Refusal::Door {
            code: Code::NotFound,
            ..
        }) => None,
        other => {
            if tasks.live(&t.id, |l| l.helps.take()).is_some() {
                tasks.changed();
            }
            return Err(other.err().unwrap_or(Refusal::Odd));
        }
    };
    let now = helped(helpers, bare("stopped", None));
    let there = now.why.map(|_| Instant::now());
    let fresh = tasks.live(&t.id, |l| {
        l.asks_helps = false;
        // How many it are now. When her door names none any more, that isn't the word that none is: nobody can say.
        if let Some((_, c)) = l.count.as_mut().filter(|(n, c)| *n == t.n && c.left != Some(0)) {
            c.left = helpers.filter(|left| *left > 0);
        }
        let was = std::mem::replace(&mut l.helps, there);
        was.is_some_and(|at| at.elapsed() < HELPS)
    });
    put(tasks, t, now).await?;
    if there.is_some() && !fresh {
        tasks.changed();
    }
    Ok(())
}

/// Her question or her answer, read from her talk again: they stand in no file, and this process is newer than they are.
async fn remember(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    pass: &Pass,
    t: &Task,
) -> Result<(), Refusal> {
    let _place = place(&settings.shorts).await?;
    let (hers, his) = match her_answer(settings, pass, t, None).await {
        // This one talk can't be read, now or later: looked at. Whatever else goes wrong is tried again.
        Err(Refusal::Odd) => (None, Vec::new()),
        read => read?,
    };
    // What isn't put off keeps that line of hers as a part of the answer, also when it is read again.
    let stays = t.state != "put_off";
    let said = hers.map(|(text, cut)| (reply_said(&text, cut, &his, stays), cut));
    tasks.live(&t.id, |l| {
        l.looked = Some(t.n);
        // What was heard since is newer.
        let older = l.said.as_ref().is_none_or(|(n, ..)| *n < t.n);
        if let Some((said, cut)) = said.filter(|_| older) {
            l.said = Some((t.n, said, cut));
        }
    });
    tasks.changed();
    Ok(())
}

/// Sent so lately that her door may not have taken it in yet. "She didn't get it" would let him send it a second time.
fn on_its_way(t: &Task) -> bool {
    t.run.is_none() && identity::now_ms() - t.sent_at < COMES_MS
}

/// What became of the last message of a task, from her door's own word about that message.
async fn settle(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    pass: &Pass,
    t: &Task,
) -> Result<(), Refusal> {
    let _place = place(&settings.shorts).await?;
    let fields = json!({"pass": pass.secret(), "own": t.own, "message_id": t.message_id});
    let asked = match door::once(settings, Ask::new("answer", fields)).await {
        Ok(events) => only(events),
        Err(why) => Err(why),
    };
    let (state, run, why, code, message, helpers) = match asked {
        Ok(Event::Answer {
            state,
            run,
            why,
            code,
            message,
            helpers,
            diary: _,
            clean: _,
        }) => (state, run, why, code, message, helpers),
        // Her door remembers a number for days: one it doesn't know so soon never got there. Later nobody can say.
        Err(Refusal::Door {
            code: Code::NotFound,
            ..
        }) => {
            if on_its_way(t) {
                return Ok(());
            }
            let never = identity::now_ms() - t.sent_at < KNOWN_MS && t.run.is_none();
            let now = if never {
                bare("failed", Some("not_sent"))
            } else {
                Now {
                    touched: true,
                    ..bare("unclear", None)
                }
            };
            return put(tasks, t, now).await;
        }
        Ok(_) => return Err(Refusal::Odd),
        Err(why) => return Err(why),
    };
    if let (Some(run), None) = (&run, &t.run) {
        let _ = tasks.ran(&t.id, t.n, run).await;
    }
    // Her door can say "no Diary" here after it had died in the middle of an answer. Until it looks through the whole talk
    // for this (`begun` in its `own_has`), only the `reply` of an answer that was read along with is believed.
    let touched = true;
    let now = match state {
        // Her door says "waiting" also while she is at it, and while she waits for him. What she hasn't read is in its list.
        Became::Waiting | Became::Running => {
            let (card, unread, runs) = its(settings, pass, t).await?;
            let waits = card.is_some();
            tasks.live(&t.id, |l| l.card = card);
            let why = match why {
                Some(NotYet::Asleep) => Some("asleep"),
                Some(NotYet::Kept) => Some("kept"),
                Some(NotYet::Behind) => Some("behind"),
                None => None,
            };
            if waits {
                bare("needs_you", Some("approval"))
            } else if runs && !unread {
                bare("working", why.filter(|w| *w == "asleep"))
            } else {
                bare("waiting", why)
            }
        }
        Became::Answered | Became::Failed
            if matches!(state, Became::Answered) || code == Some(Why::Limit) =>
        {
            let (hers, his) = her_answer(settings, pass, t, message).await?;
            // She has answered, and nobody has her words here: that is said, and no empty result is shown as hers.
            let Some((text, cut)) = hers else {
                let now = Now {
                    touched: true,
                    ..bare("ready", Some("no_words"))
                };
                return put(tasks, t, now).await;
            };
            let (how, code) = match state {
                Became::Answered => (Ending::Completed, None),
                _ => (Ending::Failed, code),
            };
            let said = reply_said(&text, cut, &his, code == Some(Why::Limit));
            helped(helpers, ended(&how, code, said, cut, touched))
        }
        // After these she may still finish: then it becomes an answer by itself.
        Became::Failed if matches!(code, Some(Why::Away | Why::Door)) => {
            let long = t.state == "unclear" || identity::now_ms() - t.since > LATER_MS;
            bare(if long { "unclear" } else { "checking" }, None)
        }
        Became::Failed => ended(&Ending::Failed, code, Said::default(), false, touched),
        Became::Stopped | Became::TakenBack => {
            let now = helped(helpers, bare("stopped", None));
            if now.why.is_some() {
                tasks.live(&t.id, |l| l.helps = Some(Instant::now()));
            }
            now
        }
        Became::NeverCame if on_its_way(t) => return Ok(()),
        Became::NeverCame => bare("failed", Some("not_sent")),
        Became::Answered | Became::Unknown => bare("unclear", None),
    };
    // While it goes on, or when she never had it, there is nothing to say about the Diary yet.
    let over = !now.with_her() && !matches!(now.why, Some("not_sent" | "busy"));
    let now = Now {
        touched: over && touched,
        ..now
    };
    put(tasks, t, now).await
}

/// Only what is news: the page asks for the list with every change.
async fn put(tasks: &Arc<Tasks>, t: &Task, now: Now<'_>) -> Result<(), Refusal> {
    if t.state == now.state && t.why.as_deref() == now.why && t.state != "unclear" {
        return Ok(());
    }
    tasks.put(&t.id, t.n, now).await.map_err(|_| Refusal::Lost)
}

/// How this talk stands now: the command she wants to run there, whether the task's last message is one she hasn't read
/// yet, and whether anything runs.
async fn its(
    settings: &Settings,
    pass: &Pass,
    t: &Task,
) -> Result<(Option<Card>, bool, bool), Refusal> {
    let ask = Ask::new("status", json!({"pass": pass.secret(), "own": t.own}));
    match only(door::once(settings, ask).await?)? {
        Event::State {
            approval,
            waiting,
            runs,
            ..
        } => {
            let unread = waiting.is_some_and(|all| all.iter().any(|w| w.is(&t.message_id)));
            Ok((approval.map(|card| *card), unread, !runs.is_empty()))
        }
        _ => Err(Refusal::Odd),
    }
}

/// What she said to the last message of this task, and everything he has said in it. It is the message her door has
/// named, or else her last words after his that are no small note before a tool.
async fn her_answer(
    settings: &Settings,
    pass: &Pass,
    t: &Task,
    named: Option<Id>,
) -> Result<(Option<(String, bool)>, Vec<String>), Refusal> {
    let fields = json!({"pass": pass.secret(), "own": t.own, "limit": 100});
    let (mut mine, mut hers, mut it) = (false, None, None);
    let mut his = vec![t.request.clone()];
    for event in door::once(settings, Ask::new("history", fields)).await? {
        if let Event::Message {
            who,
            text,
            cut,
            message,
            message_id,
            note,
            ..
        } = event
        {
            match who {
                Who::Novie if Some(&message) == named.as_ref() => it = Some((text, cut)),
                Who::Him => {
                    his.push(
                        unframed(&text)
                            .map_or(text.as_str(), |(_, w, _)| w)
                            .to_owned(),
                    );
                    let this = message_id.map(String::from);
                    // Something he told her in the middle of it has a number of its own, and her answer comes after that.
                    mine |= this.as_deref() == Some(&t.message_id);
                }
                Who::Novie if mine && note != Some(true) => hers = Some((text, cut)),
                Who::Novie => {}
            }
        }
    }
    Ok((it.or(hers), his))
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
