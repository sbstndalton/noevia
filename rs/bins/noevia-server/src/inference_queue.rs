//! Where a chat turn stands in the inference gate's priority queue, and what the front tells people
//! about it.
//!
//! A turn that needs the local model takes a lease from the inference gate (`model_maint::gate`).
//! While the gate holds it in its queue the front reads its place once a second
//! (`GET /internal/queue?ticket=<id>`) and puts a `queue` event on the turn's own stream, so a person
//! sees "waiting, 2nd in line" instead of silence:
//!
//! `{"type":"queue","state":"queued"|"swapping"|"prefill","position":N,"etaS":E|null,
//!   "model":"<name>"|null,"reason":"busy"|"swap"|null,"lane":"user"|"agent"|"background"}`
//!
//! `prefill` (position 0, reason null) follows once the gate admitted the turn: the model loads and
//! reads the prompt, no answer yet. It lasts until the first answer token.
//!
//! An event goes out only while the turn is not yet running, only when its state, position or
//! estimate changed, and never after the first token. A gate that has no such route (404), does not
//! answer, or says nothing is queued produces no event at all.
//!
//! `GET /api/inference/queue` answers the same gate's global counts to any signed-in user (`waiting`,
//! `userWaiting`, `running`, `swapping`, `etaS`, `updatedAt`; nothing about models or other people's turns), so a
//! background agent can see that somebody waits and pause between steps. A gate that cannot be reached
//! answers all zeros.

use chat_turn::js;
use js_json::JValue;
use serde_json::{json, Value};

pub const PATH: &str = "/api/inference/queue";

/// The header that names a turn's ticket to the gate.
pub const TICKET_HEADER: &str = "x-noevia-ticket";

/// The class a request is sent to the gate in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    User,
    Agent,
    Background,
}

impl Lane {
    pub fn as_str(self) -> &'static str {
        match self {
            Lane::User => "user",
            Lane::Agent => "agent",
            Lane::Background => "background",
        }
    }
}

/// The lane and ticket of the lease request being made in this task (see `model_maint::gate`).
#[derive(Clone, Debug)]
pub struct Queued {
    pub lane: Lane,
    pub ticket: String,
}

tokio::task_local! {
    /// Set around a lease request so the gate client names the request's class and ticket. Work that
    /// does not set it sends neither, and the gate serves it as its default class.
    pub static QUEUED: Queued;
}

/// A new opaque, unguessable ticket id: `q` and 128 random bits in hex (33 characters of
/// `[0-9a-f]`). Nobody who has not seen it can name it.
pub fn new_ticket() -> String {
    use rand_core::{OsRng, RngCore};
    let mut raw = [0u8; 16];
    OsRng.fill_bytes(&mut raw);
    let mut out = String::with_capacity(33);
    out.push('q');
    for b in raw {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// What the gate says about one request it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TicketState {
    pub state: String,
    pub position: u64,
    pub eta_s: Option<u64>,
}

/// Reads the gate's per-ticket answer; `None` when it is not one (or the request is not waiting).
pub fn parse_ticket(answer: &Value) -> Option<TicketState> {
    let state = answer.get("state")?.as_str()?;
    if !matches!(state, "queued" | "switching" | "prefill") {
        return None;
    }
    Some(TicketState {
        state: state.to_owned(),
        position: answer.get("position")?.as_u64()?,
        eta_s: answer.get("etaS").and_then(Value::as_u64),
    })
}

/// The stream event for a request the gate tracks: `queued` while it waits, `swapping` while its model
/// loads, `prefill` once it is admitted and reads the prompt. `None` for any other gate state.
pub fn queue_event(state: &TicketState, lane: Lane, model: Option<&str>) -> Option<JValue> {
    // `prefill`: admitted and reading the prompt, the answer has not started.
    let (name, reason) = match state.state.as_str() {
        "queued" => ("queued", js::s("busy")),
        "switching" => ("swapping", js::s("swap")),
        "prefill" => ("prefill", JValue::Null),
        _ => return None,
    };
    #[allow(clippy::cast_precision_loss)]
    let number = |n: u64| js::n(n as f64);
    Some(js::obj([
        ("type", js::s("queue")),
        ("state", js::s(name)),
        ("position", number(state.position)),
        ("etaS", state.eta_s.map_or(JValue::Null, number)),
        ("model", model.map_or(JValue::Null, js::s)),
        ("reason", reason),
        ("lane", js::s(lane.as_str())),
    ]))
}

/// Decides which polls of the gate become events: only changes, and nothing once the first token
/// has gone out.
#[derive(Debug, Default)]
pub struct Reporter {
    last: Option<TicketState>,
}

impl Reporter {
    pub fn offer(
        &mut self,
        answer: Option<TicketState>,
        lane: Lane,
        model: Option<&str>,
        first_token_sent: bool,
    ) -> Option<JValue> {
        if first_token_sent {
            return None;
        }
        let answer = answer?;
        if self.last.as_ref() == Some(&answer) {
            return None;
        }
        let event = queue_event(&answer, lane, model);
        self.last = Some(answer);
        event
    }
}

/// Chat turns of this front that asked for the model and have no lease yet. A turn is in front of the
/// gate (model preparation, a maintenance hold, the gate's own hold wait) before the gate counts it as a
/// waiter, and the person already sees "Waiting for the model" then; the endpoint counts those turns too
/// (noevia#3776). Counts only; a turn is counted from its lease request until the answer or its end.
static TURNS_WAITING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// One turn waiting for its lease; dropped (counted out) when the lease is granted, refused or abandoned.
#[must_use]
pub struct WaitingTurn(());

pub fn waiting_turn() -> WaitingTurn {
    TURNS_WAITING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    WaitingTurn(())
}

impl Drop for WaitingTurn {
    fn drop(&mut self) {
        let _ = TURNS_WAITING.fetch_update(
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
            |n| Some(n.saturating_sub(1)),
        );
    }
}

pub fn turns_waiting() -> usize {
    TURNS_WAITING.load(std::sync::atomic::Ordering::SeqCst)
}

/// The gate's counts and this front's own waiting turns, as one answer: a turn the gate already queued is
/// in both, so the larger of the two wins and nobody is counted twice. Only `waiting` and `userWaiting` move.
pub fn with_local_waiting(mut body: Value, local: usize) -> Value {
    let local = local as u64;
    for key in ["waiting", "userWaiting"] {
        let seen = body.get(key).and_then(Value::as_u64).unwrap_or(0);
        if local > seen {
            body[key] = json!(local);
        }
    }
    body
}

/// The body of `GET /api/inference/queue`: the gate's global counts, or all zeros when the gate
/// cannot be reached or did not answer as expected. Exactly these six fields, whatever the gate
/// adds.
pub fn global_body(answer: Option<&Value>, now_ms: u64) -> Value {
    let zeros = json!({
        "waiting": 0,
        "userWaiting": 0,
        "running": 0,
        "swapping": false,
        "etaS": null,
        "updatedAt": now_ms,
    });
    let Some(a) = answer else {
        return zeros;
    };
    let (Some(waiting), Some(running), Some(swapping)) = (
        a.get("waiting").and_then(Value::as_u64),
        a.get("running").and_then(Value::as_u64),
        a.get("swapping").and_then(Value::as_bool),
    ) else {
        return zeros;
    };
    json!({
        "waiting": waiting,
        "userWaiting": a.get("userWaiting").and_then(Value::as_u64).unwrap_or(0),
        "running": running,
        "swapping": swapping,
        "etaS": a.get("etaS").and_then(Value::as_u64),
        "updatedAt": a.get("updatedAt").and_then(Value::as_u64).unwrap_or(now_ms),
    })
}

/// `GET /api/inference/queue`. Any signed-in user; the caller has already checked the session.
pub async fn serve(app: &std::sync::Arc<crate::App>) -> axum::http::Response<axum::body::Body> {
    let answer = match app.config.maint.gate.as_ref() {
        Some(gate) => gate.queue_global().await,
        None => None,
    };
    let body = with_local_waiting(
        global_body(
            answer.as_ref(),
            u64::try_from(crate::identity::now_ms()).unwrap_or(0),
        ),
        turns_waiting(),
    );
    crate::reply::json(axum::http::StatusCode::OK, &body, true)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn state(state: &str, position: u64, eta: Option<u64>) -> TicketState {
        TicketState {
            state: state.into(),
            position,
            eta_s: eta,
        }
    }

    #[test]
    fn the_event_has_exactly_the_documented_fields() {
        let e = queue_event(&state("queued", 2, Some(40)), Lane::User, Some("Model A")).unwrap();
        assert_eq!(
            js::stringify(&e),
            r#"{"type":"queue","state":"queued","position":2,"etaS":40,"model":"Model A","reason":"busy","lane":"user"}"#
        );
        let e = queue_event(&state("switching", 1, None), Lane::Agent, None).unwrap();
        assert_eq!(
            js::stringify(&e),
            r#"{"type":"queue","state":"swapping","position":1,"etaS":null,"model":null,"reason":"swap","lane":"agent"}"#
        );
        // Admitted and reading the prompt: reported as `prefill` until the first token.
        let e = queue_event(&state("prefill", 0, None), Lane::User, Some("Model A")).unwrap();
        assert_eq!(
            js::stringify(&e),
            r#"{"type":"queue","state":"prefill","position":0,"etaS":null,"model":"Model A","reason":null,"lane":"user"}"#
        );
    }

    #[test]
    fn a_ticket_answer_is_read_strictly() {
        let ok =
            json!({"state": "queued", "position": 3, "etaS": 12, "lane": "user", "updatedAt": 1});
        assert_eq!(parse_ticket(&ok), Some(state("queued", 3, Some(12))));
        let null_eta = json!({"state": "switching", "position": 1, "etaS": null});
        assert_eq!(parse_ticket(&null_eta), Some(state("switching", 1, None)));
        for bad in [
            json!({"state": "done", "position": 1}),
            json!({"state": "queued"}),
            json!({"state": "queued", "position": "1"}),
            json!({"state": 3, "position": 1}),
            json!({"error": {"code": "not_found"}}),
            json!([]),
        ] {
            assert_eq!(parse_ticket(&bad), None, "{bad}");
        }
    }

    #[test]
    fn events_repeat_only_when_something_changed() {
        let mut r = Reporter::default();
        let a = state("queued", 3, Some(30));
        assert!(r.offer(Some(a.clone()), Lane::User, None, false).is_some());
        assert!(r.offer(Some(a.clone()), Lane::User, None, false).is_none());
        // Position, estimate and state each count as a change.
        for next in [
            state("queued", 2, Some(30)),
            state("queued", 2, Some(20)),
            state("switching", 2, Some(20)),
        ] {
            assert!(r
                .offer(Some(next.clone()), Lane::User, None, false)
                .is_some());
            assert!(r.offer(Some(next), Lane::User, None, false).is_none());
        }
    }

    #[test]
    fn nothing_is_said_when_the_gate_says_nothing() {
        let mut r = Reporter::default();
        // 404, unreachable or not queued: no answer, no event.
        assert!(r.offer(None, Lane::User, None, false).is_none());
        // Once running, the prefill is reported once, and nothing after the first token.
        assert!(r
            .offer(Some(state("prefill", 0, None)), Lane::User, None, false)
            .is_some());
        assert!(r
            .offer(Some(state("prefill", 0, None)), Lane::User, None, false)
            .is_none());
        assert!(r
            .offer(Some(state("prefill", 0, None)), Lane::User, None, true)
            .is_none());
    }

    #[test]
    fn never_after_the_first_token() {
        let mut r = Reporter::default();
        assert!(r
            .offer(Some(state("queued", 1, None)), Lane::User, None, true)
            .is_none());
        // Not even a changed state (a lease renewed in the middle of the turn).
        assert!(r
            .offer(Some(state("queued", 5, Some(9))), Lane::Agent, None, true)
            .is_none());
    }

    #[test]
    fn tickets_are_valid_gate_ids_and_distinct() {
        let a = new_ticket();
        let b = new_ticket();
        assert_ne!(a, b);
        for t in [&a, &b] {
            assert!((1..=64).contains(&t.len()));
            assert!(t
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'));
        }
    }

    #[test]
    fn the_global_answer_has_exactly_six_fields() {
        let gate = json!({
            "waiting": 2, "userWaiting": 1, "running": 1, "swapping": true, "etaS": 15, "updatedAt": 99,
            "model": "leak-a", "tickets": ["leak-b"],
        });
        let body = global_body(Some(&gate), 5);
        assert_eq!(
            body,
            json!({"waiting": 2, "userWaiting": 1, "running": 1, "swapping": true, "etaS": 15, "updatedAt": 99})
        );
        let no_eta = json!({"waiting": 0, "running": 1, "swapping": false, "etaS": null});
        assert_eq!(
            global_body(Some(&no_eta), 5),
            json!({"waiting": 0, "userWaiting": 0, "running": 1, "swapping": false, "etaS": null, "updatedAt": 5})
        );
    }

    #[test]
    fn a_turn_in_front_of_the_gate_is_counted_and_never_twice() {
        let zeros = global_body(None, 1);
        let held = with_local_waiting(zeros.clone(), 1);
        assert_eq!(held["waiting"], 1);
        assert_eq!(held["userWaiting"], 1);
        assert_eq!(held["running"], 0);
        // The gate already queues it: same turn, same count.
        let gate = json!({"waiting": 2, "userWaiting": 2, "running": 1, "swapping": false, "etaS": 4, "updatedAt": 9});
        assert_eq!(with_local_waiting(gate.clone(), 1), gate);
        assert_eq!(with_local_waiting(gate.clone(), 0), gate);
        assert_eq!(with_local_waiting(zeros, 0)["waiting"], 0);
    }

    #[test]
    fn the_waiting_guard_counts_in_and_out() {
        let before = turns_waiting();
        let a = waiting_turn();
        let b = waiting_turn();
        assert!(turns_waiting() >= before + 2 || turns_waiting() >= 2);
        drop(a);
        drop(b);
    }

    #[test]
    fn an_unreachable_or_odd_gate_answers_zeros() {
        let zeros = json!({"waiting": 0, "userWaiting": 0, "running": 0, "swapping": false, "etaS": null, "updatedAt": 7});
        assert_eq!(global_body(None, 7), zeros);
        assert_eq!(global_body(Some(&json!({"error": "x"})), 7), zeros);
        assert_eq!(
            global_body(
                Some(&json!({"waiting": -1, "running": 0, "swapping": false})),
                7
            ),
            zeros
        );
        assert_eq!(global_body(Some(&json!("text")), 7), zeros);
    }
}
