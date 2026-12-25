//! Messages that wait for their turn in a chain of tasks (code goes on, step B1). They wait on the
//! server, in one small file per chain beside the journals, so they run with the page closed and after
//! a restart, each of them once.
//!
//! Whether the next one may run is never stored as a state: it is read from the chain's last task each
//! time ([`held`]). After a stop, a failure or a no the queue holds until the person says to go on, and
//! that word is for that one task only. The host runs what is due ([`Service::queue_next`],
//! [`Service::queue_answer`]) with the rights that hold at that moment, and starts it like any message;
//! the message's own number keeps a second start from making a second task.
//!
//! A message for the running turn ("now", step B2) goes through the queue as well: it is written down with
//! the task it was given to before the agent gets it, and leaves the queue only when that task's journal
//! says it was read ([`Service::settle`]). One that came too late is the next message; one that a stop
//! overtook waits, whole, until the person takes it back or sends it again.
//!
//! What a person wrote is never dropped without them: the clean-up leaves a chain with waiting messages
//! alone, messages whose tasks are gone all the same are kept and shown (`chain_gone`), and a file that
//! cannot be read is not written over.

use super::{chain_of, coded, fail, first_answer, message_id, refused, s, text_of, Service, Tenant};
use crate::executor::Fail;
use code_workspace::git::js_trim;
use js_json::{js_len, wtf16, JValue};
use server_projects::task_journals::{terminal, valid_id, Job};
use std::path::{Path, PathBuf};
use std::sync::PoisonError;

const UNREADABLE: &str = "The waiting messages of this task cannot be read right now.";
/// The most messages that wait in one chain.
pub const MAX_QUEUED: usize = 10;
/// What of a message's body is kept for its start.
const KEPT: [&str; 8] = [
    "repository",
    "prompt",
    "capabilities",
    "domains",
    "harness",
    "model",
    "clientSentAt",
    "clientTimeZone",
];

/// One message whose turn it is.
#[derive(Debug, Clone)]
pub struct Due {
    pub project_id: String,
    pub chain: String,
    pub message_id: String,
    /// The start's body, as the page would send it.
    pub body: JValue,
}

/// What became of a [`Due`] start.
pub enum Ran {
    Started,
    /// The Diary lock is on: it waits, and is tried again.
    Locked,
    Refused(Fail),
}

/// On a message: the task whose running turn it was given to.
const GIVEN: &str = "now";
/// On a message: it came too late for the turn it was meant for.
const LATE: &str = "late";
/// On a message: it was given to a turn that was stopped before it was read.
const NOT_READ: &str = "notRead";

/// Takes the marks of an earlier "now" off a message and puts `mark` on it.
fn marked(message: JValue, mark: Option<(&str, JValue)>) -> JValue {
    let mut items = match message {
        JValue::Obj(items) => items,
        _ => Vec::new(),
    };
    items.retain(|(k, _)| ![GIVEN, LATE, NOT_READ].contains(&k.as_str()));
    items.extend(mark.map(|(k, v)| (k.to_string(), v)));
    JValue::Obj(items)
}

fn has(message: &JValue, mark: &str) -> bool {
    message.get(mark).truthy()
}

/// A chain's file.
struct Queue {
    project_id: String,
    messages: Vec<JValue>,
    /// The person said to go on although this last task was stopped, failed or was declined.
    go_on: Option<String>,
    start_fresh: bool,
    /// `{ task, code, error }`: the start after this last task was refused.
    refused: JValue,
    locked: bool,
}

fn list(v: &JValue) -> Vec<JValue> {
    match v {
        JValue::Arr(items) => items.clone(),
        _ => Vec::new(),
    }
}

impl Queue {
    fn empty(project_id: &str) -> Queue {
        Queue {
            project_id: project_id.to_string(),
            messages: Vec::new(),
            go_on: None,
            start_fresh: false,
            refused: JValue::Null,
            locked: false,
        }
    }

    /// `Ok(None)`: there is none. A file that is there and cannot be read is an error, not an empty queue.
    fn read(file: &Path) -> Result<Option<Queue>, Fail> {
        let text = match std::fs::read_to_string(file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            read => read.ok(),
        };
        let queue = text.and_then(|text| Queue::parse(&text));
        queue.map(Some).ok_or_else(|| fail(503, UNREADABLE))
    }

    fn parse(text: &str) -> Option<Queue> {
        let v = wtf16::parse(text).ok()?;
        Some(Queue {
            project_id: v.get("projectId").as_str()?.to_string(),
            messages: list(v.get("messages")),
            go_on: v.get("goOn").as_str().map(str::to_string),
            start_fresh: v.get("startFresh").as_bool() == Some(true),
            refused: v.get("refused").clone(),
            locked: v.get("locked").as_bool() == Some(true),
        })
    }

    /// Written whole beside the old one and moved over it; an empty queue has no file.
    fn write(&self, file: &Path) -> Result<(), Fail> {
        let broken = |_| fail(503, "The message could not be kept. Try again shortly.");
        if self.messages.is_empty() {
            return match std::fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(broken(e)),
                _ => Ok(()),
            };
        }
        let v = JValue::obj([
            ("projectId", s(&self.project_id)),
            ("messages", JValue::Arr(self.messages.clone())),
            ("goOn", self.go_on.as_deref().map_or(JValue::Null, s)),
            ("startFresh", JValue::Bool(self.start_fresh)),
            ("refused", self.refused.clone()),
            ("locked", JValue::Bool(self.locked)),
        ]);
        let text = wtf16::stringify(&v).unwrap_or_default();
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(broken)?;
        }
        let next = file.with_extension("next");
        let written = (|| {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut out = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&next)?;
            out.write_all(text.as_bytes())?;
            out.sync_all()?;
            std::fs::rename(&next, file)
        })();
        written.map_err(broken)
    }

    /// Other words, and other permissions where the body names them. `was` is the text the page changed:
    /// when it is another by now, somebody else changed it first.
    fn change(&mut self, at: usize, body: &JValue) -> Result<JValue, Fail> {
        let text = said(body)?;
        let Some(JValue::Obj(items)) = self.messages.get_mut(at) else {
            return Err(fail(404, "This message is not waiting."));
        };
        let now = items.iter().find(|(k, _)| k == "prompt").map(|(_, v)| v);
        let was = body.get("was");
        if !was.is_nullish() && now != Some(was) {
            let message = shown(&JValue::Obj(items.clone()), None, at);
            return Err(Fail {
                result: JValue::obj([("code", s("changed")), ("message", message)]),
                ..fail(409, "This message was changed on another device.")
            });
        }
        wtf16::set(items, "prompt", s(&text));
        for key in ["capabilities", "domains"] {
            if matches!(body.get(key), JValue::Arr(_)) {
                wtf16::set(items, key, body.get(key).clone());
            }
        }
        let message = shown(&JValue::Obj(items.clone()), None, at);
        Ok(JValue::obj([("message", message)]))
    }

    /// How many the running turn has: they stand first, and wait for no turn of their own.
    fn given(&self) -> usize {
        self.messages.iter().filter(|m| has(m, GIVEN)).count()
    }

    fn at(&self, id: &str) -> Option<usize> {
        self.messages
            .iter()
            .position(|m| m.get("messageId").as_str() == Some(id))
    }
}

/// Why nothing goes on by itself after `last`: the word the page gets, none when it does.
fn held(queue: &Queue, last: &Job) -> Option<String> {
    if !terminal(&last.status) {
        let asks = last.status.as_str() == Some("waiting_approval");
        return asks.then(|| "question".to_string());
    }
    let id = last.id.as_str().unwrap_or("");
    if queue.go_on.as_deref() != Some(id) {
        if queue.refused.get("task").as_str() == Some(id) {
            return queue.refused.get("code").as_str().map(str::to_string);
        }
        let review = last.result.get("review");
        let why = match last.status.as_str() {
            Some("cancelled") => Some("stopped"),
            Some("failed" | "interrupted") => Some("failed"),
            // A task that had nothing to accept asked nobody.
            _ if review.get("accepted").as_bool() == Some(false)
                && review.get("decision").as_str() != Some("none") =>
            {
                Some("declined")
            }
            _ => None,
        };
        if let Some(why) = why {
            return Some(why.to_string());
        }
    }
    queue.locked.then(|| "locked".to_string())
}

/// The message whose turn is next. One that a stop overtook never gets one by itself.
fn next_of(queue: &Queue) -> Option<&JValue> {
    let mut all = queue.messages.iter();
    all.find(|m| !has(m, GIVEN) && !has(m, NOT_READ))
}

/// Why nothing goes on by itself, also where the chain cannot be followed, and the sentence for it.
fn why_of(queue: &Queue, last: &Result<Job, Fail>) -> (Option<String>, JValue) {
    match last {
        Ok(last) => {
            let left = || (queue.messages.len() > queue.given()).then(|| "not_read".to_string());
            let why = held(queue, last).or_else(|| match next_of(queue) {
                Some(_) => None,
                None => left(),
            });
            let error = match why.as_deref() {
                Some("refused") => queue.refused.get("error").clone(),
                _ => JValue::Null,
            };
            (why, error)
        }
        Err(e) => {
            let gone = e.status == Some(404);
            let why = if gone { "chain_gone" } else { "refused" };
            (Some(why.to_string()), if gone { JValue::Null } else { s(&e.message) })
        }
    }
}

/// Whether messages wait in the chain `chain`, or something is there that cannot be read: the clean-up
/// then leaves its tasks alone.
pub(super) fn waits_in(dir: &str, chain: &str) -> bool {
    Service::queue_dir(dir).join(format!("{chain}.json")).exists()
}

impl Service {
    fn queue_dir(dir: &str) -> PathBuf {
        Path::new(dir).join("code-queue")
    }

    /// The chain a request names by any of its tasks: its id and its last task.
    fn queue_chain(tenant: &Tenant, project: &str, task: &JValue) -> Result<(String, Job), Fail> {
        let task = task.as_str().filter(|id| valid_id(id));
        let task = task.ok_or_else(|| fail(404, "Task not found"))?;
        let chain = chain_of(tenant, task, project)?;
        let first = chain.first().and_then(|j| j.id.as_str());
        let first = first.unwrap_or("").to_string();
        match chain.last() {
            Some(last) if valid_id(&first) => Ok((first, last.clone())),
            _ => Err(fail(404, "Task not found")),
        }
    }

    /// The queue `task` belongs to, by any task of the chain. The last task is an `Err` when the chain
    /// cannot be followed: its messages can still be read and taken back.
    fn queue_of(
        &self,
        tenant: &Tenant,
        dir: &str,
        project: &str,
        task: &JValue,
    ) -> Result<(String, PathBuf, Queue, Result<Job, Fail>), Fail> {
        let (chain, last) = match Self::queue_chain(tenant, project, task) {
            Ok((chain, last)) => (chain, Ok(last)),
            Err(e) => {
                let Some(id) = task.as_str().filter(|id| valid_id(id)) else {
                    return Err(e);
                };
                let named = match tenant.store.get(id) {
                    Ok(Some(job)) => job.chain,
                    _ => None,
                };
                (named.unwrap_or_else(|| id.to_string()), Err(e))
            }
        };
        let file = Self::queue_dir(dir).join(format!("{chain}.json"));
        let mut queue = Queue::read(&file)?;
        if let Some(queue) = &mut queue {
            Self::settle(tenant, queue);
        }
        match (queue, last) {
            (Some(queue), last) if queue.project_id == project => Ok((chain, file, queue, last)),
            (None, Ok(last)) => Ok((chain, file, Queue::empty(project), Ok(last))),
            (_, Err(e)) => Err(e),
            _ => Err(fail(404, "Task not found")),
        }
    }

    /// What became of the messages given to a running turn, once it is known: read ones are gone from here
    /// (they are in the task), late ones are next, and those a stop overtook wait for the person. It says
    /// whether anything changed; asked again, it finds the same.
    fn settle(tenant: &Tenant, queue: &mut Queue) -> bool {
        let mut changed = false;
        for message in std::mem::take(&mut queue.messages) {
            let (Some(task), Some(id)) =
                (message.get(GIVEN).as_str(), message.get("messageId").as_str())
            else {
                queue.messages.push(message);
                continue;
            };
            let job = tenant.store.get(task).ok().flatten();
            let mine = |m: &&JValue| m.get("messageId").as_str() == Some(id);
            let known = job.as_ref().and_then(|job| job.added.iter().find(mine));
            if known.is_some_and(|m| m.get("state").as_str() == Some("read")) {
                changed = true;
                continue;
            }
            let mark = match &job {
                Some(job) if !terminal(&job.status) => {
                    let has_it = known.is_some() || tenant.executor.has_unread(task, id);
                    if has_it && tenant.executor.is_live(task) {
                        queue.messages.push(message);
                        continue;
                    }
                    LATE
                }
                Some(job) if job.status.as_str() != Some("cancelled") => LATE,
                // Stopped; or nobody can say whether it was read, so he does.
                _ => NOT_READ,
            };
            changed = true;
            let message = marked(message, Some((mark, JValue::Bool(true))));
            queue.messages.push(message);
        }
        changed
    }

    /// The task of the chain that took this message while it ran, and its word on it.
    fn taken(tenant: &Tenant, project: &str, task: &JValue, id: &str) -> Option<(JValue, JValue)> {
        let chain = chain_of(tenant, task.as_str()?, project).ok()?;
        chain.iter().rev().find_map(|job| {
            let mut added = job.added.iter();
            let message = added.find(|m| m.get("messageId").as_str() == Some(id))?;
            Some((job.id.clone(), message.clone()))
        })
    }

    /// `body.queue` = `now`: the message goes into the chain's running turn. A new one, or one that waits.
    /// Where no turn takes it (any more) it is the next message, and the answer says so. The host lets it
    /// through the same gate as a start.
    pub fn queue_now(&self, dir: &str, project_id: &str, body: &JValue) -> Result<JValue, Fail> {
        let tenant = self.tenant(dir)?;
        let lock = self.queue_lock();
        let (chain, file, mut queue, last) =
            self.queue_of(&tenant, dir, project_id, body.get("continues"))?;
        let last = last?;
        let id = message_id(body)?.ok_or_else(|| fail(400, "This message has no number."))?;
        let given = |task: &JValue, state: &str, at: &JValue, already: bool| {
            let mut out = vec![
                ("chain", s(&chain)),
                ("messageId", s(&id)),
                ("taskId", task.clone()),
                ("state", s(state)),
                ("at", or_null(at)),
            ];
            if already {
                out.push(("already", JValue::Bool(true)));
            }
            JValue::obj(out)
        };
        if let Some(job) = tenant.store.of_message(project_id, &id).map_err(refused)? {
            return Ok(first_answer(&tenant, &job));
        }
        if let Some((task, m)) = Self::taken(&tenant, project_id, &last.id, &id) {
            let state = m.get("state").as_str().unwrap_or("added");
            return Ok(given(&task, state, m.get("at"), true));
        }
        if self.queue_runs(dir, &chain, &id) {
            return Err(begun(JValue::Null));
        }
        let message = match queue.at(&id).map(|at| queue.messages.remove(at)) {
            Some(m) if has(&m, GIVEN) => {
                return Ok(given(m.get(GIVEN), "added", &JValue::Null, true));
            }
            Some(m) => m,
            None => self.fresh(&queue, &id, body)?,
        };
        let task = last.id.as_str().unwrap_or("").to_string();
        let text = message.get("prompt").as_str().unwrap_or("").to_string();
        let takes = Self::turn_takes(&tenant, &task);
        let mark = if takes {
            (GIVEN, s(&task))
        } else {
            (LATE, JValue::Bool(true))
        };
        // On file before the agent has it: whatever ends now, his words are here.
        let place = queue.given();
        queue.messages.insert(place, marked(message, Some(mark)));
        queue.write(&file)?;
        // The agent's answer takes its time; other chains go on meanwhile.
        drop(lock);
        if takes {
            if let Some(at) = tenant.executor.steer(&task, &id, &text) {
                self.changed();
                return Ok(given(&last.id, "added", &s(&at), false));
            }
        }
        let _held = self.queue_lock();
        if let Some(mut queue) = Queue::read(&file)? {
            if let Some(at) = queue.at(&id).filter(|_| takes) {
                let message = queue.messages.remove(at);
                let mark = if has(&message, GIVEN) {
                    marked(message, Some((LATE, JValue::Bool(true))))
                } else {
                    message
                };
                queue.messages.insert(at, mark);
                queue.write(&file)?;
            }
        }
        self.changed();
        let (_, _, queue, last) = self.queue_of(&tenant, dir, project_id, &last.id)?;
        let why = why_of(&queue, &last).0;
        let place = queue.at(&id).unwrap_or(0).saturating_sub(queue.given());
        Ok(JValue::obj([
            ("chain", s(&chain)),
            ("messageId", s(&id)),
            ("state", s(if why.is_some() { "held" } else { "waiting" })),
            ("held", why.as_deref().map_or(JValue::Null, s)),
            ("position", JValue::Num((place + 1) as f64)),
            ("late", JValue::Bool(true)),
        ]))
    }

    /// `body.queue`: `add`, `change`, `move`, `remove` or `go_on`, for the chain that `continues` is in.
    pub fn queue(&self, dir: &str, project_id: &str, body: &JValue) -> Result<JValue, Fail> {
        let tenant = self.tenant(dir)?;
        let lock = self.queue_lock();
        let (chain, file, mut queue, last) =
            self.queue_of(&tenant, dir, project_id, body.get("continues"))?;
        let answer = match body.get("queue").as_str() {
            Some("add") => {
                let last = last?;
                self.queue_add(&tenant, project_id, &chain, &mut queue, &last, body)?
            }
            Some(what @ ("change" | "move" | "remove")) => {
                let id = message_id(body)?.ok_or_else(|| fail(400, "Which message?"))?;
                let at = self.queue_place(&tenant, dir, project_id, &chain, &queue, &id)?;
                match what {
                    "change" => queue.change(at, body)?,
                    "remove" => {
                        JValue::obj([("message", shown(&queue.messages.remove(at), None, at))])
                    }
                    _ => {
                        let to = body.get("position").as_num().filter(|n| *n >= 1.0);
                        let to = to.ok_or_else(|| fail(400, "Where to?"))? as usize - 1;
                        let message = queue.messages.remove(at);
                        // The places he sees begin after what the running turn has.
                        let given = queue.given();
                        let to = to.saturating_add(given);
                        // Nothing goes before the one that is being started.
                        let first = queue.messages.get(given);
                        let runs = first.and_then(|m| m.get("messageId").as_str());
                        let least = runs.is_some_and(|id| self.queue_runs(dir, &chain, id));
                        let to = to.max(given + usize::from(least)).min(queue.messages.len());
                        queue.messages.insert(to, message);
                        let view = self.queue_shown(dir, &chain, &queue, &last);
                        JValue::obj([("queue", view)])
                    }
                }
            }
            Some("go_on") => {
                let last = last?;
                let why = held(&queue, &last).filter(|w| w != "question" && w != "locked");
                if queue.messages.is_empty() || why.is_none() {
                    return Err(coded("not_held", "Nothing is held here."));
                }
                queue.go_on = last.id.as_str().map(str::to_string);
                queue.start_fresh = *body.get("startFresh") == JValue::Bool(true);
                queue.refused = JValue::Null;
                JValue::obj([("ok", JValue::Bool(true))])
            }
            _ => return Err(fail(400, "Unknown queue request.")),
        };
        queue.write(&file)?;
        drop(lock);
        self.changed();
        Ok(answer)
    }

    /// Where the message waits. One that has begun is refused with the task that took it, or none while
    /// that is being made.
    fn queue_place(
        &self,
        tenant: &Tenant,
        dir: &str,
        project_id: &str,
        chain: &str,
        queue: &Queue,
        id: &str,
    ) -> Result<usize, Fail> {
        // The task may be there while the queue does not know it yet (a restart in between).
        if let Some(job) = tenant.store.of_message(project_id, id).map_err(refused)? {
            return Err(begun(job.id));
        }
        if self.queue_runs(dir, chain, id) {
            return Err(begun(JValue::Null));
        }
        let place = queue.at(id);
        let given = place.and_then(|at| queue.messages.get(at));
        if let Some(message) = given.filter(|m| has(m, GIVEN)) {
            return Err(begun(message.get(GIVEN).clone()));
        }
        if place.is_none() {
            if let Some((task, _)) = Self::taken(tenant, project_id, &s(chain), id) {
                return Err(begun(task));
            }
        }
        place.ok_or_else(|| Fail {
            result: JValue::obj([("code", s("not_found"))]),
            ..fail(404, "This message is not waiting.")
        })
    }

    fn queue_add(
        &self,
        tenant: &Tenant,
        project_id: &str,
        chain: &str,
        queue: &mut Queue,
        last: &Job,
        body: &JValue,
    ) -> Result<JValue, Fail> {
        let id = message_id(body)?.ok_or_else(|| fail(400, "This message has no number."))?;
        if let Some(job) = tenant.store.of_message(project_id, &id).map_err(refused)? {
            return Ok(first_answer(tenant, &job));
        }
        if let Some((task, m)) = Self::taken(tenant, project_id, &last.id, &id) {
            return Ok(JValue::obj([
                ("chain", s(chain)),
                ("messageId", s(&id)),
                ("taskId", task),
                ("state", m.get("state").clone()),
                ("already", JValue::Bool(true)),
            ]));
        }
        // Sent again after a stop overtook it: it is a message like any other now.
        if let Some(at) = queue.at(&id).filter(|at| {
            queue.messages.get(*at).is_some_and(|m| has(m, NOT_READ))
        }) {
            queue.messages.remove(at);
        }
        let given = queue.given();
        let why = held(queue, last);
        let answer = |at: usize, already: bool| {
            let mut out = vec![
                ("chain", s(chain)),
                ("messageId", s(&id)),
                ("state", s(if why.is_some() { "held" } else { "waiting" })),
                ("held", why.as_deref().map_or(JValue::Null, s)),
                ("position", JValue::Num((at.saturating_sub(given) + 1) as f64)),
            ];
            if already {
                out.push(("already", JValue::Bool(true)));
            }
            JValue::obj(out)
        };
        if let Some(at) = queue.at(&id) {
            return Ok(answer(at, true));
        }
        let message = self.fresh(queue, &id, body)?;
        queue.messages.push(message);
        Ok(answer(queue.messages.len() - 1, false))
    }

    /// A message that is not in the queue yet, as it is kept there.
    fn fresh(&self, queue: &Queue, id: &str, body: &JValue) -> Result<JValue, Fail> {
        if text_of(body.get("promptPreparation")) == "planner" {
            return Err(coded(
                "planned",
                "A planned task cannot go on from an earlier one yet.",
            ));
        }
        if queue.messages.len() >= MAX_QUEUED {
            return Err(coded("queue_full", "Ten messages wait here already."));
        }
        let text = said(body)?;
        let mut kept: Vec<(String, JValue)> = KEPT
            .iter()
            .filter(|k| !body.get(k).is_nullish())
            .map(|k| (k.to_string(), body.get(k).clone()))
            .collect();
        wtf16::set(&mut kept, "prompt", s(&text));
        wtf16::set(&mut kept, "messageId", s(id));
        wtf16::set(&mut kept, "at", JValue::Num((self.options.now)()));
        Ok(JValue::Obj(kept))
    }

    /// `{ held, error?, messages }` of the chain `chain` (the id of its first task).
    pub fn queue_view(&self, dir: &str, project_id: &str, chain: &str) -> JValue {
        let Ok(tenant) = self.tenant(dir) else {
            return self.queue_shown(dir, chain, &Queue::empty(project_id), &Err(fail(503, UNREADABLE)));
        };
        let _held = self.queue_lock();
        match self.queue_of(&tenant, dir, project_id, &s(chain)) {
            Ok((_, _, queue, last)) => self.queue_shown(dir, chain, &queue, &last),
            Err(e) if e.status == Some(503) => {
                self.queue_shown(dir, chain, &Queue::empty(project_id), &Err(e))
            }
            Err(_) => JValue::obj([
                ("held", JValue::Null),
                ("messages", JValue::Arr(Vec::new())),
            ]),
        }
    }

    fn queue_shown(
        &self,
        dir: &str,
        chain: &str,
        queue: &Queue,
        last: &Result<Job, Fail>,
    ) -> JValue {
        let (why, error) = why_of(queue, last);
        let messages = queue
            .messages
            .iter()
            // The running turn has those: the task shows them.
            .filter(|m| !has(m, GIVEN))
            .enumerate()
            .map(|(at, m)| {
                let id = m.get("messageId").as_str().unwrap_or("");
                let state = if has(m, NOT_READ) {
                    "not_read"
                } else if self.queue_runs(dir, chain, id) {
                    "running"
                } else if why.is_some() {
                    "held"
                } else {
                    "waiting"
                };
                shown(m, Some(state), at)
            })
            .collect();
        let mut out = vec![
            ("held", why.as_deref().map_or(JValue::Null, s)),
            ("messages", JValue::Arr(messages)),
        ];
        if error.as_str().is_some() {
            out.push(("error", error));
        }
        JValue::obj(out)
    }

    /// For the lists: each chain of the account that has waiting messages, how many, and why they are
    /// held.
    pub fn queue_counts(&self, dir: &str) -> Vec<(String, usize, Option<String>)> {
        let Ok(tenant) = self.tenant(dir) else {
            return Vec::new();
        };
        let _held = self.queue_lock();
        queue_files(dir)
            .into_iter()
            .filter_map(|(chain, file)| {
                let mut queue = Queue::read(&file).ok()??;
                Self::settle(&tenant, &mut queue);
                let last = Self::queue_chain(&tenant, &queue.project_id, &s(&chain));
                let why = why_of(&queue, &last.map(|(_, last)| last)).0;
                let waiting = queue.messages.len() - queue.given();
                (waiting > 0).then_some((chain, waiting, why))
            })
            .collect()
    }

    /// The project's messages whose tasks are gone: no task shows them, so the project does.
    pub fn queues_left(&self, dir: &str, project_id: &str) -> Vec<JValue> {
        let Ok(tenant) = self.tenant(dir) else {
            return Vec::new();
        };
        let _held = self.queue_lock();
        let mut left = Vec::new();
        for (chain, file) in queue_files(dir) {
            let Ok(Some(mut queue)) = Queue::read(&file) else {
                continue;
            };
            Self::settle(&tenant, &mut queue);
            let last = Self::queue_chain(&tenant, project_id, &s(&chain)).map(|(_, last)| last);
            if queue.project_id == project_id && last.as_ref().is_err_and(|e| e.status == Some(404)) {
                let mut view = self.queue_shown(dir, &chain, &queue, &last);
                if let JValue::Obj(items) = &mut view {
                    items.push(("chain".into(), s(&chain)));
                }
                left.push(view);
            }
        }
        left
    }

    /// The messages whose turn it is, at most one per chain; each counts as running until
    /// [`Service::queue_answer`].
    pub fn queue_next(&self, dir: &str) -> Vec<Due> {
        let Ok(tenant) = self.tenant(dir) else {
            return Vec::new();
        };
        let _held = self.queue_lock();
        let mut due = Vec::new();
        for (chain, file) in queue_files(dir) {
            let Ok(Some(mut queue)) = Queue::read(&file) else {
                continue;
            };
            if Self::settle(&tenant, &mut queue) {
                // Not written now, it is found the same way at the next look.
                let _ = queue.write(&file);
            }
            // Tasks that are gone or cannot be read: the messages stay for the person to take back.
            let Ok((_, last)) = Self::queue_chain(&tenant, &queue.project_id, &s(&chain)) else {
                continue;
            };
            let ready = terminal(&last.status)
                && matches!(held(&queue, &last).as_deref(), None | Some("locked"));
            let Some(first) = next_of(&queue).filter(|_| ready) else {
                continue;
            };
            let id = first.get("messageId").as_str().unwrap_or("").to_string();
            if !self.queue_begin(dir, &chain, &id) {
                continue;
            }
            let mut body = match first {
                JValue::Obj(items) => items.clone(),
                _ => Vec::new(),
            };
            wtf16::set(&mut body, "continues", last.id.clone());
            let lifted = queue.go_on.as_deref() == last.id.as_str();
            let fresh = JValue::Bool(lifted && queue.start_fresh);
            wtf16::set(&mut body, "startFresh", fresh);
            due.push(Due {
                project_id: queue.project_id.clone(),
                chain,
                message_id: id,
                body: JValue::Obj(body),
            });
        }
        due
    }

    /// What became of `due`'s start: gone from the queue once its task exists, else back in it.
    pub fn queue_answer(&self, dir: &str, due: &Due, ran: Ran) {
        let _held = self.queue_lock();
        self.queue_end(dir, &due.chain);
        let file = Self::queue_dir(dir).join(format!("{}.json", due.chain));
        let Ok(Some(mut queue)) = Queue::read(&file) else {
            return;
        };
        // A start that failed after its task was made is a failed task of the chain.
        let made = self.tenant(dir).is_ok_and(|t| {
            matches!(
                t.store.of_message(&due.project_id, &due.message_id),
                Ok(Some(_))
            )
        });
        queue.locked = matches!(ran, Ran::Locked);
        if made {
            if let Some(at) = queue.at(&due.message_id) {
                queue.messages.remove(at);
            }
            (queue.go_on, queue.start_fresh, queue.refused) = (None, false, JValue::Null);
        } else if let Ran::Refused(e) = ran {
            let code = e.result.get("code").as_str().unwrap_or("");
            // Another task of the project, a tune, or a server that is not ready: later again.
            let later = e.status == Some(503)
                || matches!(code, "running" | "question" | "not_the_last" | "busy");
            if !later {
                let why = match code {
                    "branch_gone" | "work_unsaved" => code,
                    _ => "refused",
                };
                let said = e.public_message.unwrap_or(e.message);
                queue.go_on = None;
                queue.refused = JValue::obj([
                    ("task", due.body.get("continues").clone()),
                    ("code", s(why)),
                    ("error", s(&wtf16::slice(&said, 500))),
                ]);
            }
        }
        // A file that cannot be written now is read again as it was: the number keeps it one task.
        let _ = queue.write(&file);
    }
}

/// It has begun: `task` took it, or none while that is being made.
fn begun(task: JValue) -> Fail {
    Fail {
        result: JValue::obj([("code", s("begun")), ("taskId", task)]),
        ..fail(409, "This message has begun already.")
    }
}

fn queue_files(dir: &str) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(Service::queue_dir(dir)) else {
        return Vec::new();
    };
    let mut files: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let chain = name.strip_suffix(".json").filter(|id| valid_id(id))?;
            Some((chain.to_string(), e.path()))
        })
        .collect();
    files.sort();
    files
}

/// The message's text, held to a start's own limits.
fn said(body: &JValue) -> Result<String, Fail> {
    let text = js_trim(&text_of(body.get("prompt"))).to_string();
    if text.is_empty() {
        return Err(fail(400, "Describe the task."));
    }
    if js_len(&text) > 8000 {
        return Err(fail(400, "That task description is too long."));
    }
    Ok(text)
}

/// A message as the page gets it; `state` `None`: it was taken out or changed, and has none to say.
fn shown(message: &JValue, state: Option<&str>, at: usize) -> JValue {
    let mut out = vec![
        ("messageId", message.get("messageId").clone()),
        ("text", message.get("prompt").clone()),
        ("at", message.get("at").clone()),
        ("repository", message.get("repository").clone()),
        ("harness", or_null(message.get("harness"))),
        ("model", or_null(message.get("model"))),
        ("capabilities", JValue::Arr(list(message.get("capabilities")))),
        ("domains", JValue::Arr(list(message.get("domains")))),
    ];
    if has(message, LATE) {
        out.push(("late", JValue::Bool(true)));
    }
    if let Some(state) = state {
        out.push(("state", s(state)));
        out.push(("position", JValue::Num((at + 1) as f64)));
    }
    JValue::obj(out)
}

fn or_null(v: &JValue) -> JValue {
    if v.is_nullish() {
        JValue::Null
    } else {
        v.clone()
    }
}
