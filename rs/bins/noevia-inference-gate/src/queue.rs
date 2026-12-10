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

/// The class a request is served as: what it asks for (`default` when it names none, or names
/// something that is not exactly one class word), never more than its credential allows. The user
/// token allows `user`, the agent token `agent`; a request without a credential, with a wrong one,
/// or for a lane whose token is not configured is `background`, whatever it asks for and whatever
/// the default class is. Two class or two token headers are ambiguous: the default class, still
/// capped by the credential.
pub(crate) fn class_of(
    headers: &HeaderMap,
    default: Priority,
    user_token: Option<&str>,
    agent_token: Option<&str>,
) -> Priority {
    let ceiling = match single(headers, CLASS_TOKEN_HEADER) {
        Some(given) if user_token.is_some_and(|t| token_matches(given, t)) => Priority::User,
        Some(given) if agent_token.is_some_and(|t| token_matches(given, t)) => Priority::Agent,
        _ => return Priority::Background,
    };
    let asked = single(headers, CLASS_HEADER)
        .and_then(Priority::parse)
        .unwrap_or(default);
    asked.min(ceiling)
}

/// The ticket a request carries, when it is a valid one (an invalid one is ignored).
pub(crate) fn ticket_of(headers: &HeaderMap) -> Option<String> {
    single(headers, TICKET_HEADER)
        .filter(|t| valid_ticket(t))
        .map(str::to_owned)
}

/// Whether a chunk of the router's answer carries a real answer token: a non-empty `content`,
/// `reasoning_content`, `reasoning` or `text` string. A role-only first chunk, an empty delta, a
/// comment or `[DONE]` is not one. Chunks are read as they arrive, so a token split across two
/// chunks counts when its text starts in the second.
pub(crate) fn has_token(chunk: &[u8]) -> bool {
    const KEYS: [&[u8]; 4] = [
        b"\"content\":\"",
        b"\"reasoning_content\":\"",
        b"\"reasoning\":\"",
        b"\"text\":\"",
    ];
    KEYS.iter().any(|key| {
        chunk
            .windows(key.len())
            .enumerate()
            .any(|(at, w)| w == *key && chunk.get(at + key.len()).is_some_and(|b| *b != b'\"'))
    })
}

/// A ticket is claimed by one request. It is kept only when nothing known uses it yet (a request
/// that waits, holds a lease or is in its prefill), and, for a generation under a lease, only when
/// it is the ticket of the request that took that lease: a different caller cannot read or
/// disturb another's ticket.
pub(crate) fn claim_ticket(
    gate: &Gate,
    lease: Option<inference_admission::LeaseKey>,
    mut meta: ArrivalMeta,
) -> ArrivalMeta {
    let Some(ticket) = meta.ticket.clone() else {
        return meta;
    };
    let inner = gate.lock();
    let ok = match lease {
        Some(lease) => {
            inner.sched.lease_ticket(lease) == Some(ticket.as_str())
                && !inner.prefill.contains(&ticket)
        }
        None => !inner.prefill.contains(&ticket) && !inner.sched.ticket_in_use(&ticket),
    };
    if !ok {
        meta.ticket = None;
    }
    meta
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

/// Who may read the queue: the holder of the gate's admin (service) token when one is set,
/// otherwise only a gate that listens on loopback. Counts and positions are not for anyone who
/// can merely reach the port.
fn may_read(gate: &Gate, headers: &HeaderMap) -> bool {
    if gate.cfg.admin_token.is_some() {
        gate.admin(headers)
    } else {
        gate.cfg.listen.ip().is_loopback()
    }
}

/// `GET /internal/queue[?ticket=<id>]`.
pub(crate) fn queue_endpoint(
    gate: &Arc<Gate>,
    headers: &HeaderMap,
    query: Option<&str>,
) -> Response {
    if !may_read(gate, headers) {
        return respond::json(
            403,
            &serde_json::json!({ "error": { "code": "admin_required", "message": "The queue needs the gate's service token.", "type": "gate_error", "retryable": false } }),
        );
    }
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
#[allow(clippy::unwrap_used, clippy::panic)]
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

    const U: Option<&str> = Some("user-token");
    const A: Option<&str> = Some("agent-token");

    fn ask(class: Option<&str>, token: Option<&str>, default: Priority) -> Priority {
        let mut pairs = Vec::new();
        if let Some(c) = class {
            pairs.push((CLASS_HEADER, c));
        }
        if let Some(t) = token {
            pairs.push((CLASS_TOKEN_HEADER, t));
        }
        class_of(&headers(&pairs), default, U, A)
    }

    #[test]
    fn class_words_are_exact_and_case_insensitive() {
        let bg = Priority::Background;
        assert_eq!(ask(Some("user"), Some("user-token"), bg), Priority::User);
        assert_eq!(ask(Some("USER"), Some("user-token"), bg), Priority::User);
        assert_eq!(ask(Some("AGENT"), Some("user-token"), bg), Priority::Agent);
        // Not exactly a class word: the default (here agent), capped by the credential.
        for bad in ["", "admin", "user ", " user", "users", "user,agent"] {
            assert_eq!(
                ask(Some(bad), Some("user-token"), Priority::Agent),
                Priority::Agent,
                "{bad:?}"
            );
        }
        // Two class headers are ambiguous: the default.
        let twice = headers(&[
            (CLASS_HEADER, "user"),
            (CLASS_HEADER, "user"),
            (CLASS_TOKEN_HEADER, "user-token"),
        ]);
        assert_eq!(class_of(&twice, Priority::Agent, U, A), Priority::Agent);
    }

    #[test]
    fn unauthenticated_is_background_whatever_the_default_class_is() {
        for default in [Priority::Background, Priority::Agent, Priority::User] {
            assert_eq!(ask(None, None, default), Priority::Background);
            assert_eq!(ask(Some("user"), None, default), Priority::Background);
            assert_eq!(
                ask(Some("agent"), Some("nope"), default),
                Priority::Background
            );
            // No tokens configured at all: nobody is authenticated.
            let h = headers(&[(CLASS_HEADER, "user"), (CLASS_TOKEN_HEADER, "user-token")]);
            assert_eq!(class_of(&h, default, None, None), Priority::Background);
        }
    }

    #[test]
    fn lanes_are_bound_to_their_credential() {
        let bg = Priority::Background;
        assert_eq!(ask(Some("user"), Some("user-token"), bg), Priority::User);
        assert_eq!(ask(Some("agent"), Some("agent-token"), bg), Priority::Agent);
        assert_eq!(ask(Some("agent"), Some("user-token"), bg), Priority::Agent);
        // The agent credential never reaches the user lane: it is capped at agent.
        assert_eq!(ask(Some("user"), Some("agent-token"), bg), Priority::Agent);
        // No class word: the default, capped by the credential.
        assert_eq!(
            ask(None, Some("user-token"), Priority::User),
            Priority::User
        );
        assert_eq!(
            ask(None, Some("agent-token"), Priority::User),
            Priority::Agent
        );
        assert_eq!(ask(None, Some("user-token"), bg), bg);
        // A lane without a configured token cannot be reached with any value.
        let h = headers(&[(CLASS_HEADER, "user"), (CLASS_TOKEN_HEADER, "user-token")]);
        assert_eq!(class_of(&h, bg, None, A), bg);
        // Background asked for needs nothing but a credential and changes nothing.
        assert_eq!(
            ask(Some("background"), Some("user-token"), Priority::User),
            bg
        );
        // Two token headers are ambiguous: unauthenticated.
        let twice = headers(&[
            (CLASS_HEADER, "user"),
            (CLASS_TOKEN_HEADER, "user-token"),
            (CLASS_TOKEN_HEADER, "user-token"),
        ]);
        assert_eq!(class_of(&twice, bg, U, A), bg);
    }

    #[test]
    fn only_a_real_answer_token_ends_the_prefill() {
        for yes in [
            r#"data: {"choices":[{"delta":{"content":"Hi"}}]}"#,
            r#"data: {"choices":[{"delta":{"reasoning_content":"hm"}}]}"#,
            r#"{"choices":[{"message":{"content":"All of it"}}]}"#,
        ] {
            assert!(has_token(yes.as_bytes()), "{yes}");
        }
        for no in [
            r#"data: {"choices":[{"delta":{"role":"assistant","content":""}}]}"#,
            r#"data: {"choices":[{"delta":{"role":"assistant"}}]}"#,
            ": keep-alive\n\n",
            "data: [DONE]",
            "",
        ] {
            assert!(!has_token(no.as_bytes()), "{no}");
        }
    }

    fn a_gate() -> Arc<Gate> {
        Gate::new(crate::GateConfig::defaults(
            "127.0.0.1:0".parse().unwrap(),
            "http://127.0.0.1:1".into(),
        ))
    }

    fn with_ticket(t: &str) -> ArrivalMeta {
        ArrivalMeta {
            class: Priority::Background,
            ticket: Some(t.to_owned()),
        }
    }

    #[test]
    fn a_ticket_belongs_to_the_request_that_took_it() {
        use inference_admission::{Admission, Arrival, WaitKind};
        let gate = a_gate();
        let lease = gate.with(|inner, now| {
            match inner.sched.arrive_meta(
                now,
                "m",
                WaitKind::Lease,
                None,
                1_000,
                None,
                with_ticket("t-a"),
            ) {
                Arrival::Admitted(Admission::Lease(k)) => k,
                other => panic!("expected a lease, got {other:?}"),
            }
        });
        // The generation under that lease may name the lease's ticket, and no other.
        assert_eq!(
            claim_ticket(&gate, Some(lease), with_ticket("t-a"))
                .ticket
                .as_deref(),
            Some("t-a")
        );
        assert_eq!(
            claim_ticket(&gate, Some(lease), with_ticket("t-b")).ticket,
            None
        );
        assert_eq!(
            claim_ticket(&gate, Some(lease), ArrivalMeta::default()).ticket,
            None
        );
        // A request without a lease cannot take a ticket that a lease holds.
        assert_eq!(claim_ticket(&gate, None, with_ticket("t-a")).ticket, None);
        // A fresh ticket passes, until it is in its prefill.
        assert_eq!(
            claim_ticket(&gate, None, with_ticket("t-c"))
                .ticket
                .as_deref(),
            Some("t-c")
        );
        gate.lock().prefill.insert("t-c".into());
        assert_eq!(claim_ticket(&gate, None, with_ticket("t-c")).ticket, None);
        assert_eq!(
            claim_ticket(&gate, Some(lease), with_ticket("t-c")).ticket,
            None
        );
        // A lease of another caller is not reachable with this ticket either.
        let other = gate.with(|inner, now| {
            match inner.sched.arrive_meta(
                now,
                "m",
                WaitKind::Lease,
                None,
                1_000,
                None,
                with_ticket("t-z"),
            ) {
                Arrival::Admitted(Admission::Lease(k)) => k,
                other => panic!("expected a lease, got {other:?}"),
            }
        });
        assert_eq!(
            claim_ticket(&gate, Some(other), with_ticket("t-a")).ticket,
            None
        );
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
