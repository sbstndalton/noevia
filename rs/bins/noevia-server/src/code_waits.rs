//! Which Code tasks only wait for the engine right now (noevia#4659): the stage `waiting_engine` of a task's
//! answer.
//!
//! It is never written into a task's journal. While one of its model requests is on the way to the inference
//! gate, the front keeps that request's own ticket here; when somebody reads the task, the gate is asked
//! where the ticket stands, then and there. So the stage is gone with the gate's next answer once the engine
//! took the request (reading a long prompt is work, not waiting), and with the request itself when the task
//! is stopped, fails or is answered; a front that starts again knows no tickets. Whenever this cannot be
//! said for sure (no ticket, no answer from the gate, a second request that is being answered), the task
//! keeps the stage of its journal.
use crate::inference_queue::waits;
use crate::model_maint::gate::Gate;
use js_json::{wtf16, JValue};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// The stage a waiting task shows.
pub const STAGE: &str = "waiting_engine";
/// How long a read of a task waits for the gate; after that the journal's stage it is.
const ASK: Duration = Duration::from_millis(500);
/// The most tickets one read asks for.
const MOST: usize = 16;

struct Sent {
    task: String,
    /// `None`: the engine answers it, or it has no ticket to ask for.
    ticket: Option<String>,
}

#[derive(Default)]
struct Table {
    next: u64,
    sent: HashMap<u64, Sent>,
}

/// The model requests of Code tasks in flight.
#[derive(Default)]
pub struct Waits(Mutex<Table>);

/// One request in flight; it is forgotten when this is dropped.
pub struct InFlight {
    of: Arc<Waits>,
    id: u64,
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.of.table().sent.remove(&self.id);
    }
}

impl InFlight {
    /// The engine's answer began.
    pub fn answered(&self) {
        if let Some(s) = self.of.table().sent.get_mut(&self.id) {
            s.ticket = None;
        }
    }
}

impl Waits {
    fn table(&self) -> MutexGuard<'_, Table> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A model request of `task` goes out, with `ticket` when it has one.
    pub fn sent(self: &Arc<Self>, task: &str, ticket: Option<String>) -> InFlight {
        let mut t = self.table();
        let id = t.next;
        t.next = t.next.wrapping_add(1);
        t.sent.insert(
            id,
            Sent {
                task: task.to_string(),
                ticket,
            },
        );
        InFlight {
            of: Arc::clone(self),
            id,
        }
    }

    /// The tasks of which every request in flight has a ticket, with those tickets.
    fn asking(&self) -> HashMap<String, Vec<String>> {
        let t = self.table();
        let working: HashSet<&str> = t
            .sent
            .values()
            .filter(|s| s.ticket.is_none())
            .map(|s| s.task.as_str())
            .collect();
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        for s in t.sent.values() {
            if let Some(ticket) = s.ticket.as_ref().filter(|_| !working.contains(&*s.task)) {
                out.entry(s.task.clone()).or_default().push(ticket.clone());
            }
        }
        out
    }

    /// The tasks that wait for the engine now, as the gate says it. Without a request in flight nothing is asked.
    pub async fn now(&self, gate: Option<&Gate>) -> HashSet<String> {
        let Some(gate) = gate else {
            return HashSet::new();
        };
        let asked = futures_util::future::join_all(self.asking().into_iter().take(MOST).map(
            |(task, tickets)| async move {
                for ticket in tickets {
                    let place = tokio::time::timeout(ASK, gate.queue_ticket(&ticket)).await;
                    if !place.ok().flatten().is_some_and(|p| waits(&p)) {
                        return None;
                    }
                }
                Some(task)
            },
        ))
        .await;
        // What ended or was answered while the gate was asked no longer waits.
        let still = self.asking();
        asked
            .into_iter()
            .flatten()
            .filter(|t| still.contains_key(t))
            .collect()
    }
}

/// `view` (a task's answer or its row in a list) with [`STAGE`] when it runs and is among `waiting`.
pub fn shown(mut view: JValue, waiting: &HashSet<String>) -> JValue {
    let waits = view.get("status").as_str() == Some("running")
        && view.get("id").as_str().is_some_and(|id| waiting.contains(id));
    if waits {
        if let JValue::Obj(items) = &mut view {
            wtf16::set(items, "stage", JValue::Str(STAGE.into()));
        }
    }
    view
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_task_that_is_being_answered_does_not_wait_and_nothing_outlives_its_request() {
        let w = Arc::new(Waits::default());
        let one = w.sent("t1", Some("q1".into()));
        let two = w.sent("t2", None);
        assert_eq!(w.asking().into_keys().collect::<Vec<_>>(), ["t1"]);
        let more = w.sent("t1", Some("q2".into()));
        assert_eq!(w.asking()["t1"].len(), 2);
        one.answered();
        assert!(w.asking().is_empty(), "one of its requests is being answered");
        drop(one);
        assert_eq!(w.asking()["t1"], ["q2"]);
        drop((two, more));
        assert!(w.asking().is_empty() && w.table().sent.is_empty());
    }

    #[test]
    fn only_a_running_task_shows_it() {
        let waiting = HashSet::from(["t1".to_string()]);
        let view = |id: &str, status: &str| {
            JValue::obj([
                ("id", JValue::from(id)),
                ("status", JValue::from(status)),
                ("stage", JValue::from("running")),
            ])
        };
        let stage = |v: JValue| v.get("stage").as_str().unwrap().to_string();
        assert_eq!(stage(shown(view("t1", "running"), &waiting)), STAGE);
        for (id, status) in [
            ("t2", "running"),
            ("t1", "waiting_approval"),
            ("t1", "failed"),
            ("t1", "cancelled"),
            ("t1", "completed"),
        ] {
            assert_eq!(stage(shown(view(id, status), &waiting)), "running", "{id} {status}");
        }
    }
}
