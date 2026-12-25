//! Messages that wait for their turn in a chain of tasks (code goes on, step B1). They wait on the
//! server, in one small file per chain beside the journals, so they run with the page closed and after
//! a restart, each of them once.
//!
//! Whether the next one may run is never stored as a state: it is read from the chain's last task each
//! time ([`held`]). After a stop, a failure or a no the queue holds until the person says to go on, and
//! that word is for that one task only. The host runs what is due ([`Service::queue_next`],
//! [`Service::queue_answer`]) with the rights that hold at that moment, and starts it like any message;
//! the message's own number keeps a second start from making a second task.

use super::{chain_of, coded, fail, first_answer, message_id, refused, s, text_of, Service, Tenant};
use crate::executor::Fail;
use code_workspace::git::js_trim;
use js_json::{js_len, wtf16, JValue};
use server_projects::task_journals::{terminal, valid_id, Job};
use std::path::{Path, PathBuf};
use std::sync::PoisonError;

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
    fn read(file: &Path) -> Option<Queue> {
        let v = wtf16::parse(&std::fs::read_to_string(file).ok()?).ok()?;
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

    /// `body.queue`: `add`, `change`, `remove` or `go_on`, for the chain that `continues` is in.
    pub fn queue(&self, dir: &str, project_id: &str, body: &JValue) -> Result<JValue, Fail> {
        let tenant = self.tenant(dir)?;
        let lock = self.queue_lock();
        let (chain, last) = Self::queue_chain(&tenant, project_id, body.get("continues"))?;
        let file = Self::queue_dir(dir).join(format!("{chain}.json"));
        let mut queue = Queue::read(&file).unwrap_or(Queue {
            project_id: project_id.to_string(),
            messages: Vec::new(),
            go_on: None,
            start_fresh: false,
            refused: JValue::Null,
            locked: false,
        });
        let answer = match body.get("queue").as_str() {
            Some("add") => self.queue_add(&tenant, project_id, &chain, &mut queue, body)?,
            Some(what @ ("change" | "remove")) => {
                let id = message_id(body)?.ok_or_else(|| fail(400, "Which message?"))?;
                let begun = || coded("begun", "This message has begun already.");
                if self.queue_runs(dir, &chain, &id) {
                    return Err(begun());
                }
                let Some(at) = queue.at(&id) else {
                    let made = tenant.store.of_message(project_id, &id).map_err(refused)?;
                    return Err(if made.is_some() {
                        begun()
                    } else {
                        Fail {
                            result: JValue::obj([("code", s("not_found"))]),
                            ..fail(404, "This message is not waiting.")
                        }
                    });
                };
                let mut message = queue.messages.remove(at);
                if what == "change" {
                    let text = said(body)?;
                    if let JValue::Obj(items) = &mut message {
                        wtf16::set(items, "prompt", s(&text));
                    }
                    queue.messages.insert(at, message.clone());
                }
                JValue::obj([("message", shown(&message, None, at))])
            }
            Some("go_on") => {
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

    fn queue_add(
        &self,
        tenant: &Tenant,
        project_id: &str,
        chain: &str,
        queue: &mut Queue,
        body: &JValue,
    ) -> Result<JValue, Fail> {
        let id = message_id(body)?.ok_or_else(|| fail(400, "This message has no number."))?;
        if let Some(job) = tenant.store.of_message(project_id, &id).map_err(refused)? {
            return Ok(first_answer(tenant, &job));
        }
        let answer = |at: usize, already: bool| {
            let mut out = vec![
                ("chain", s(chain)),
                ("messageId", s(&id)),
                ("state", s("waiting")),
                ("position", JValue::Num((at + 1) as f64)),
            ];
            if already {
                out.push(("already", JValue::Bool(true)));
            }
            JValue::obj(out)
        };
        if let Some(at) = queue.at(&id) {
            return Ok(answer(at, true));
        }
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
        wtf16::set(&mut kept, "messageId", s(&id));
        wtf16::set(&mut kept, "at", JValue::Num((self.options.now)()));
        queue.messages.push(JValue::Obj(kept));
        Ok(answer(queue.messages.len() - 1, false))
    }

    /// `{ held, error?, messages }` of the chain `chain` (the id of its first task).
    pub fn queue_view(&self, dir: &str, project_id: &str, chain: &str) -> JValue {
        let none = || {
            JValue::obj([
                ("held", JValue::Null),
                ("messages", JValue::Arr(Vec::new())),
            ])
        };
        let (Ok(tenant), true) = (self.tenant(dir), valid_id(chain)) else {
            return none();
        };
        let _held = self.queue_lock();
        let file = Self::queue_dir(dir).join(format!("{chain}.json"));
        let Some(queue) = Queue::read(&file).filter(|q| q.project_id == project_id) else {
            return none();
        };
        let (why, error) = match Self::queue_chain(&tenant, project_id, &s(chain)) {
            Ok((_, last)) => {
                let error = queue.refused.get("error").clone();
                (held(&queue, &last), error)
            }
            Err(e) => (Some("refused".to_string()), s(&e.message)),
        };
        let messages = queue
            .messages
            .iter()
            .enumerate()
            .map(|(at, m)| {
                let id = m.get("messageId").as_str().unwrap_or("");
                let state = if self.queue_runs(dir, chain, id) {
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
        if why.as_deref() == Some("refused") {
            out.push(("error", error));
        }
        JValue::obj(out)
    }

    /// How many messages wait in each chain of the account.
    pub fn queue_counts(&self, dir: &str) -> Vec<(String, usize)> {
        let _held = self.queue_lock();
        queue_files(dir)
            .into_iter()
            .filter_map(|(chain, file)| Some((chain, Queue::read(&file)?.messages.len())))
            .collect()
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
            let Some(queue) = Queue::read(&file) else {
                continue;
            };
            let last = match Self::queue_chain(&tenant, &queue.project_id, &s(&chain)) {
                Ok((_, last)) => last,
                // Its tasks were cleaned up: nothing is left to go on from.
                Err(e) if e.status == Some(404) => {
                    let _ = std::fs::remove_file(&file);
                    continue;
                }
                Err(_) => continue,
            };
            let ready = terminal(&last.status)
                && matches!(held(&queue, &last).as_deref(), None | Some("locked"));
            let Some(first) = queue.messages.first().filter(|_| ready) else {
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
        let Some(mut queue) = Queue::read(&file) else {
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
        ("capabilities", JValue::Arr(list(message.get("capabilities")))),
        ("domains", JValue::Arr(list(message.get("domains")))),
    ];
    if let Some(state) = state {
        out.push(("state", s(state)));
        out.push(("position", JValue::Num((at + 1) as f64)));
    }
    JValue::obj(out)
}
