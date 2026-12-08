//! Approval prompts as they pass from an instance to the user, so an answer can be matched to a
//! prompt the gateway really showed that account, once.
//!
//! Shapes as the pinned Hermes sends them (v0.23.6, `a6d60eda`):
//! * session stream and chat completions: an `approval.request` event with `request_id`;
//! * `/v1/runs/{id}/events`: the same event name with `prompt_id`;
//! * `GET /v1/runs/{id}`: `pending_controls[]` entries with `kind: "approval"` and `prompt_id`.
//!
//! The answer is always `{request_id, execution_generation, choice}`. Only fixed places are read;
//! model text sits inside JSON strings and cannot add an event.

use crate::headers::valid_session_id;
use crate::routes::{Route, RunOp, SessionOp};
use serde_json::Value;

/// How long a prompt without its own `timeout_s` may be answered (Hermes's default).
const DEFAULT_TTL_S: u64 = 300;
/// Longest any prompt stays answerable.
const MAX_TTL_S: u64 = 3600;

/// One prompt the instance raised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub run_id: String,
    pub request_id: String,
    pub generation: i64,
    /// The instance offered a grant for the rest of the session.
    pub session_offered: bool,
    pub ttl_s: u64,
}

/// One checked answer on its way to the instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub request_id: String,
    pub generation: i64,
    pub choice: &'static str,
}

/// A prompt id as Hermes writes them (a UUID in hex), with room to spare.
pub fn valid_request_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && id.bytes().all(|b| b.is_ascii_graphic())
}

/// Whether answers on this route can carry approval prompts.
pub fn carries_prompts(route: &Route) -> bool {
    matches!(
        route,
        Route::ChatCompletions
            | Route::CreateResponse
            | Route::Session {
                op: SessionOp::ChatStream,
                ..
            }
            | Route::Run {
                op: RunOp::Get | RunOp::Events,
                ..
            }
    )
}

fn prompt(doc: &Value, run_id: &str) -> Option<Prompt> {
    let request_id = doc
        .get("request_id")
        .or_else(|| doc.get("prompt_id"))?
        .as_str()?;
    if !valid_session_id(run_id) || !valid_request_id(request_id) {
        return None;
    }
    Some(Prompt {
        run_id: run_id.to_string(),
        request_id: request_id.to_string(),
        generation: doc.get("execution_generation")?.as_i64()?,
        session_offered: doc
            .get("choices")
            .and_then(Value::as_array)
            .is_some_and(|c| c.iter().any(|v| v.as_str() == Some("session"))),
        ttl_s: doc
            .get("timeout_s")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_TTL_S)
            .min(MAX_TTL_S),
    })
}

/// Prompts in one JSON document (a whole response body, or one SSE `data:` payload).
pub fn from_json(route: &Route, doc: &Value) -> Vec<Prompt> {
    if !carries_prompts(route) {
        return Vec::new();
    }
    if let Route::Run { id, op: RunOp::Get } = route {
        return doc
            .get("pending_controls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|p| p.get("kind").and_then(Value::as_str) == Some("approval"))
            .filter_map(|p| prompt(p, id))
            .collect();
    }
    if doc.get("event").and_then(Value::as_str) != Some("approval.request") {
        return Vec::new();
    }
    let Some(run_id) = doc.get("run_id").and_then(Value::as_str) else {
        return Vec::new();
    };
    // A run's own event stream speaks only for that run.
    if matches!(route, Route::Run { id, .. } if id != run_id) {
        return Vec::new();
    }
    prompt(doc, run_id).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(op: RunOp) -> Route {
        Route::Run {
            id: "run_1".into(),
            op,
        }
    }

    #[test]
    fn the_three_shapes_are_read() {
        let event = json!({"event":"approval.request","run_id":"run_1","request_id":"q1",
            "execution_generation":2,"choices":["once","deny"],"timeout_s":60});
        let got = from_json(&Route::ChatCompletions, &event);
        assert_eq!(
            got,
            vec![Prompt {
                run_id: "run_1".into(),
                request_id: "q1".into(),
                generation: 2,
                session_offered: false,
                ttl_s: 60
            }]
        );
        let events = json!({"event":"approval.request","run_id":"run_1","kind":"approval",
            "prompt_id":"q2","execution_generation":1,"choices":["once","deny","session"],"timeout_s":999999});
        let got = from_json(&run(RunOp::Events), &events);
        assert_eq!(
            got.first()
                .map(|p| (p.request_id.as_str(), p.session_offered, p.ttl_s)),
            Some(("q2", true, MAX_TTL_S))
        );
        let polled = json!({"pending_controls":[
            {"kind":"clarify","prompt_id":"c","execution_generation":1},
            {"kind":"approval","prompt_id":"q3","execution_generation":1}]});
        let got = from_json(&run(RunOp::Get), &polled);
        assert_eq!(
            got.iter()
                .map(|p| (p.run_id.as_str(), p.request_id.as_str(), p.ttl_s))
                .collect::<Vec<_>>(),
            vec![("run_1", "q3", DEFAULT_TTL_S)]
        );
    }

    #[test]
    fn other_events_other_runs_and_incomplete_prompts_are_not_prompts() {
        let base = |run_id: &str| json!({"event":"approval.request","run_id":run_id,"request_id":"q","execution_generation":1});
        assert!(from_json(&run(RunOp::Events), &base("run_2")).is_empty());
        assert!(from_json(&Route::Models, &base("run_1")).is_empty());
        for doc in [
            json!({"event":"message.delta","run_id":"run_1","request_id":"q","execution_generation":1}),
            json!({"event":"approval.request","run_id":"run_1","execution_generation":1}),
            json!({"event":"approval.request","run_id":"run_1","request_id":"q"}),
            json!({"event":"approval.request","run_id":"../x","request_id":"q","execution_generation":1}),
        ] {
            assert!(from_json(&Route::ChatCompletions, &doc).is_empty(), "{doc}");
        }
    }
}
