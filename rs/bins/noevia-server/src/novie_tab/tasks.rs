//! His tasks for Novie (`/api/novie-tab/tasks`, off unless `NOEVIA_NOVIE_TASKS=1`; docs/novie-tab.md, "Her tasks").
//!
//! A task is the one thing said to her that this app keeps, and only when he adds it as one. An ordinary message is
//! never looked at here.
//!
//! - Saved before it is sent. When it can't be saved nothing is sent. Its number (`message_id`) is saved with it, and
//!   her door takes a number once, so sending it again can't say it twice.
//! - The answer is read to its end by a task of its own ([`follow`]), whether or not a page listens. What it saw is the
//!   state. When nobody saw the end (the line broke, the app restarted), the state is "checking" until [`settle`] has
//!   asked her door: what runs, what waits, and then the history. It never says "ready" because of a guess.
//! - Asking her door takes his unlock, which is stored nowhere. So checking waits until he opens the page.
//! - Kept: his words, the state, the runs, the times, her question with its choices and the first [`RESULT`] letters of
//!   what she said. When she looked into the Diary for it, or when nobody read along and so nobody knows, only the
//!   state is kept, and her words come from the history each time ([`Seen`], memory only).

use super::door::{self, Ask, Code, Ending, Event, Id, Kind, Pass, Refusal, Who, Why, Words};
use super::{body_of, is_uuid, need, place, too_many, Settings, TEXT};
use crate::{egress, identity, reply};
use axum::body::Body;
use axum::http::{Response, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use server_store::rusqlite::{self, params, Connection, OptionalExtension, Row};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// `1` turns it on; unset, empty or `0` is off. Needs the tab itself and `UI_DATA_DIR`.
pub const ENABLE_ENV: &str = "NOEVIA_NOVIE_TASKS";
/// The flag in `GET /api/features`, for that one account.
pub const FLAG: &str = "novieTasks";
/// The file in `UI_DATA_DIR`. A backup of that folder has it.
pub const FILE: &str = "novie-tasks.db";
const SCHEMA: i64 = 1;
/// The most of her answer that is kept, in letters.
pub const RESULT: usize = 500;
/// The longest task or answer of his.
const WORDS: usize = 16 * 1024;
/// How many finished tasks the page gets.
const OLD: i64 = 50;
/// How far back the history is searched for a task: pages of a hundred.
const PAGES: usize = 4;
/// For so long an unlock that her door has confirmed is not asked about again.
const FRESH: Duration = Duration::from_secs(30);

const SCHEMA_SQL: &str = "
CREATE TABLE tasks (
  id TEXT PRIMARY KEY, user_id TEXT NOT NULL, request TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('sending','working','needs_you','ready','checking','failed','stopped','done')),
  why TEXT, question TEXT, choices TEXT, result TEXT, cut INTEGER NOT NULL DEFAULT 0,
  words_kept INTEGER NOT NULL DEFAULT 1, stopping INTEGER NOT NULL DEFAULT 0, lost_since INTEGER,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);
CREATE INDEX tasks_of ON tasks (user_id, updated_at);
CREATE TABLE turns (
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE, n INTEGER NOT NULL,
  message_id TEXT NOT NULL UNIQUE, run TEXT, words TEXT NOT NULL, at INTEGER NOT NULL,
  PRIMARY KEY (task_id, n)
);";

// ── What she is told, and how her question is read ──

const HEAD: &str = "[Noevia task ";
const MARK: &str = "TASK-QUESTION:";
const FOOT: &str = "\n\n[Noevia: If you need one answer from me first, end with a last block: a line TASK-QUESTION: <question>, then up to 3 lines starting with \"- \". Otherwise finish the task.]";

/// His words as she gets them: whose task it is, and how to ask.
fn framed(task: &str, n: i64, words: &str) -> String {
    format!("{}{words}{FOOT}", head(task, n))
}

fn head(task: &str, n: i64) -> String {
    format!("{HEAD}{task} {n}]\n")
}

/// The words of his in a message that went as a task; any other message is `None`. `cut`: the door gave only its start.
pub fn unframed(text: &str, cut: bool) -> Option<&str> {
    let (task, rest) = text.strip_prefix(HEAD)?.split_once(' ')?;
    let (n, words) = rest.split_once("]\n")?;
    if !is_uuid(task) || n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if let Some(words) = words.strip_suffix(FOOT) {
        return Some(words);
    }
    if !cut {
        return None;
    }
    let from = words.rfind("\n\n[Noevia: ").unwrap_or(words.len());
    match words.split_at_checked(from) {
        Some((mine, foot)) if FOOT.starts_with(foot) => Some(mine),
        _ => Some(words),
    }
}

/// What came of one answer of hers.
#[derive(Clone, PartialEq, Debug)]
pub struct Said {
    pub text: String,
    pub question: Option<(String, Vec<String>)>,
}

/// Her question, when her answer ends with exactly the block she was told about. Anything else is simply her answer.
pub fn read(text: &str, cut: bool) -> Said {
    let plain = || Said {
        text: text.trim().to_owned(),
        question: None,
    };
    if cut {
        return plain();
    }
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let mut marked = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with(MARK));
    let (Some((at, line)), None) = (marked.next(), marked.next()) else {
        return plain();
    };
    let one = |s: &str, most: usize| {
        let s = s.trim();
        let good = !s.is_empty() && s.chars().count() <= most;
        good.then(|| String::from(Words::<300>::from(s.to_owned())))
            .filter(|s| !s.trim().is_empty())
    };
    let Some(question) = one(line.strip_prefix(MARK).unwrap_or_default(), 300) else {
        return plain();
    };
    let below = lines.get(at + 1..).unwrap_or_default();
    let choices: Option<Vec<String>> = below
        .iter()
        .map(|l| l.strip_prefix("- ").and_then(|c| one(c, 80)))
        .collect();
    match choices {
        Some(choices) if choices.len() <= 3 => Said {
            text: lines
                .get(..at)
                .unwrap_or_default()
                .join("\n")
                .trim()
                .to_owned(),
            question: Some((question, choices)),
        },
        _ => plain(),
    }
}

/// Her answer in the talk: a question stands there as words, without the mark for the program.
pub fn for_talk(text: String, cut: bool) -> String {
    if !text.contains(MARK) {
        return text;
    }
    let said = read(&text, cut);
    let Some((question, choices)) = said.question else {
        return text;
    };
    let mut all = said.text;
    if !all.is_empty() {
        all.push_str("\n\n");
    }
    all.push_str(&question);
    if !choices.is_empty() {
        all.push('\n');
    }
    for c in choices {
        all.push_str("\n- ");
        all.push_str(&c);
    }
    all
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

/// Her words for a task that is not written down with them: which message of his they answer, and what she said.
type Seen = HashMap<String, (i64, Said, bool)>;

/// The tasks, and what only this process knows about them.
pub struct Tasks {
    dir: PathBuf,
    db: Mutex<Option<Connection>>,
    /// Tasks whose answer is being read right now.
    followed: Mutex<HashSet<String>>,
    seen: Mutex<Seen>,
    /// The unlock her door confirmed last (its hash), and when.
    opened: Mutex<Option<([u8; 32], Instant)>>,
    /// Starting one is looking and writing: one at a time.
    begins: tokio::sync::Mutex<()>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
struct Task {
    id: String,
    request: String,
    state: String,
    why: Option<String>,
    question: Option<String>,
    choices: Vec<String>,
    result: Option<String>,
    cut: bool,
    words_kept: bool,
    stopping: bool,
    lost_since: Option<i64>,
    created_at: i64,
    updated_at: i64,
    /// The newest message of his in it.
    n: i64,
    message_id: String,
    run: Option<String>,
    words: String,
}

const TASK: &str = "SELECT t.id,t.request,t.state,t.why,t.question,t.choices,t.result,t.cut,t.words_kept,t.stopping,t.lost_since,t.created_at,t.updated_at,u.n,u.message_id,u.run,u.words \
 FROM tasks t JOIN turns u ON u.task_id=t.id AND u.n=(SELECT max(n) FROM turns WHERE task_id=t.id) WHERE t.user_id=?1";

fn task(r: &Row<'_>) -> rusqlite::Result<Task> {
    let choices: Option<String> = r.get(5)?;
    Ok(Task {
        id: r.get(0)?,
        request: r.get(1)?,
        state: r.get(2)?,
        why: r.get(3)?,
        question: r.get(4)?,
        choices: choices
            .and_then(|c| serde_json::from_str(&c).ok())
            .unwrap_or_default(),
        result: r.get(6)?,
        cut: r.get(7)?,
        words_kept: r.get(8)?,
        stopping: r.get(9)?,
        lost_since: r.get(10)?,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
        n: r.get(13)?,
        message_id: r.get(14)?,
        run: r.get(15)?,
        words: r.get(16)?,
    })
}

impl Task {
    /// She has it, or may have it.
    fn with_her(&self) -> bool {
        matches!(self.state.as_str(), "sending" | "working" | "checking")
            || (self.state == "needs_you" && self.why.as_deref() == Some("approval"))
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
    /// Whether her words may be written down.
    keep: bool,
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
            followed: Mutex::default(),
            seen: Mutex::default(),
            opened: Mutex::default(),
            begins: tokio::sync::Mutex::default(),
        })))
    }

    /// The file is made at the first use, for the app's user alone.
    async fn with<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, Unkept> {
        let it = Arc::clone(self);
        let done = tokio::task::spawn_blocking(move || {
            let mut db = held(&it.db);
            if db.is_none() {
                *db = Some(open(&it.dir)?);
            }
            f(db.as_mut().ok_or(Unkept)?).map_err(Unkept::from)
        });
        done.await.unwrap_or(Err(Unkept))
    }

    async fn one(self: &Arc<Self>, user: &str, id: &str) -> Result<Option<Task>, Unkept> {
        let (user, id) = (user.to_owned(), id.to_owned());
        self.with(move |c| {
            c.query_row(&format!("{TASK} AND t.id=?2"), [user, id], task)
                .optional()
        })
        .await
    }

    /// Whether the task still stands at the message `n`: what is heard late about an older one changes nothing.
    async fn put(self: &Arc<Self>, id: &str, n: i64, now: Now<'_>) -> Result<(), Unkept> {
        let id = id.to_owned();
        let (state, why, cut, keep) = (
            now.state.to_owned(),
            now.why.map(str::to_owned),
            now.cut,
            now.keep || now.said.is_none(),
        );
        if let (Some(said), false) = (&now.said, now.keep) {
            held(&self.seen).insert(id.clone(), (n, said.clone(), cut));
        }
        let kept = now.said.filter(|_| now.keep);
        let long = kept
            .as_ref()
            .is_some_and(|s| s.text.chars().count() > RESULT);
        let result = kept
            .as_ref()
            .map(|s| s.text.chars().take(RESULT).collect::<String>());
        let (question, choices) = match kept.and_then(|s| s.question) {
            Some((q, c)) => (Some(q), Some(json!(c).to_string())),
            None => (None, None),
        };
        self.with(move |c| {
            c.execute(
                "UPDATE tasks SET state=?3,why=?4,question=?5,choices=?6,result=?7,cut=?8,words_kept=?9,updated_at=?10,\
                 lost_since=CASE WHEN ?3='checking' THEN lost_since END \
                 WHERE id=?1 AND state<>'done' AND ?2=(SELECT max(n) FROM turns WHERE task_id=?1)",
                params![id, n, state, why, question, choices, result, cut || long, keep, identity::now_ms()],
            )
            .map(|_| ())
        })
        .await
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
}

/// The account is gone, and its tasks with it, also when the switch is off now. No file is made for it.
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
        .open(&path)
        .map_err(|_| Unkept)?;
    let mut c = Connection::open(&path)?;
    c.busy_timeout(Duration::from_secs(5))?;
    c.pragma_update(None, "journal_mode", "WAL")?;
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
    Working,
    /// There is no such task.
    Gone,
    /// The task has moved on; the page shows how it stands.
    Moved,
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
            Not::Working => "task_working",
            Not::Gone => "task_gone",
            Not::Moved => "task_moved",
        }
    }

    pub fn for_page(&self) -> Response<Body> {
        let status = match self {
            Not::Door(why) => return super::refuse(why),
            Not::NotKept => StatusCode::SERVICE_UNAVAILABLE,
            Not::Gone => StatusCode::NOT_FOUND,
            Not::Working | Not::Moved => StatusCode::CONFLICT,
        };
        reply::json(
            status,
            &json!({"event": "error", "code": self.word(), "retry_after": null}),
            true,
        )
    }
}

type Answer = Result<Value, Not>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct New {
    message_id: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Press {
    Answer {
        task: String,
        message_id: String,
        text: String,
    },
    Again {
        task: String,
        message_id: String,
    },
    Stop {
        task: String,
    },
    Done {
        task: String,
    },
}

/// `GET /tasks`: all that are open and the last that are done.
pub async fn list(settings: &Settings, tasks: &Arc<Tasks>, pass: Option<Pass>) -> Answer {
    let pass = need(pass)?;
    let user = settings.account.clone();
    let reached = settle(settings, tasks, &user, &pass).await?;
    let all = tasks
        .with(move |c| {
            let mut q = c.prepare(&format!(
                "{TASK} AND (t.state<>'done' OR t.id IN (SELECT id FROM tasks WHERE user_id=?1 AND state='done' ORDER BY updated_at DESC LIMIT ?2)) ORDER BY t.updated_at DESC"
            ))?;
            let all: rusqlite::Result<Vec<Task>> = q.query_map(params![user, OLD], task)?.collect();
            all
        })
        .await?;
    let all: Vec<Value> = all.iter().map(|t| told(tasks, t, reached)).collect();
    Ok(json!({"tasks": all, "reached": reached}))
}

/// One task as the page gets it.
fn told(tasks: &Tasks, t: &Task, reached: bool) -> Value {
    let followed = held(&tasks.followed).contains(&t.id);
    let sure = followed || reached;
    let state = match t.state.as_str() {
        // Nobody reads along and her door hasn't said: it isn't known how it stands.
        _ if t.with_her() && !sure => "checking",
        "sending" => "working",
        other => other,
    };
    let mut said = (
        t.question.clone(),
        t.choices.clone(),
        t.result.clone(),
        t.cut,
    );
    if !t.words_kept {
        if let Some((n, s, cut)) = held(&tasks.seen).get(&t.id).filter(|(n, ..)| *n == t.n) {
            debug_assert_eq!(*n, t.n);
            let (q, c) = s
                .question
                .clone()
                .map_or((None, Vec::new()), |(q, c)| (Some(q), c));
            let text: String = s.text.chars().take(RESULT).collect();
            let long = s.text.chars().count() > RESULT;
            said = (q, c, Some(text), *cut || long);
        }
    }
    json!({"id": t.id, "request": t.request, "state": state, "why": t.why, "question": said.0, "choices": said.1, "result": said.2, "cut": said.3,
        "kept": t.words_kept, "stopping": t.stopping && t.with_her(), "answer": (t.n > 1).then_some(&t.words), "at": t.created_at, "changed": t.updated_at})
}

async fn shown(settings: &Settings, tasks: &Arc<Tasks>, id: &str) -> Answer {
    let t = tasks.one(&settings.account, id).await?.ok_or(Not::Gone)?;
    Ok(json!({"task": told(tasks, &t, true)}))
}

fn his_words(message_id: &str, text: &str) -> Result<(), Refusal> {
    if !is_uuid(message_id) || text.trim().is_empty() || text.contains('\0') {
        return Err(super::bad_request());
    }
    if text.len() > WORDS.min(TEXT) {
        return Err(Refusal::code(Code::TooLarge));
    }
    Ok(())
}

/// `POST /tasks`: a new one.
pub async fn add(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    pass: Option<Pass>,
    body: Body,
) -> Answer {
    let New { message_id, text } = body_of(body).await?;
    his_words(&message_id, &text)?;
    let pass = need(pass)?;
    let _one = tasks.begins.lock().await;
    // The same press once more (the network went before the answer): it is there already.
    if let Some(id) = said_already(tasks, &settings.account, &message_id).await? {
        return shown(settings, tasks, &id).await;
    }
    free(settings, tasks, None).await?;
    let lane = Arc::clone(&settings.talks);
    let place = lane.try_acquire_owned().map_err(|_| too_many())?;
    let id = door::new_uuid();
    let row = (
        id.clone(),
        settings.account.clone(),
        text.trim().to_owned(),
        message_id.clone(),
    );
    let begun = Followed::new(tasks, &id);
    let saved = tasks
        .with(move |c| {
            let (tx, now) = (c.transaction()?, identity::now_ms());
            tx.execute("INSERT INTO tasks(id,user_id,request,state,created_at,updated_at) VALUES(?1,?2,?3,'sending',?4,?4)", params![row.0, row.1, row.2, now])?;
            tx.execute("INSERT INTO turns(task_id,n,message_id,words,at) VALUES(?1,1,?2,?3,?4)", params![row.0, row.3, row.2, now])?;
            tx.commit()
        })
        .await;
    saved?;
    say(
        settings,
        begun,
        place,
        &pass,
        (id.clone(), 1),
        &message_id,
        text.trim(),
    );
    shown(settings, tasks, &id).await
}

async fn said_already(
    tasks: &Arc<Tasks>,
    user: &str,
    message_id: &str,
) -> Result<Option<String>, Unkept> {
    let (user, message_id) = (user.to_owned(), message_id.to_owned());
    tasks
        .with(move |c| {
            c.query_row(
                "SELECT t.id FROM turns u JOIN tasks t ON t.id=u.task_id WHERE t.user_id=?1 AND u.message_id=?2",
                [user, message_id],
                |r| r.get(0),
            )
            .optional()
        })
        .await
}

/// One of his tasks at a time is with her.
async fn free(settings: &Settings, tasks: &Arc<Tasks>, but: Option<&str>) -> Result<(), Not> {
    let user = settings.account.clone();
    let open = tasks
        .with(move |c| {
            let mut q = c.prepare(&format!(
                "{TASK} AND t.state IN ('sending','working','checking','needs_you')"
            ))?;
            let all: rusqlite::Result<Vec<Task>> = q.query_map([user], task)?.collect();
            all
        })
        .await?;
    let taken = open
        .iter()
        .any(|t| t.with_her() && Some(t.id.as_str()) != but);
    if taken {
        Err(Not::Working)
    } else {
        Ok(())
    }
}

/// `POST /task`: what he does with one.
pub async fn press(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    pass: Option<Pass>,
    body: Body,
) -> Answer {
    let pressed: Press = body_of(body).await?;
    let pass = need(pass)?;
    match pressed {
        Press::Answer {
            task,
            message_id,
            text,
        } => {
            his_words(&message_id, &text)?;
            go_on(
                settings,
                tasks,
                &pass,
                &task,
                message_id,
                Some(text.trim().to_owned()),
            )
            .await
        }
        Press::Again { task, message_id } => {
            if !is_uuid(&message_id) {
                return Err(super::bad_request().into());
            }
            go_on(settings, tasks, &pass, &task, message_id, None).await
        }
        Press::Stop { task } => stop(settings, tasks, &task).await,
        Press::Done { task } => {
            let t = tasks
                .one(&settings.account, &task)
                .await?
                .ok_or(Not::Gone)?;
            if t.with_her() {
                return Err(Not::Moved);
            }
            let id = t.id.clone();
            tasks
                .with(move |c| {
                    c.execute(
                        "UPDATE tasks SET state='done',updated_at=?2 WHERE id=?1",
                        params![id, identity::now_ms()],
                    )
                })
                .await?;
            shown(settings, tasks, &t.id).await
        }
    }
}

/// His next message in a task (`Some`), or the last one once more.
async fn go_on(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    pass: &Pass,
    id: &str,
    message_id: String,
    text: Option<String>,
) -> Answer {
    let _one = tasks.begins.lock().await;
    if let Some(id) = said_already(tasks, &settings.account, &message_id).await? {
        return shown(settings, tasks, &id).await;
    }
    let t = tasks.one(&settings.account, id).await?.ok_or(Not::Gone)?;
    let may = match &text {
        Some(_) => t.asks() || t.state == "ready",
        None => matches!(t.state.as_str(), "failed" | "stopped"),
    };
    if !may {
        return Err(Not::Moved);
    }
    free(settings, tasks, Some(&t.id)).await?;
    let lane = Arc::clone(&settings.talks);
    let place = lane.try_acquire_owned().map_err(|_| too_many())?;
    // One that nobody knows she has goes under its old number: her door takes that only once.
    let same = text.is_none() && t.run.is_none();
    let (n, message_id) = if same {
        (t.n, t.message_id.clone())
    } else {
        (t.n + 1, message_id)
    };
    let words = text.unwrap_or_else(|| t.words.clone());
    let begun = Followed::new(tasks, &t.id);
    let row = (t.id.clone(), n, message_id.clone(), words.clone());
    let saved = tasks
        .with(move |c| {
            let (tx, now) = (c.transaction()?, identity::now_ms());
            if !same {
                tx.execute("INSERT INTO turns(task_id,n,message_id,words,at) VALUES(?1,?2,?3,?4,?5)", params![row.0, row.1, row.2, row.3, now])?;
            }
            tx.execute(
                "UPDATE tasks SET state='sending',why=NULL,question=NULL,choices=NULL,result=NULL,cut=0,words_kept=1,stopping=0,lost_since=NULL,updated_at=?2 WHERE id=?1",
                params![row.0, now],
            )?;
            tx.commit()
        })
        .await;
    saved?;
    held(&tasks.seen).remove(&t.id);
    say(
        settings,
        begun,
        place,
        pass,
        (t.id.clone(), n),
        &message_id,
        &words,
    );
    shown(settings, tasks, &t.id).await
}

/// Works like the Stop of the talk. That he has pressed it is written down first: an answer that is found later was stopped.
async fn stop(settings: &Settings, tasks: &Arc<Tasks>, id: &str) -> Answer {
    let t = tasks.one(&settings.account, id).await?.ok_or(Not::Gone)?;
    if !t.with_her() {
        if !t.asks() {
            return Err(Not::Moved);
        }
        tasks
            .put(
                &t.id,
                t.n,
                Now {
                    state: "stopped",
                    ..Now::default()
                },
            )
            .await?;
        return shown(settings, tasks, &t.id).await;
    }
    let run = t
        .run
        .clone()
        .and_then(|r| Id::try_from(r).ok())
        .ok_or(Not::Moved)?;
    let which = t.id.clone();
    tasks
        .with(move |c| c.execute("UPDATE tasks SET stopping=1 WHERE id=?1", [which]))
        .await?;
    let _place = place(&settings.urgent).await?;
    match super::only(door::once(settings, Ask::new("stop", json!({"run": run}))).await?)? {
        Event::Stopping { .. } => shown(settings, tasks, &t.id).await,
        _ => Err(Refusal::Odd.into()),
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
        held(&tasks.followed).insert(id.to_owned());
        Followed {
            tasks: Arc::clone(tasks),
            id: id.to_owned(),
        }
    }
}

impl Drop for Followed {
    fn drop(&mut self) {
        held(&self.tasks.followed).remove(&self.id);
    }
}

/// What is saved goes to her now.
fn say(
    settings: &Settings,
    begun: Followed,
    place: tokio::sync::OwnedSemaphorePermit,
    pass: &Pass,
    (id, n): (String, i64),
    message_id: &str,
    words: &str,
) {
    let fields =
        json!({"pass": pass.secret(), "message_id": message_id, "text": framed(&id, n, words)});
    let (settings, ask) = (settings.clone(), Ask::new("send", fields));
    egress::spawn_in_context(async move {
        let _place = place;
        let since = Instant::now();
        let how = follow(&settings, &begun, n, ask).await;
        super::note("task", how, since);
    });
}

/// Reads her answer to its end and writes down how the task stands. A state that can't be written stays "sending" or
/// "working" in the file; nobody follows it then, so it is checked.
async fn follow(settings: &Settings, begun: &Followed, n: i64, ask: Ask) -> &'static str {
    let (tasks, id) = (&begun.tasks, begun.id.as_str());
    let until = Instant::now() + super::LONGEST_TALK;
    let (mut arrived, mut diary, mut asleep) = (false, false, false);
    let broke = |why: Refusal| async move {
        let word = why.word();
        let now = match &why {
            // She has it already: how it went, her door says.
            Refusal::Door {
                code: Code::AlreadySent,
                run: Some(run),
                ..
            } => {
                let _ = tasks.ran(id, n, run).await;
                Now {
                    state: "checking",
                    ..Now::default()
                }
            }
            // Her door said no before she had it.
            Refusal::Door { code, .. } if !matches!(code, Code::DoorFailed | Code::AlreadySent) => {
                Now {
                    state: "failed",
                    why: Some(code.word()),
                    ..Now::default()
                }
            }
            _ => Now {
                state: "checking",
                ..Now::default()
            },
        };
        let _ = tasks.put(id, n, now).await;
        word
    };
    let mut answer = match door::open(settings, ask).await {
        Ok(answer) => answer,
        Err(why) => return broke(why).await,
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
                return broke(Refusal::Door {
                    code,
                    retry_after,
                    run,
                    left,
                })
                .await
            }
            Ok(Event::Error { .. } | Event::End) | Err(_) => return broke(Refusal::Lost).await,
            Ok(event) => event,
        };
        let now = match event {
            Event::Accepted { run } | Event::Queued { run } => {
                arrived = true;
                let _ = tasks.ran(id, n, &run).await;
                Now {
                    state: "working",
                    ..Now::default()
                }
            }
            Event::Asleep { .. } => {
                asleep = true;
                Now {
                    state: "working",
                    why: Some("asleep"),
                    ..Now::default()
                }
            }
            Event::Approval(_) => Now {
                state: "needs_you",
                why: Some("approval"),
                ..Now::default()
            },
            Event::ApprovalOver { .. } => Now {
                state: "working",
                ..Now::default()
            },
            Event::Step { kind, .. } => {
                diary |= matches!(kind, Kind::Diary);
                if !std::mem::take(&mut asleep) {
                    continue;
                }
                Now {
                    state: "working",
                    ..Now::default()
                }
            }
            Event::Reply {
                result,
                text,
                cut,
                code,
                ..
            } => {
                let now = ended(&result, code, read(&text, cut), cut, !diary);
                let _ = tasks.put(id, n, now).await;
                return "ok";
            }
            _ => continue,
        };
        let _ = tasks.put(id, n, now).await;
    }
}

/// How a task stands after her reply.
fn ended(result: &Ending, code: Option<Why>, said: Said, cut: bool, keep: bool) -> Now<'static> {
    let with = |state, why, said| Now {
        state,
        why,
        said: Some(said),
        cut,
        keep,
    };
    let bare = |state, why| Now {
        state,
        why,
        ..Now::default()
    };
    match (result, code) {
        (Ending::Completed, _) if said.question.is_some() => {
            with("needs_you", Some("question"), said)
        }
        (Ending::Completed, _) => with("ready", None, said),
        (Ending::Stopped, _) => bare("stopped", None),
        (Ending::Failed, Some(Why::Limit)) => with(
            "ready",
            Some("limit"),
            Said {
                question: None,
                ..said
            },
        ),
        // She has it and answers later. Nobody reads along then, so it is checked.
        (Ending::Failed, Some(Why::Kept)) => bare("working", Some("kept")),
        (Ending::Failed, Some(Why::Away)) => bare("checking", None),
        (Ending::Failed, Some(Why::Model)) => bare("failed", Some("model")),
        (Ending::Failed, Some(Why::TooLong)) => bare("failed", Some("too_long")),
        (Ending::Failed, _) => bare("failed", Some("failed")),
    }
}

// ── When nobody read along ──

/// Asks her door how the tasks stand that nobody follows. `false`: she can't be reached, and what is shown is what was
/// written down. An unlock that her door doesn't know shows nothing.
async fn settle(
    settings: &Settings,
    tasks: &Arc<Tasks>,
    user: &str,
    pass: &Pass,
) -> Result<bool, Not> {
    use sha2::Digest;
    let print: [u8; 32] = sha2::Sha256::digest(pass.secret()).into();
    let whose = user.to_owned();
    let open = tasks
        .with(move |c| {
            let mut q = c.prepare(&format!("{TASK} AND (t.state IN ('sending','working','checking','needs_you') OR (t.words_kept=0 AND t.state='ready'))"))?;
            let all: rusqlite::Result<Vec<Task>> = q.query_map([whose], task)?.collect();
            all
        })
        .await?;
    let lost: Vec<&Task> = {
        let followed = held(&tasks.followed);
        open.iter()
            .filter(|t| t.with_her() && !followed.contains(&t.id))
            .collect()
    };
    let unread: Vec<&Task> = {
        let seen = held(&tasks.seen);
        let known = |t: &Task| seen.get(&t.id).is_some_and(|(n, ..)| *n == t.n);
        open.iter()
            .filter(|t| !t.with_her() && !t.words_kept && !known(t))
            .collect()
    };
    let known = held(&tasks.opened)
        .as_ref()
        .filter(|(p, _)| *p == print)
        .map(|(_, at)| *at);
    if lost.is_empty() && unread.is_empty() && known.is_some_and(|at| at.elapsed() < FRESH) {
        return Ok(true);
    }
    let _place = place(&settings.shorts).await?;
    let asked = door::once(settings, Ask::new("status", json!({"pass": pass.secret()}))).await;
    let (runs, waiting, approval) = match asked.and_then(super::only) {
        Ok(Event::State {
            unlocked: true,
            runs,
            waiting,
            approval,
            ..
        }) => (runs, waiting.unwrap_or_default(), approval),
        Ok(Event::State { .. }) => {
            *held(&tasks.opened) = None;
            return Err(Refusal::code(Code::Locked).into());
        }
        Ok(_) => return Err(Refusal::Odd.into()),
        Err(_) if known.is_some() => return Ok(false),
        Err(why) => return Err(why.into()),
    };
    *held(&tasks.opened) = Some((print, Instant::now()));
    let mut past = None;
    for t in lost {
        let waits = waiting.iter().find(|w| w.is(&t.message_id));
        let mut run = t.run.clone().and_then(|r| Id::try_from(r).ok());
        if let (None, Some(w)) = (&run, waits) {
            tasks.ran(&t.id, t.n, w.run()).await?;
            run = Some(w.run().clone());
        }
        if waits.is_some() || run.as_ref().is_some_and(|r| runs.contains(r)) {
            let asks = approval
                .as_ref()
                .is_some_and(|a| Some(a.run()) == run.as_ref());
            let now = if asks {
                ("needs_you", Some("approval"))
            } else {
                ("working", None)
            };
            if (t.state.as_str(), t.why.as_deref()) != now {
                tasks
                    .put(
                        &t.id,
                        t.n,
                        Now {
                            state: now.0,
                            why: now.1,
                            ..Now::default()
                        },
                    )
                    .await?;
            }
            continue;
        }
        let found = find(settings, pass, &mut past, t).await;
        let found = match found {
            Ok(found) => found,
            Err(_) => return Ok(false),
        };
        match found {
            Found::Answer(..) if t.stopping => {
                tasks
                    .put(
                        &t.id,
                        t.n,
                        Now {
                            state: "stopped",
                            ..Now::default()
                        },
                    )
                    .await?
            }
            Found::Answer(said, cut) => {
                let now = ended(&Ending::Completed, None, said, cut, false);
                tasks.put(&t.id, t.n, now).await?;
            }
            // She has begun with it, and the app went before it knew the run: it is the one that doesn't wait.
            Found::NoAnswer
                if run.is_none() && runs.iter().any(|r| !waiting.iter().any(|w| w.run() == r)) =>
            {
                let mut begun = runs
                    .iter()
                    .filter(|r| !waiting.iter().any(|w| w.run() == *r));
                if let (Some(only), None) = (begun.next(), begun.next()) {
                    tasks.ran(&t.id, t.n, only).await?;
                }
                tasks
                    .put(
                        &t.id,
                        t.n,
                        Now {
                            state: "working",
                            ..Now::default()
                        },
                    )
                    .await?;
            }
            _ if t.stopping => {
                tasks
                    .put(
                        &t.id,
                        t.n,
                        Now {
                            state: "stopped",
                            ..Now::default()
                        },
                    )
                    .await?
            }
            // What a broken line hid can be in the history a little later. After that nobody knows, and it says so.
            _ => {
                let (now, id) = (identity::now_ms(), t.id.clone());
                let wait = i64::try_from(settings.silence.as_millis()).unwrap_or(45_000) * 4;
                if t.lost_since.is_some_and(|since| now - since > wait) {
                    tasks
                        .put(
                            &t.id,
                            t.n,
                            Now {
                                state: "failed",
                                why: Some("unknown"),
                                ..Now::default()
                            },
                        )
                        .await?;
                } else {
                    tasks
                        .with(move |c| c.execute("UPDATE tasks SET state='checking',why=NULL,lost_since=coalesce(lost_since,?2) WHERE id=?1", params![id, now]))
                        .await?;
                }
            }
        }
    }
    for t in unread {
        if let Ok(Found::Answer(said, cut)) = find(settings, pass, &mut past, t).await {
            held(&tasks.seen).insert(t.id.clone(), (t.n, said, cut));
        }
    }
    Ok(true)
}

enum Found {
    Answer(Said, bool),
    /// His message is there and nothing of hers answers it.
    NoAnswer,
    Nothing,
}

/// The newest messages, oldest first: whether it is his, the text, whether that is only its start.
type Past = Vec<(bool, String, bool)>;

/// Looks for his message of this task and what she said right after it. A message of his in between belongs to something
/// else, so what comes after that is not taken for the answer.
async fn find(
    settings: &Settings,
    pass: &Pass,
    past: &mut Option<Past>,
    t: &Task,
) -> Result<Found, Refusal> {
    if past.is_none() {
        *past = Some(history(settings, pass).await?);
    }
    let start = head(&t.id, t.n);
    let mut from = past
        .iter()
        .flatten()
        .skip_while(|(his, text, _)| !(*his && text.starts_with(&start)));
    if from.next().is_none() {
        return Ok(Found::Nothing);
    }
    Ok(match from.next() {
        Some((false, text, cut)) => Found::Answer(read(text, *cut), *cut),
        _ => Found::NoAnswer,
    })
}

async fn history(settings: &Settings, pass: &Pass) -> Result<Past, Refusal> {
    let (mut all, mut before): (Past, Option<Id>) = (Vec::new(), None);
    for _ in 0..PAGES {
        let mut fields = json!({"pass": pass.secret(), "limit": 100});
        if let (Some(before), Some(o)) = (&before, fields.as_object_mut()) {
            o.insert("before".into(), json!(before));
        }
        let (mut page, mut older) = (Vec::new(), None);
        for event in door::once(settings, Ask::new("history", fields)).await? {
            match event {
                // What she began herself answers nothing.
                Event::Message {
                    began: Some(true), ..
                } => {}
                Event::Message { who, text, cut, .. } => {
                    page.push((matches!(who, Who::Him), text, cut))
                }
                Event::Page { older: o } => older = o,
                _ => return Err(Refusal::Odd),
            }
        }
        page.append(&mut all);
        all = page;
        before = older;
        if before.is_none() {
            break;
        }
    }
    Ok(all)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const T: &str = "e2b1c3d4-2222-4a5b-8c6d-7e8f9a0b1c04";

    fn asks(text: &str) -> Option<(String, Vec<String>)> {
        read(text, false).question
    }

    #[test]
    fn a_question_is_only_the_exact_last_block() {
        let good = "Two ways.\n\nTASK-QUESTION: Which one?\n- The short one\n- The long one\n";
        assert_eq!(
            read(good, false),
            Said {
                text: "Two ways.".into(),
                question: Some((
                    "Which one?".into(),
                    vec!["The short one".into(), "The long one".into()]
                ))
            }
        );
        assert_eq!(
            asks("TASK-QUESTION: Which color?"),
            Some(("Which color?".into(), vec![]))
        );
        for bad in [
            "TASK-QUESTION:",
            "TASK-QUESTION:   \n- a",
            "TASK-QUESTION: Which?\n- a\n- b\n- c\n- d",
            "TASK-QUESTION: Which?\n- a\nand more words",
            "TASK-QUESTION: Which?\n* a",
            "TASK-QUESTION: One?\nTASK-QUESTION: Two?",
            "I would write TASK-QUESTION: Which?",
            "task-question: Which?",
            "- a\n- b",
        ] {
            assert_eq!(asks(bad), None, "{bad}");
            assert_eq!(read(bad, false).text, bad.trim());
        }
        assert_eq!(asks(&format!("TASK-QUESTION: {}", "x".repeat(301))), None);
        assert_eq!(
            asks(&format!("TASK-QUESTION: Which?\n- {}", "x".repeat(81))),
            None
        );
        // Only its start came: what ends there isn't her end.
        assert_eq!(read(good, true).question, None);
    }

    #[test]
    fn his_words_come_out_of_the_frame_as_they_went_in() {
        for words in ["Plan the weekend", "a\n\n[Noevia: b", "]\n x"] {
            let sent = framed(T, 3, words);
            assert_eq!(unframed(&sent, false), Some(words));
            assert!(sent.starts_with(&head(T, 3)) && !sent.starts_with(&head(T, 30)));
        }
        assert_eq!(unframed("Plan the weekend", false), None);
        assert_eq!(unframed("[Noevia task 1 1]\nPlan", false), None);
        let sent = framed(T, 1, "Plan");
        assert_eq!(
            unframed(sent.get(..sent.len() - 9).unwrap(), true),
            Some("Plan")
        );
        assert_eq!(
            for_talk("Hi.\nTASK-QUESTION: Which?\n- a\n- b".into(), false),
            "Hi.\n\nWhich?\n\n- a\n- b"
        );
        assert_eq!(for_talk("Hi.".into(), false), "Hi.");
    }
}
