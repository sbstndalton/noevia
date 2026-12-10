//! Request classes, tickets and the queue endpoint of the gate.
//!
//! Every request that may wait for the chat slot carries a class (`x-noevia-class: user | agent |
//! background`) and may carry a ticket (`x-noevia-ticket`, an opaque id of at most 64 characters of
//! `[A-Za-z0-9_-]`) by which its place in the queue is read back with `GET /internal/queue?ticket=`.
//! `GET /internal/queue` answers for the whole queue (counts only, every lane).
//!
//! When `INFERENCE_GATE_CLASS_TOKEN` is set, a request is honoured as `user` or `agent` only if it
//! also carries that secret in `x-noevia-class-token`; without it the request is served as the
//! default class (`INFERENCE_GATE_DEFAULT_CLASS`, `background` unless set). The secret is never
//! logged.
//!
//! Background work yields to people by polling the web server's `GET /api/inference/queue` (the
//! same global counts): `waiting > 0` means somebody is queued, so a long job should pause between
//! steps. Nothing else is needed on the agent side.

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
/// header, or `user`/`agent` without the right token when one is configured, is `default`.
pub(crate) fn class_of(headers: &HeaderMap, default: Priority, token: Option<&str>) -> Priority {
    let Some(asked) = single(headers, CLASS_HEADER).and_then(Priority::parse) else {
        return default;
    };
    if asked == Priority::Background {
        return asked;
    }
    match token {
        None => asked,
        Some(token) => match single(headers, CLASS_TOKEN_HEADER) {
            Some(given) if token_matches(given, token) => asked,
            _ => default,
        },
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
            gate.cfg.class_token.as_deref(),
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
        assert_eq!(class_of(&headers(&[]), bg, None), bg);
        assert_eq!(
            class_of(&headers(&[(CLASS_HEADER, "user")]), bg, None),
            Priority::User
        );
        assert_eq!(
            class_of(&headers(&[(CLASS_HEADER, "AGENT")]), bg, None),
            Priority::Agent
        );
        for bad in ["", "admin", "user ", " user", "users", "user,agent"] {
            assert_eq!(
                class_of(&headers(&[(CLASS_HEADER, bad)]), bg, None),
                bg,
                "{bad:?}"
            );
        }
        // Two class headers are ambiguous: the default.
        assert_eq!(
            class_of(
                &headers(&[(CLASS_HEADER, "user"), (CLASS_HEADER, "user")]),
                bg,
                None
            ),
            bg
        );
    }

    #[test]
    fn the_default_class_applies_when_nothing_valid_is_asked() {
        assert_eq!(
            class_of(&headers(&[]), Priority::Agent, None),
            Priority::Agent
        );
        assert_eq!(
            class_of(
                &headers(&[(CLASS_HEADER, "nonsense")]),
                Priority::Agent,
                None
            ),
            Priority::Agent
        );
    }

    #[test]
    fn user_and_agent_need_the_token_when_one_is_set() {
        let bg = Priority::Background;
        let secret = Some("s3cret-token");
        let none = headers(&[(CLASS_HEADER, "user")]);
        assert_eq!(class_of(&none, bg, secret), bg);
        let wrong = headers(&[(CLASS_HEADER, "user"), (CLASS_TOKEN_HEADER, "nope")]);
        assert_eq!(class_of(&wrong, bg, secret), bg);
        let right = headers(&[(CLASS_HEADER, "user"), (CLASS_TOKEN_HEADER, "s3cret-token")]);
        assert_eq!(class_of(&right, bg, secret), Priority::User);
        let agent = headers(&[
            (CLASS_HEADER, "agent"),
            (CLASS_TOKEN_HEADER, "s3cret-token"),
        ]);
        assert_eq!(class_of(&agent, bg, secret), Priority::Agent);
        // Asking for background needs nothing, and a token alone changes nothing.
        let low = headers(&[(CLASS_HEADER, "background")]);
        assert_eq!(
            class_of(&low, Priority::Agent, secret),
            Priority::Background
        );
        let only = headers(&[(CLASS_TOKEN_HEADER, "s3cret-token")]);
        assert_eq!(class_of(&only, bg, secret), bg);
        // Two token headers are ambiguous.
        let twice = headers(&[
            (CLASS_HEADER, "user"),
            (CLASS_TOKEN_HEADER, "s3cret-token"),
            (CLASS_TOKEN_HEADER, "s3cret-token"),
        ]);
        assert_eq!(class_of(&twice, bg, secret), bg);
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
