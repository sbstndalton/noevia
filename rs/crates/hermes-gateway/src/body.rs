//! Request bodies. Hermes reads fields that choose a model or provider, claim an author, or name an
//! existing session or response; none of that may pass unchecked.
//!
//! * every body route has a field allowlist; any other field refuses the request;
//! * `model` may only be Hermes's virtual name (model choice is Noevia's, not the client's);
//! * `session_id` and `previous_response_id` are returned for the ownership check;
//! * the body sent upstream is re-serialised from what was checked, so a duplicated key or an odd
//!   encoding cannot read differently on the other side;
//! * routes that take no body get none.

use crate::approvals::{valid_request_id, Answer};
use crate::identity::AuthVia;
use crate::ledger::Kind;
use crate::routes::{Route, RunOp, SessionOp};
use serde_json::{Map, Value};

/// Largest request body read from a client.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

/// The only model name a client may send: Hermes's "use the configured default".
pub const VIRTUAL_MODEL: &str = "hermes-agent";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyRefusal {
    TooLarge,
    /// Not a JSON object.
    NotJson,
    /// A field outside the route's allowlist (name, cut to 40 characters).
    Field(String),
    /// A listed field with a value that is not accepted.
    Value(&'static str),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Checked {
    /// The bytes to send upstream; `None` for a route without a body.
    pub bytes: Option<Vec<u8>>,
    /// Ids the body names, which the account must own.
    pub refs: Vec<(Kind, String)>,
    /// The answer, on the approval route.
    pub approval: Option<Answer>,
}

fn allowed_fields(route: &Route) -> Option<&'static [&'static str]> {
    Some(match route {
        Route::CreateSession => &["title", "system_prompt", "model"],
        Route::Session { op, .. } => match op {
            SessionOp::Patch => &["title", "end_reason", "pinned", "archived", "unread"],
            SessionOp::Fork => &["title"],
            SessionOp::Chat | SessionOp::ChatStream => &[
                "message",
                "input",
                "system_message",
                "instructions",
                "model",
                "stream",
            ],
            SessionOp::Get | SessionOp::Delete | SessionOp::Messages => return None,
        },
        Route::ChatCompletions => &[
            "messages",
            "model",
            "stream",
            "stream_options",
            "temperature",
            "top_p",
            "max_tokens",
            "max_completion_tokens",
            "stop",
            "n",
            "seed",
            "presence_penalty",
            "frequency_penalty",
        ],
        Route::CreateResponse => &[
            "input",
            "instructions",
            "previous_response_id",
            "conversation",
            "conversation_history",
            "model",
            "stream",
            "store",
            "truncation",
            "temperature",
            "max_output_tokens",
            "metadata",
        ],
        Route::CreateRun => &[
            "input",
            "instructions",
            "session_id",
            "previous_response_id",
            "conversation_history",
            "model",
            "stream",
        ],
        Route::Run { op, .. } => match op {
            RunOp::Approval => &["request_id", "execution_generation", "choice"],
            RunOp::Clarify => &["request_id", "execution_generation", "answer"],
            RunOp::Steer => &["input", "message", "text"],
            RunOp::Get | RunOp::Events | RunOp::Stop => return None,
        },
        Route::Health
        | Route::Models
        | Route::Capabilities
        | Route::Skills
        | Route::Toolsets
        | Route::ListSessions
        | Route::GetResponse { .. }
        | Route::DeleteResponse { .. } => return None,
    })
}

/// Checks `raw` for `route`. `via` narrows what a non-browser client may approve.
pub fn check(route: &Route, via: &AuthVia, raw: &[u8]) -> Result<Checked, BodyRefusal> {
    let Some(allowed) = allowed_fields(route) else {
        return Ok(Checked::default()); // whatever the client sent is not forwarded
    };
    if raw.len() > MAX_BODY_BYTES {
        return Err(BodyRefusal::TooLarge);
    }
    let mut object: Map<String, Value> = if raw.is_empty() {
        Map::new()
    } else {
        serde_json::from_slice(raw).map_err(|_| BodyRefusal::NotJson)?
    };
    if let Some(field) = object.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(BodyRefusal::Field(field.chars().take(40).collect()));
    }
    if let Some(model) = object.get("model") {
        if model.as_str() != Some(VIRTUAL_MODEL) {
            return Err(BodyRefusal::Value("model"));
        }
    }
    let mut refs = Vec::new();
    for (field, kind) in [
        ("session_id", Kind::Session),
        ("previous_response_id", Kind::Response),
    ] {
        match object.get(field) {
            None => {}
            Some(Value::Null) => {
                object.remove(field);
            }
            Some(Value::String(id)) if crate::headers::valid_session_id(id) => {
                refs.push((kind, id.clone()));
            }
            Some(_) => return Err(BodyRefusal::Value(field)),
        }
    }
    // A conversation name is looked up inside the account's own response store; a non-string could
    // be read as something else.
    if object
        .get("conversation")
        .is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|s| s.len() > 256))
    {
        return Err(BodyRefusal::Value("conversation"));
    }
    let approval = if matches!(
        route,
        Route::Run {
            op: RunOp::Approval,
            ..
        }
    ) {
        Some(answer(&object, via)?)
    } else {
        None
    };
    let bytes = serde_json::to_vec(&object).map_err(|_| BodyRefusal::NotJson)?;
    Ok(Checked {
        bytes: Some(bytes),
        refs,
        approval,
    })
}

/// One answer to one named prompt. There is no standing "always" grant from any client, and only
/// a signed-in browser may grant for the rest of a session.
fn answer(object: &Map<String, Value>, via: &AuthVia) -> Result<Answer, BodyRefusal> {
    let request_id = object
        .get("request_id")
        .and_then(Value::as_str)
        .filter(|id| valid_request_id(id))
        .ok_or(BodyRefusal::Value("request_id"))?;
    let generation = object
        .get("execution_generation")
        .and_then(Value::as_i64)
        .ok_or(BodyRefusal::Value("execution_generation"))?;
    let choice = match object.get("choice").and_then(Value::as_str) {
        Some("once") => "once",
        Some("deny") => "deny",
        Some("session") if matches!(via, AuthVia::BrowserSession) => "session",
        _ => return Err(BodyRefusal::Value("choice")),
    };
    Ok(Answer {
        request_id: request_id.to_string(),
        generation,
        choice,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_op(op: RunOp) -> Route {
        Route::Run {
            id: "run_1".into(),
            op,
        }
    }

    fn browser(route: &Route, raw: &str) -> Result<Checked, BodyRefusal> {
        check(route, &AuthVia::BrowserSession, raw.as_bytes())
    }

    #[test]
    fn model_provider_author_and_chosen_ids_are_refused() {
        let chat = Route::Session {
            id: "s".into(),
            op: SessionOp::Chat,
        };
        for (route, body, field) in [
            (&chat, r#"{"message":"hi","provider":"x"}"#, "provider"),
            (&chat, r#"{"message":"hi","author":{"id":"b"}}"#, "author"),
            (
                &chat,
                r#"{"message":"hi","require_model_lock":true}"#,
                "require_model_lock",
            ),
            (
                &chat,
                r#"{"message":"hi","model_options":{}}"#,
                "model_options",
            ),
            (&Route::CreateSession, r#"{"id":"chosen"}"#, "id"),
            (
                &Route::CreateSession,
                r#"{"session_id":"chosen"}"#,
                "session_id",
            ),
            (&Route::CreateSession, r#"{"source":"cli"}"#, "source"),
            (
                &Route::ChatCompletions,
                r#"{"messages":[],"user":"b"}"#,
                "user",
            ),
            (
                &Route::CreateRun,
                r#"{"input":"x","hosted_room_dispatch":{}}"#,
                "hosted_room_dispatch",
            ),
            (
                &run_op(RunOp::Approval),
                r#"{"choice":"once","all":true}"#,
                "all",
            ),
        ] {
            assert_eq!(
                browser(route, body),
                Err(BodyRefusal::Field(field.into())),
                "{body}"
            );
        }
        for model in [r#""other-model""#, "null", "1", r#"["hermes-agent"]"#] {
            assert_eq!(
                browser(&Route::ChatCompletions, &format!(r#"{{"model":{model}}}"#)),
                Err(BodyRefusal::Value("model")),
                "{model}"
            );
        }
        assert!(browser(&Route::ChatCompletions, r#"{"model":"hermes-agent"}"#).is_ok());
    }

    #[test]
    fn named_ids_come_back_for_the_ownership_check() {
        let got = browser(
            &Route::CreateRun,
            r#"{"input":"x","session_id":"s1","previous_response_id":"resp_1"}"#,
        );
        assert_eq!(
            got.map(|c| c.refs),
            Ok(vec![
                (Kind::Session, "s1".to_string()),
                (Kind::Response, "resp_1".to_string())
            ])
        );
        for bad in [
            r#"{"session_id":5}"#,
            r#"{"session_id":"../x"}"#,
            r#"{"session_id":""}"#,
        ] {
            assert_eq!(
                browser(&Route::CreateRun, bad),
                Err(BodyRefusal::Value("session_id")),
                "{bad}"
            );
        }
        assert_eq!(
            browser(&Route::CreateResponse, r#"{"conversation":{"id":"x"}}"#),
            Err(BodyRefusal::Value("conversation"))
        );
    }

    #[test]
    fn upstream_gets_one_reading_of_a_duplicated_key() {
        let got = browser(
            &Route::CreateRun,
            r#"{"session_id":"other","session_id":"mine"}"#,
        );
        let got = got.unwrap_or_default();
        assert_eq!(got.refs, vec![(Kind::Session, "mine".to_string())]);
        assert_eq!(
            got.bytes.as_deref(),
            Some(br#"{"session_id":"mine"}"#.as_slice())
        );
    }

    #[test]
    fn only_objects_and_bounded_sizes() {
        for bad in ["[]", "1", "\"x\"", "{", "{}{}"] {
            assert_eq!(
                browser(&Route::CreateRun, bad),
                Err(BodyRefusal::NotJson),
                "{bad}"
            );
        }
        let big = vec![b' '; MAX_BODY_BYTES + 1];
        assert_eq!(
            check(&Route::CreateRun, &AuthVia::BrowserSession, &big),
            Err(BodyRefusal::TooLarge)
        );
        assert_eq!(
            browser(&run_op(RunOp::Stop), "anything"),
            Ok(Checked::default())
        );
    }

    #[test]
    fn approvals_name_one_prompt_and_never_grant_for_ever() {
        let approval = run_op(RunOp::Approval);
        let body = |choice: &str| {
            format!(r#"{{"request_id":"q","execution_generation":1,"choice":"{choice}"}}"#)
        };
        let app = AuthVia::HermesAppKey { key_id: "k".into() };
        for via in [&AuthVia::BrowserSession, &AuthVia::DeviceToken, &app] {
            for ok in ["once", "deny"] {
                assert!(check(&approval, via, body(ok).as_bytes()).is_ok(), "{ok}");
            }
            for bad in ["always", "ALWAYS", "approve", "allow", " once", ""] {
                assert_eq!(
                    check(&approval, via, body(bad).as_bytes()),
                    Err(BodyRefusal::Value("choice")),
                    "{bad} {via:?}"
                );
            }
        }
        assert!(browser(&approval, &body("session")).is_ok());
        for via in [&AuthVia::DeviceToken, &app] {
            assert_eq!(
                check(&approval, via, body("session").as_bytes()),
                Err(BodyRefusal::Value("choice"))
            );
        }
        // Without both ids Hermes would answer whichever prompt is oldest.
        for (bad, field) in [
            (r#"{"choice":"once"}"#, "request_id"),
            (
                r#"{"request_id":"","execution_generation":1,"choice":"once"}"#,
                "request_id",
            ),
            (
                r#"{"request_id":7,"execution_generation":1,"choice":"once"}"#,
                "request_id",
            ),
            (
                r#"{"request_id":"q","choice":"once"}"#,
                "execution_generation",
            ),
            (
                r#"{"request_id":"q","execution_generation":"1","choice":"once"}"#,
                "execution_generation",
            ),
        ] {
            assert_eq!(
                browser(&approval, bad),
                Err(BodyRefusal::Value(field)),
                "{bad}"
            );
        }
    }
}
