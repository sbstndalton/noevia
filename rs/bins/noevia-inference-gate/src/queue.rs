//! Request classes, tickets and the queue endpoint of the gate.
//!
//! Every request that may wait for the chat slot carries a class (`x-noevia-class: user | agent |
//! background`) and may carry a ticket (`x-noevia-ticket`, an opaque id of at most 64 characters of
//! `[A-Za-z0-9_-]`) by which its place in the queue is read back with `GET /internal/queue?ticket=`.
//! `GET /internal/queue` answers for the whole queue (counts only, every lane).
//!
//! Credentials are bound to a lane: `user` is honoured only with `INFERENCE_GATE_USER_TOKEN` in
//! `x-noevia-class-token`, `agent` with `INFERENCE_GATE_AGENT_TOKEN` (or the user token). A lane
//! whose token is not set cannot be asked for in a header; the request is served as the default
//! class (`INFERENCE_GATE_DEFAULT_CLASS`, `background` unless set). The secrets are never logged.
//!
//! Background work yields to people two ways. The gate itself: while a `user` request waits, a
//! `background` request does not ride along on the loaded model, it queues behind them. And an agent
//! that runs many steps polls the web server's `GET /api/inference/queue`: `userWaiting > 0` means a
//! person is queued (only the gate's `user` credential makes one, so it cannot be forged by an
//! agent), so pause before the next generation. `waiting` counts every lane and is for display.
//! Routing background work to a CPU engine is not part of this queue.

use crate::{respond, Gate};
use axum::http::HeaderMap;
use axum::response::Response;
use inference_admission::{valid_ticket, ArrivalMeta, Priority};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub(crate) const CLASS_HEADER: &str = "x-noevia-class";
pub(crate) const CLASS_TOKEN_HEADER: &str = "x-noevia-class-token";
pub(crate) const TICKET_HEADER: &str = "x-noevia-ticket";

/// The one value of header `name`: `None` when absent, repeated or not text.
fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let (Some(value), None) = (values.next(), values.next()) else {
        return None;
    };
    value.to_str().ok()
}

fn token_matches(given: &str, token: &str) -> bool {
    use subtle::ConstantTimeEq;
    let a = Sha256::digest(given.as_bytes());
    let b = Sha256::digest(token.as_bytes());
    a.as_slice().ct_eq(b.as_slice()).into()
}

/// The class a request is served as. A word that is not exactly one of the three, a repeated
/// header, or a lane without its credential, is `default`. A lane is never granted without a
/// credential: `user` needs the user token, `agent` the agent token (or the user token), and a lane
/// whose token is not configured cannot be asked for at all. `background` is always allowed.
pub(crate) fn class_of(
    headers: &HeaderMap,
    default: Priority,
    user_token: Option<&str>,
    agent_token: Option<&str>,
) -> Priority {
    let Some(asked) = single(headers, CLASS_HEADER).and_then(Priority::parse) else {
        return default;
    };
    if asked == Priority::Background {
        return asked;
    }
    let Some(given) = single(headers, CLASS_TOKEN_HEADER) else {
        return default;
    };
    let is_user = user_token.is_some_and(|t| token_matches(given, t));
    let is_agent = agent_token.is_some_and(|t| token_matches(given, t));
    let allowed = match asked {
        Priority::User => is_user,
        _ => is_user || is_agent,
    };
    if allowed {
        asked
    } else {
        default
    }
}

/// The ticket a request carries, when it is a valid one (an invalid one is ignored).
pub(crate) fn ticket_of(headers: &HeaderMap) -> Option<String> {
    single(headers, TICKET_HEADER)
        .filter(|t| valid_ticket(t))
        .map(str::to_owned)
}

/// Class and ticket of a request.
pub(crate) fn meta_of(gate: &Gate, headers: &HeaderMap) -> ArrivalMeta {
    ArrivalMeta {
        class: class_of(
            headers,
            gate.cfg.default_class,
            gate.cfg.user_token.as_deref(),
            gate.cfg.agent_token.as_deref(),
        ),
        ticket: ticket_of(headers),
    }
}

fn not_found() -> Response {
    respond::json(
        404,
        &serde_json::json!({ "error": { "code": "not_found", "message": "No such ticket.", "type": "gate_error", "retryable": false } }),
    )
}

/// The ticket named by a query string (`ticket=<id>`), if any.
fn ticket_param(query: Option<&str>) -> Option<&str> {
    query?
        .split('&')
        .find_map(|pair| pair.strip_prefix("ticket="))
}

/// `GET /internal/queue[?ticket=<id>]`.
pub(crate) fn queue_endpoint(gate: &Arc<Gate>, query: Option<&str>) -> Response {
    let now = gate.now();
    let updated_at = unix_ms();
    let inner = gate.lock();
    match ticket_param(query) {
        None => {
            let q = inner.sched.queue_status(now);
            respond::json(
                200,
                &serde_json::json!({
                    "waiting": q.waiting,
                    "userWaiting": q.user_waiting,
                    "running": q.running,
                    "swapping": q.swapping,
                    "etaS": eta_seconds(q.eta_ms),
                    "updatedAt": updated_at,
                }),
            )
        }
        Some(ticket) if !valid_ticket(ticket) => not_found(),
        Some(ticket) => {
            if let Some(w) = inner.sched.waiter_status(now, ticket) {
                return respond::json(
                    200,
                    &serde_json::json!({
                        "state": w.state,
                        "position": w.position,
                        "etaS": eta_seconds(w.eta_ms),
                        "lane": w.lane.as_str(),
                        "updatedAt": updated_at,
                    }),
                );
            }
            if inner.prefill.contains(ticket) {
                return respond::json(
                    200,
                    &serde_json::json!({
                        "state": "prefill",
                        "position": 0,
                        "etaS": serde_json::Value::Null,
                        "lane": serde_json::Value::Null,
                        "updatedAt": updated_at,
                    }),
                );
            }
            not_found()
        }
    }
}

/// Seconds, rounded up, or `null`.
fn eta_seconds(ms: Option<u64>) -> serde_json::Value {
    match ms {
        Some(ms) => serde_json::Value::from(ms.div_ceil(1000)),
        None => serde_json::Value::Null,
    }
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(
                axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    }

    #[test]
    fn class_words_are_exact_and_case_insensitive() {
        let bg = Priority::Background;
        assert_eq!(class_of(&headers(&[]), bg, None, None), bg);
        assert_eq!(
            class_of(&headers(&[(CLASS_HEADER, "user")]), bg, None, None),
            bg
        );
        assert_eq!(
            class_of(&headers(&[(CLASS_HEADER, "AGENT")]), bg, None, None),
            bg
        );
        for bad in ["", "admin", "user ", " user", "users", "user,agent"] {
            assert_eq!(
                class_of(&headers(&[(CLASS_HEADER, bad)]), bg, None, None),
                bg,
                "{bad:?}"
            );
        }
        // Two class headers are ambiguous: the default.
        assert_eq!(
            class_of(
                &headers(&[(CLASS_HEADER, "user"), (CLASS_HEADER, "user")]),
                bg,
                None,
                None
            ),
            bg
        );
    }

    #[test]
    fn the_default_class_applies_when_nothing_valid_is_asked() {
        assert_eq!(
            class_of(&headers(&[]), Priority::Agent, None, None),
            Priority::Agent
        );
        assert_eq!(
            class_of(
                &headers(&[(CLASS_HEADER, "nonsense")]),
                Priority::Agent,
                None,
                None
            ),
            Priority::Agent
        );
    }

    #[test]
    fn lanes_are_bound_to_their_credential() {
        let bg = Priority::Background;
        let (user, agent) = (Some("user-token"), Some("agent-token"));
        let ask = |class: &str, token: Option<&str>, u, a| {
            let mut pairs = vec![(CLASS_HEADER, class)];
            if let Some(t) = token {
                pairs.push((CLASS_TOKEN_HEADER, t));
            }
            class_of(&headers(&pairs), bg, u, a)
        };
        // No credential, a wrong one: the default.
        assert_eq!(ask("user", None, user, agent), bg);
        assert_eq!(ask("user", Some("nope"), user, agent), bg);
        assert_eq!(ask("agent", None, user, agent), bg);
        // Each lane with its own credential; the user token may also ask for agent.
        assert_eq!(ask("user", Some("user-token"), user, agent), Priority::User);
        assert_eq!(
            ask("agent", Some("agent-token"), user, agent),
            Priority::Agent
        );
        assert_eq!(
            ask("agent", Some("user-token"), user, agent),
            Priority::Agent
        );
        // The agent credential never enters the user lane.
        assert_eq!(ask("user", Some("agent-token"), user, agent), bg);
        // A lane without a configured token cannot be asked for, with any value.
        assert_eq!(ask("user", Some("user-token"), None, agent), bg);
        assert_eq!(ask("agent", Some("agent-token"), user, None), bg);
        assert_eq!(ask("user", Some("anything"), None, None), bg);
        // Background needs nothing, and a token alone changes nothing.
        assert_eq!(
            class_of(
                &headers(&[(CLASS_HEADER, "background")]),
                Priority::Agent,
                user,
                agent
            ),
            Priority::Background
        );
        assert_eq!(
            class_of(
                &headers(&[(CLASS_TOKEN_HEADER, "user-token")]),
                bg,
                user,
                agent
            ),
            bg
        );
        // Two token headers are ambiguous.
        let twice = headers(&[
            (CLASS_HEADER, "user"),
            (CLASS_TOKEN_HEADER, "user-token"),
            (CLASS_TOKEN_HEADER, "user-token"),
        ]);
        assert_eq!(class_of(&twice, bg, user, agent), bg);
    }

    #[test]
    fn tickets_must_be_opaque_short_ids() {
        assert_eq!(
            ticket_of(&headers(&[(TICKET_HEADER, "abc_123-X")])).as_deref(),
            Some("abc_123-X")
        );
        assert_eq!(ticket_of(&headers(&[(TICKET_HEADER, "a b")])), None);
        assert_eq!(
            ticket_of(&headers(&[(TICKET_HEADER, &"a".repeat(65))])),
            None
        );
        assert_eq!(ticket_of(&headers(&[])), None);
    }

    #[test]
    fn ticket_query_parameter() {
        assert_eq!(ticket_param(None), None);
        assert_eq!(ticket_param(Some("")), None);
        assert_eq!(ticket_param(Some("ticket=abc")), Some("abc"));
        assert_eq!(ticket_param(Some("x=1&ticket=abc")), Some("abc"));
    }

    #[test]
    fn eta_is_whole_seconds_rounded_up_or_null() {
        assert_eq!(eta_seconds(None), serde_json::Value::Null);
        assert_eq!(eta_seconds(Some(0)), serde_json::json!(0));
        assert_eq!(eta_seconds(Some(1)), serde_json::json!(1));
        assert_eq!(eta_seconds(Some(2_500)), serde_json::json!(3));
    }
}
