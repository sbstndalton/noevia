//! Tasks on Novie's page (`GET /api/novie-tab/tasks`, `GET` and `POST /api/novie-tab/task`, section 27 of her door's
//! format).
//!
//! Her door works everything out: the state, the count, what he may do. This module checks the shape and the sizes and
//! writes it anew for the page from the types below, so a field that isn't named here goes nowhere. Her words are plain
//! text: what can't be seen or turns the rest around is taken out, and what is longer than the format allows is no
//! answer of hers. Nothing here implements `Debug`, and no log line has a word, an id or a number of a task.
//!
//! An answer to a question of hers is never an "Allow": it goes to her door as `task-answer`, and nothing in this file
//! asks for a challenge, reads one, or knows a passkey.

use super::door::{self, Ask, Code, Event, Id, Pass, Refusal, Time};
use super::{bad_request, body_of, is_uuid, made, need, ok, only, place, things};
use super::{Reply, Settings, FILES};
use axum::body::Body;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashSet;

/// At most 50 can be open, and of the others the door sends the newest 100.
const ROWS: usize = 150;
const STEPS: usize = 30;
/// Entries of the record in one answer.
const RECORD: usize = 50;
const CHOICES: usize = 4;
/// Files of one task, all together.
const TASK_FILES: usize = 20;
/// His words, in characters.
const WORDS: usize = 4000;
/// An id of the right shape that no task has: her door makes them at random from 36 letters.
const NO_TASK: &str = "k_0000000000";
/// Tasks named under one message.
const NAMED: usize = 4;

/// `k_` and ten of `a-z0-9`.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TaskId(String);

impl TryFrom<String> for TaskId {
    type Error = &'static str;
    fn try_from(v: String) -> Result<Self, Self::Error> {
        let good = v.strip_prefix("k_").is_some_and(|rest| {
            rest.len() == 10
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        });
        good.then_some(TaskId(v)).ok_or("not a task")
    }
}

impl From<TaskId> for String {
    fn from(v: TaskId) -> String {
        v.0
    }
}

/// What the page made up before it tried to write: the same one again is the same write.
#[derive(Deserialize)]
#[serde(try_from = "String")]
struct Write(String);

impl TryFrom<String> for Write {
    type Error = &'static str;
    fn try_from(v: String) -> Result<Self, Self::Error> {
        is_uuid(&v).then_some(Write(v)).ok_or("not a write")
    }
}

/// Plain text of at most `MOST` characters. With `LINES` it may have several lines.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Plain<const MOST: usize, const LINES: bool>(String);

impl<const MOST: usize, const LINES: bool> TryFrom<String> for Plain<MOST, LINES> {
    type Error = &'static str;
    fn try_from(v: String) -> Result<Self, Self::Error> {
        // Never cut: half a question would be another question.
        if v.chars().count() > MOST {
            return Err("too long");
        }
        let clean = v
            .chars()
            .filter_map(|c| match c {
                '\n' if LINES => Some(c),
                '\n' | '\t' | '\u{2028}' | '\u{2029}' => Some(' '),
                c if things::is_disallowed_char(c) => None,
                c => Some(c),
            })
            .collect();
        Ok(Plain(clean))
    }
}

impl<const MOST: usize, const LINES: bool> From<Plain<MOST, LINES>> for String {
    fn from(v: Plain<MOST, LINES>) -> String {
        v.0
    }
}

impl<const MOST: usize, const LINES: bool> Plain<MOST, LINES> {
    fn is_blank(&self) -> bool {
        self.0
            .chars()
            .all(|c| c.is_whitespace() || matches!(c, '\u{200d}' | '\u{fe0f}'))
    }
}

/// Nothing to read is nothing at all.
fn said<const MOST: usize, const LINES: bool>(
    v: Option<Plain<MOST, LINES>>,
) -> Option<Plain<MOST, LINES>> {
    v.filter(|v| !v.is_blank())
}

// A word of a later door is `unknown` in each of these: it costs him that one word, not the list.

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Whose {
    Him,
    Her,
    Both,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Origin {
    Asked,
    Hers,
    Offered,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum State {
    NeedsYou,
    Working,
    /// Her service went away in the middle of a round, or it fell silent: nobody has seen how it ended.
    Checking,
    Waiting,
    Done,
    Resting,
    Stopped,
    Declined,
    Failed,
    Ready,
    Offered,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StepState {
    Todo,
    Now,
    Done,
    Skipped,
    Failed,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Reply,
    Line,
    Question,
    Answer,
    Result,
    Event,
    #[serde(other)]
    Unknown,
}

/// What a line of the kind `event` says. No free text: the page has the words.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Happened {
    Started,
    Stopped,
    Done,
    Declined,
    Rested,
    Retried,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum By {
    Him,
    Her,
}

/// The buttons there are. One that isn't said isn't there.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
struct Can {
    reply: bool,
    stop: bool,
    retry: bool,
    done: bool,
}

/// A question that is the program's own sentence and no words of hers. Any other mark of a later door is none.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Fixed {
    Repeat,
}

fn fixed<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Fixed>, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(from)?).ok())
}

/// Where a task began.
#[derive(Clone, Serialize, Deserialize)]
struct Began {
    chat: Id,
    message: Option<Id>,
}

/// In a row it is a number, in a whole task it may be the files themselves.
#[derive(Deserialize)]
#[serde(untagged)]
enum MadeSaid {
    Count(u32),
    Files(Vec<Value>),
}

#[derive(Serialize, Deserialize)]
struct Step {
    step: Id,
    words: Plain<120, false>,
    state: StepState,
    detail: Option<Plain<300, true>>,
    since: Option<Time>,
    ended: Option<Time>,
}

#[derive(Deserialize)]
struct Entry {
    entry: Id,
    who: By,
    at: Time,
    kind: Kind,
    #[serde(default)]
    text: Option<Plain<WORDS, true>>,
    #[serde(default)]
    files: Vec<Value>,
    #[serde(default)]
    choices: Vec<Plain<120, false>>,
    #[serde(default)]
    answer: Option<Plain<WORDS, true>>,
    #[serde(default, deserialize_with = "fixed")]
    fixed: Option<Fixed>,
    /// The word of an `event`; a door may also say it as its `text`.
    #[serde(default)]
    event: Option<Happened>,
}

impl Entry {
    fn told(self) -> Option<Value> {
        if self.choices.len() > CHOICES {
            return None;
        }
        let mut v = json!({"entry": self.entry, "who": self.who, "at": self.at, "kind": self.kind});
        let o = v.as_object_mut()?;
        if self.kind == Kind::Event {
            let word = || serde_json::from_value(json!(self.text)).ok();
            let happened = self.event.or_else(word).unwrap_or(Happened::Unknown);
            o.insert("event".into(), json!(happened));
            return Some(v);
        }
        o.insert("text".into(), json!(said(self.text)));
        if self.kind == Kind::Question {
            o.insert("choices".into(), json!(self.choices));
            o.insert("answer".into(), json!(said(self.answer)));
            if let Some(fixed) = self.fixed {
                o.insert("fixed".into(), json!(fixed));
            }
        }
        let files = files_of(self.files);
        if !files.is_empty() {
            o.insert("files".into(), json!(files));
        }
        Some(v)
    }
}

/// Files under a line of the record: hers can be opened (made.rs), his have only their names.
fn files_of(files: Vec<Value>) -> Vec<Value> {
    let one = |v: Value| -> Option<Value> {
        if let Ok(hers) = serde_json::from_value::<made::Made>(v.clone()) {
            return Some(json!(hers));
        }
        let name = v.get("name").unwrap_or(&v).as_str()?.to_owned();
        Some(json!({"name": made::FileName::from(name)}))
    };
    files.into_iter().filter_map(one).take(FILES).collect()
}

fn readable<'de, D: Deserializer<'de>>(from: D) -> Result<Option<made::Made>, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(from)?).ok())
}

/// Who settled a question first, from whatever device.
#[derive(Serialize, Deserialize)]
struct Settled {
    question: Id,
    by: By,
    at: Time,
}

/// One task: a row of the list, and with `steps` and `record` the whole of it.
#[derive(Deserialize)]
pub struct Task {
    task: TaskId,
    title: Plain<120, false>,
    whose: Whose,
    origin: Origin,
    state: State,
    since: Time,
    updated: Time,
    line: Option<Plain<200, false>>,
    closing: Option<Plain<300, true>>,
    question: Option<Plain<600, true>>,
    #[serde(default, deserialize_with = "fixed")]
    fixed: Option<Fixed>,
    reason: Option<Plain<300, true>>,
    again: bool,
    stopping: bool,
    made: MadeSaid,
    /// The newest picture among its files, as an entry like theirs (section 16). One that can't be read is none: it is
    /// only shown, and the list isn't lost for it.
    #[serde(default, deserialize_with = "readable")]
    picture: Option<made::Made>,
    outcome: u64,
    opened: u64,
    #[serde(default)]
    can: Can,
    from: Option<Began>,
    #[serde(default)]
    promise: Option<Plain<600, true>>,
    #[serde(default)]
    steps: Option<Vec<Step>>,
    #[serde(default)]
    record: Option<Vec<Entry>>,
    #[serde(default)]
    files: Option<Vec<Value>>,
    #[serde(default)]
    older: Option<Id>,
    #[serde(default)]
    settled: Option<Settled>,
    #[serde(default)]
    repeated: bool,
}

impl Task {
    /// What the page is told, or nothing when it isn't the format. Only what belongs to the state is said, whatever the
    /// door sends with it: a question that is over, or a reason of an earlier try, would be read as today's.
    fn told(self, whole: bool) -> Option<Value> {
        if self.title.is_blank() || self.opened > self.outcome {
            return None;
        }
        let state = self.state;
        let reasoned = matches!(state, State::Failed | State::Declined | State::Resting);
        let (count, files) = match self.made {
            MadeSaid::Count(n) => (n, self.files.unwrap_or_default()),
            MadeSaid::Files(files) => (u32::try_from(files.len()).ok()?, files),
        };
        // With a state this version doesn't know nobody can say what a button would do.
        let can = if state == State::Unknown {
            Can::default()
        } else {
            self.can
        };
        let mut v = json!({
            "task": self.task, "title": self.title, "whose": self.whose, "origin": self.origin, "state": state,
            "since": self.since, "updated": self.updated, "line": said(self.line),
            "closing": said(self.closing).filter(|_| state == State::Done),
            "question": said(self.question).filter(|_| state == State::NeedsYou),
            "reason": said(self.reason).filter(|_| reasoned),
            "again": self.again, "stopping": self.stopping && matches!(state, State::Working | State::Checking),
            "made": count, "picture": self.picture, "outcome": self.outcome, "opened": self.opened,
            "can": can, "from": self.from,
        });
        if let Some(fixed) = self.fixed.filter(|_| state == State::NeedsYou) {
            v.as_object_mut()?.insert("fixed".into(), json!(fixed));
        }
        if !whole {
            return Some(v);
        }
        let (steps, record) = (self.steps?, self.record?);
        if steps.len() > STEPS || record.len() > RECORD || files.len() > TASK_FILES {
            return None;
        }
        let record: Vec<Value> = record.into_iter().map(Entry::told).collect::<Option<_>>()?;
        let o = v.as_object_mut()?;
        o.insert("promise".into(), json!(said(self.promise)));
        o.insert("steps".into(), json!(steps));
        o.insert("record".into(), json!(record));
        o.insert("files".into(), json!(made::read(files, TASK_FILES)));
        o.insert("older".into(), json!(self.older));
        if let Some(settled) = self.settled {
            o.insert("settled".into(), json!(settled));
        }
        if self.repeated {
            o.insert("repeated".into(), json!(true));
        }
        Some(v)
    }
}

/// The one count there is. The page adds nothing to it.
#[derive(Serialize, Deserialize)]
struct Attention {
    needs_you: u32,
    ready_unopened: u32,
    failed_unopened: u32,
    questions_outside: u32,
}

#[derive(Deserialize)]
pub struct Totals {
    number: u64,
    attention: Attention,
    older: Option<Id>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Named {
    task: TaskId,
    title: Plain<120, false>,
}

/// The tasks an answer of hers started or changed. What can't be read makes it none, and her answer isn't lost for it.
#[derive(Serialize, Deserialize)]
#[serde(try_from = "Vec<Named>")]
pub struct NamedTasks(Vec<Named>);

impl TryFrom<Vec<Named>> for NamedTasks {
    type Error = &'static str;
    fn try_from(list: Vec<Named>) -> Result<Self, Self::Error> {
        let mut seen = HashSet::new();
        let good = list.len() <= NAMED
            && list
                .iter()
                .all(|t| !t.title.is_blank() && seen.insert(t.task.clone()));
        good.then_some(NamedTasks(list)).ok_or("bad tasks")
    }
}

/// A question or a result of a task, come back into the talk it began in. Only the door says so, in this field; no
/// words of a message ever make one.
#[derive(Serialize, Deserialize)]
pub struct Back {
    task: TaskId,
    turn: u64,
    #[serde(flatten)]
    what: BackWhat,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum BackWhat {
    Question {
        question: Id,
        #[serde(deserialize_with = "few")]
        choices: Vec<Plain<120, false>>,
        answer: Option<Plain<WORDS, true>>,
        #[serde(
            default,
            deserialize_with = "fixed",
            skip_serializing_if = "Option::is_none"
        )]
        fixed: Option<Fixed>,
    },
    Result {
        outcome: u64,
    },
}

fn few<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Plain<120, false>>, D::Error> {
    let list = Vec::deserialize(from)?;
    if list.len() > CHOICES {
        return Err(serde::de::Error::custom("too many choices"));
    }
    Ok(list)
}

/// Puts both into what the page is told of a message of hers, when they are there.
pub fn tell(tasks: Option<&NamedTasks>, back: Option<&Back>, told: &mut Value) {
    let Some(o) = told.as_object_mut() else {
        return;
    };
    if let Some(tasks) = tasks.filter(|t| !t.0.is_empty()) {
        o.insert("tasks".into(), json!(tasks));
    }
    if let Some(back) = back {
        o.insert("back".into(), json!(back));
    }
}

/// `GET /api/novie-tab/tasks?before=<id>`: every task that is open, the newest of the others, and the count.
pub async fn list(settings: &Settings, pass: Option<Pass>, query: &str) -> Reply {
    let pass = need(pass)?;
    let mut fields = Map::new();
    for (name, value) in asked(query, &["before"])? {
        let before = Id::try_from(value).map_err(|_| bad_request())?;
        fields.insert(name.into(), json!(before));
    }
    fields.insert("pass".into(), json!(pass.secret()));
    let _place = place(&settings.shorts).await?;
    let ask = Ask::new("tasks", Value::Object(fields));
    let mut events = door::once(settings, ask).await?;
    let Some(Event::Tasks(totals)) = events.pop() else {
        return Err(Refusal::Odd);
    };
    if events.len() > ROWS {
        return Err(Refusal::Odd);
    }
    let (mut rows, mut seen) = (Vec::with_capacity(events.len()), HashSet::new());
    for event in events {
        match event {
            Event::Task(task) if seen.insert(task.task.clone()) => {
                rows.push(task.told(false).ok_or(Refusal::Odd)?);
            }
            _ => return Err(Refusal::Odd),
        }
    }
    ok(
        json!({"tasks": rows, "number": totals.number, "attention": totals.attention, "older": totals.older}),
    )
}

/// `GET /api/novie-tab/task?task=<id>&before=<entry>`: one task, whole.
pub async fn get(settings: &Settings, pass: Option<Pass>, query: &str) -> Reply {
    let pass = need(pass)?;
    let mut fields = Map::new();
    let mut which = None;
    for (name, value) in asked(query, &["task", "before"])? {
        if name == "task" {
            let task = TaskId::try_from(value).map_err(|_| bad_request())?;
            fields.insert(name.into(), json!(task));
            which = Some(task);
        } else {
            let before = Id::try_from(value).map_err(|_| bad_request())?;
            fields.insert(name.into(), json!(before));
        }
    }
    let which = which.ok_or_else(bad_request)?;
    fields.insert("pass".into(), json!(pass.secret()));
    let _place = place(&settings.shorts).await?;
    let ask = Ask::new("task", Value::Object(fields));
    whole(door::once(settings, ask).await?, Some(&which))
}

/// `GET /api/novie-tab/task-write?write=<uuid>`: whether this write of his has arrived, for a page that was loaded again
/// and has only its id. Her door is asked to call a task done that there is not, under that id: it looks for the id
/// first, so one it has is `other_text`, and one it doesn't have ends at the task. Nothing is changed either way.
pub async fn arrived(settings: &Settings, pass: Option<Pass>, query: &str) -> Reply {
    let pass = need(pass)?;
    let found = asked(query, &["write"])?.pop().ok_or_else(bad_request)?.1;
    let write = Write::try_from(found).map_err(|_| bad_request())?;
    let _place = place(&settings.shorts).await?;
    let fields = json!({"write": write.0, "task": NO_TASK, "pass": pass.secret()});
    match door::once(settings, Ask::new("task-done", fields)).await {
        Err(Refusal::Door {
            code: Code::OtherText,
            ..
        }) => ok(json!({"arrived": true})),
        Err(Refusal::Door {
            code: Code::NotFound,
            ..
        }) => ok(json!({"arrived": false})),
        Err(why) => Err(why),
        Ok(_) => Err(Refusal::Odd),
    }
}

/// The names that were asked, each at most once and none but these.
fn asked(query: &str, names: &[&'static str]) -> Result<Vec<(&'static str, String)>, Refusal> {
    let mut found: Vec<(&'static str, String)> = Vec::new();
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        let name = *names.iter().find(|n| **n == k).ok_or_else(bad_request)?;
        if found.iter().any(|(there, _)| *there == name) {
            return Err(bad_request());
        }
        found.push((name, v.into_owned()));
    }
    Ok(found)
}

/// The one answer line of everything about one task, and about no other one.
fn whole(events: Vec<Event>, which: Option<&TaskId>) -> Reply {
    match only(events)? {
        Event::Task(task) if which.is_none_or(|w| *w == task.task) => {
            ok(task.told(true).ok_or(Refusal::Odd)?)
        }
        _ => Err(Refusal::Odd),
    }
}

/// What he can do. A field that isn't here is refused before the door is asked.
#[derive(Deserialize)]
#[serde(tag = "act", rename_all = "snake_case", deny_unknown_fields)]
enum Act {
    Add {
        write: Write,
        text: String,
        #[serde(default)]
        files: Vec<Id>,
        chat: Option<Id>,
    },
    Reply {
        write: Write,
        task: TaskId,
        text: String,
        #[serde(default)]
        files: Vec<Id>,
    },
    Answer {
        write: Write,
        task: TaskId,
        question: Id,
        choice: Option<u8>,
        text: Option<String>,
    },
    Retry {
        write: Write,
        task: TaskId,
    },
    Done {
        write: Write,
        task: TaskId,
    },
    Stop {
        write: Write,
        task: TaskId,
    },
    Opened {
        write: Write,
        task: TaskId,
        outcome: u64,
    },
}

/// His words, whole or not at all.
fn his_words(text: String) -> Result<Value, Refusal> {
    if text.trim().is_empty() || text.contains('\0') {
        return Err(bad_request());
    }
    if text.chars().count() > WORDS {
        return Err(Refusal::code(Code::TooLarge));
    }
    Ok(Value::String(text))
}

fn his_files(files: &[Id], into: &mut Map<String, Value>) -> Result<(), Refusal> {
    let mut before = files.iter().enumerate();
    let twice = before.any(|(i, f)| files.iter().take(i).any(|g| g == f));
    if files.len() > FILES || twice {
        return Err(bad_request());
    }
    if !files.is_empty() {
        into.insert("files".into(), json!(files));
    }
    Ok(())
}

/// `POST /api/novie-tab/task`: one thing he does, once, however often it is sent. Once his words are here they go to her
/// door, also when he shuts the app in that moment: the end of his line ends this request, but not what it has begun.
pub async fn act(settings: &Settings, pass: Option<Pass>, body: Body) -> Reply {
    let act = body_of(body).await?;
    let settings = settings.clone();
    let on_its_own = tokio::spawn(async move { write(&settings, pass, act).await });
    on_its_own.await.unwrap_or(Err(Refusal::Lost))
}

async fn write(settings: &Settings, pass: Option<Pass>, act: Act) -> Reply {
    let mut o = Map::new();
    let (what, write, which) = match act {
        Act::Stop { write, task } => return stop(settings, pass, &write, &task).await,
        Act::Add {
            write,
            text,
            files,
            chat,
        } => {
            o.insert("text".into(), his_words(text)?);
            his_files(&files, &mut o)?;
            if let Some(chat) = chat {
                o.insert("chat".into(), json!(chat));
            }
            ("task-add", write, None)
        }
        Act::Reply {
            write,
            task,
            text,
            files,
        } => {
            o.insert("text".into(), his_words(text)?);
            his_files(&files, &mut o)?;
            ("task-reply", write, Some(task))
        }
        Act::Answer {
            write,
            task,
            question,
            choice,
            text,
        } => {
            o.insert("question".into(), json!(question));
            match (choice, text) {
                (Some(choice), None) if usize::from(choice) < CHOICES => {
                    o.insert("choice".into(), json!(choice));
                }
                (None, Some(text)) => {
                    o.insert("text".into(), his_words(text)?);
                }
                // Both, or neither, or a choice there can't be.
                _ => return Err(bad_request()),
            }
            ("task-answer", write, Some(task))
        }
        Act::Retry { write, task } => ("task-retry", write, Some(task)),
        Act::Done { write, task } => ("task-done", write, Some(task)),
        Act::Opened {
            write,
            task,
            outcome,
        } => {
            if outcome == 0 {
                return Err(bad_request());
            }
            o.insert("outcome".into(), json!(outcome));
            ("task-opened", write, Some(task))
        }
    };
    let pass = need(pass)?;
    o.insert("pass".into(), json!(pass.secret()));
    o.insert("write".into(), json!(write.0));
    if let Some(task) = &which {
        o.insert("task".into(), json!(task));
    }
    let _place = place(&settings.shorts).await?;
    let events = door::once(settings, Ask::new(what, Value::Object(o))).await?;
    whole(events, which.as_ref())
}

/// Works without an unlock, like Stop in the talk, so that it never fails because the twelve hours are over. Then the
/// page is told that it stops and not one field of the task, whatever the door says. An answer that can't be read comes
/// after the door has done it, so that is "stopping", too: a Stop that worked is never called a failure.
async fn stop(settings: &Settings, pass: Option<Pass>, write: &Write, task: &TaskId) -> Reply {
    let _place = place(&settings.urgent).await?;
    if let Some(pass) = pass {
        let fields = json!({"write": write.0, "task": task, "pass": pass.secret()});
        match door::once(settings, Ask::new("task-stop", fields)).await {
            Ok(events) if matches!(events.first(), Some(Event::Task(_))) => {
                return whole(events, Some(task)).or_else(unread);
            }
            Ok(events) => return stopping(events),
            Err(why @ Refusal::Odd) => return unread(why),
            // The unlock is over: the same write once more, without it.
            Err(Refusal::Door {
                code: Code::Locked, ..
            }) => {}
            Err(why) => return Err(why),
        }
    }
    let fields = json!({"write": write.0, "task": task});
    match door::once(settings, Ask::new("task-stop", fields)).await {
        Ok(events) => stopping(events),
        Err(why) => unread(why),
    }
}

fn unread(why: Refusal) -> Reply {
    match why {
        Refusal::Odd => ok(json!({"stopping": true})),
        why => Err(why),
    }
}

fn stopping(events: Vec<Event>) -> Reply {
    match only(events)? {
        Event::Stopping { .. } | Event::Task(_) => ok(json!({"stopping": true})),
        _ => Err(Refusal::Odd),
    }
}
