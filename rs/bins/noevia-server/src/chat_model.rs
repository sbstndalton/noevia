//! Per-chat model choice (`NOEVIA_FEATURE_PER_CHAT_MODEL`, the `perChatModel` flag, default off).
//!
//! `POST /api/chat` may carry two optional top-level fields, the names and meaning a project uses:
//! `routing` (`"auto"` or `"manual"`) and `model` (a string). The body is authoritative for that
//! turn, and the choice outranks the project's, which outranks the account default.
//!
//! | body | meaning |
//! |---|---|
//! | neither (or both `null`) | [`Choice::Inherit`]: the project's setting, else the account default, as before |
//! | `routing: "auto"` | [`Choice::Auto`]: true Auto, even in a project whose own model is manual |
//! | `model: "x"` (`routing` absent or `"manual"`) | [`Choice::Manual`] with that model |
//!
//! Anything else is [`Invalid`]: an unknown `routing`, a `model` that is not a string (or is empty
//! or longer than [`MODEL_MAX_UNITS`] UTF-16 units), `routing: "manual"` with no model, `routing:
//! "auto"` with a model. It is a 400 with the fixed code [`INVALID_CODE`], never silently ignored.
//! The web sends `model: null` beside `routing: "auto"` when the chat held a model before (the saved
//! chat then drops it, see `server-projects` `chats.rs`); on a turn that `null` means nothing.
//!
//! With the flag off none of this is read: the fields are ignored exactly as before.
//!
//! A turn that would go to Node (a defer, or an account the native executor does not run) cannot
//! honour the fields. It is refused with [`DEFERRED_CODE`] ([`deferred_response`]) only when the
//! choice would change the answer: a manual model that is still served, or Auto in a project whose
//! own routing is not auto (`chat_prepare_native::choice_changes_result`). Any other turn (no
//! choice, Auto where the project is Auto too or in a free chat, a model that is gone) is relayed
//! to Node as if it carried no choice, which answers the same.

use axum::body::Body;
use axum::http::{Response, StatusCode};
use js_json::{wtf16, JValue};

use crate::reply;

/// The fixed machine code of a 400 for an invalid `routing` / `model`.
pub const INVALID_CODE: &str = "chat_model_invalid";
/// The fixed machine code of the refusal for a turn that Node would answer.
pub const DEFERRED_CODE: &str = "chat_model_deferred";
/// The longest `model`, in UTF-16 units (the same bound a saved chat holds).
pub const MODEL_MAX_UNITS: usize = server_projects::chats::CHAT_MODEL_MAX;
/// The 400's text.
pub const INVALID_TEXT: &str =
    "The model choice for this chat is not valid. Pick Auto or a model from the list.";

/// What a turn's body chose for its chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// No choice: the project's setting, else the account default.
    Inherit,
    /// Auto, even where the project holds a manual model.
    Auto,
    /// This model (checked and loaded like a project's manual model).
    Manual(String),
}

impl Choice {
    /// A turn that carries a choice (anything but [`Choice::Inherit`]).
    pub fn is_set(&self) -> bool {
        !matches!(self, Choice::Inherit)
    }
}

/// The body's choice is not valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Invalid;

/// Reads the choice from a parsed `POST /api/chat` body (an object).
pub fn parse(body: &JValue) -> Result<Choice, Invalid> {
    let routing = match body.get("routing") {
        v if v.is_nullish() => None,
        JValue::Str(s) if s == "auto" || s == "manual" => Some(s.as_str()),
        _ => return Err(Invalid),
    };
    let model = match body.get("model") {
        v if v.is_nullish() => None,
        JValue::Str(s) if !s.is_empty() && s.encode_utf16().count() <= MODEL_MAX_UNITS => {
            Some(s.as_str())
        }
        _ => return Err(Invalid),
    };
    match (routing, model) {
        (None, None) => Ok(Choice::Inherit),
        (Some("auto"), None) => Ok(Choice::Auto),
        (None | Some("manual"), Some(m)) => Ok(Choice::Manual(m.to_owned())),
        _ => Err(Invalid),
    }
}

/// The choice of a raw body that the edge already took as a JSON object; a body that is not parses
/// as no choice (the turn's own checks answer it).
pub fn from_bytes(bytes: &[u8]) -> Result<Choice, Invalid> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Ok(Choice::Inherit);
    };
    match wtf16::parse(text) {
        Ok(body) if body.is_object() => parse(&body),
        _ => Ok(Choice::Inherit),
    }
}

/// Whether the web is told the feature exists: the switch is on AND the native chat prepare answers
/// turns (`NOEVIA_RUST_CHAT_PREPARE`). Without the native prepare every turn that carries a choice is
/// refused, so the web must not show the choice at all.
pub fn flag_live(switch: bool, native_prepare: bool) -> bool {
    switch && native_prepare
}

/// The `perChatModel` flag in `GET /api/features`: with the switch on, `flags.perChatModel` is
/// `true`. Off, the reply is left exactly as it is (the key is absent, which the web reads as off,
/// as it does from a server that does not know the flag), so the flag is also the rollback.
///
/// The flag is not one of the pinned 23-flag catalog (`server-features`), which mirrors Node's
/// `features.cjs`, so it is added to the reply here and has no admin toggle: the operator sets
/// `NOEVIA_FEATURE_PER_CHAT_MODEL`.
pub fn with_flag(
    enabled: bool,
    method: &str,
    path: &str,
    reply: server_account::Reply,
) -> server_account::Reply {
    if !enabled || method != "GET" || path != "/api/features" || reply.status != 200 {
        return reply;
    }
    let Ok(mut doc) = wtf16::parse(&reply.body) else {
        return reply;
    };
    let JValue::Obj(top) = &mut doc else {
        return reply;
    };
    let Some((_, JValue::Obj(flags))) = top.iter_mut().find(|(k, _)| k == "flags") else {
        return reply;
    };
    wtf16::set(flags, "perChatModel", JValue::Bool(true));
    match wtf16::stringify(&doc) {
        Some(body) => server_account::Reply { body, ..reply },
        None => reply,
    }
}

fn coded(status: StatusCode, error: &str, code: &str) -> Response<Body> {
    let body = wtf16::stringify(&JValue::obj([
        ("error", JValue::from(error)),
        ("code", JValue::from(code)),
    ]))
    .unwrap_or_else(|| "{\"error\":\"Request failed\"}".to_owned());
    reply::json_text(status, body, true)
}

/// 400 `{ error, code: "chat_model_invalid" }`.
pub fn invalid_response() -> Response<Body> {
    coded(StatusCode::BAD_REQUEST, INVALID_TEXT, INVALID_CODE)
}

/// The refusal's text: which choice was refused and why, and what to do instead (never "choose Auto"
/// for a choice that was Auto).
pub fn deferred_text(choice: &Choice) -> String {
    match choice {
        Choice::Manual(model) => format!(
            "This message cannot be answered with the model chosen for this chat ({model}): this kind of message is handled by a part of the app that does not take a model chosen for one chat yet. Clear the model choice for this chat to use the project's or the account's setting, or try again later."
        ),
        Choice::Auto => "This message cannot be answered with Auto chosen for this chat: its project uses a model of its own, and this kind of message is handled by a part of the app that cannot override the project's setting yet. Clear the choice for this chat to use the project's model, or try again later.".to_owned(),
        Choice::Inherit => "This message cannot be answered right now. Try again later.".to_owned(),
    }
}

/// 409 `{ error, code: "chat_model_deferred" }`: the turn would go to Node, which ignores the choice,
/// and the choice would have changed the answer.
pub fn deferred_response(choice: &Choice) -> Response<Body> {
    coded(StatusCode::CONFLICT, &deferred_text(choice), DEFERRED_CODE)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn choice(body: &str) -> Result<Choice, Invalid> {
        parse(&wtf16::parse(body).unwrap())
    }

    #[test]
    fn no_fields_is_no_choice() {
        assert_eq!(choice("{}"), Ok(Choice::Inherit));
        assert_eq!(
            choice(r#"{"routing":null,"model":null}"#),
            Ok(Choice::Inherit)
        );
    }

    #[test]
    fn auto_manual_and_a_model_alone() {
        assert_eq!(choice(r#"{"routing":"auto"}"#), Ok(Choice::Auto));
        assert_eq!(
            choice(r#"{"routing":"auto","model":null}"#),
            Ok(Choice::Auto)
        );
        assert_eq!(
            choice(r#"{"routing":"manual","model":"m"}"#),
            Ok(Choice::Manual("m".into()))
        );
        assert_eq!(choice(r#"{"model":"m"}"#), Ok(Choice::Manual("m".into())));
    }

    #[test]
    fn anything_else_is_invalid() {
        for body in [
            r#"{"routing":"fast"}"#,
            r#"{"routing":"AUTO"}"#,
            r#"{"routing":1}"#,
            r#"{"routing":true}"#,
            r#"{"routing":{}}"#,
            r#"{"model":5}"#,
            r#"{"model":true}"#,
            r#"{"model":["m"]}"#,
            r#"{"model":""}"#,
            r#"{"routing":"manual"}"#,
            r#"{"routing":"auto","model":"m"}"#,
            r#"{"routing":"manual","model":null}"#,
        ] {
            assert_eq!(choice(body), Err(Invalid), "{body}");
        }
        let long = "m".repeat(MODEL_MAX_UNITS + 1);
        assert_eq!(choice(&format!(r#"{{"model":"{long}"}}"#)), Err(Invalid));
        let fits = "m".repeat(MODEL_MAX_UNITS);
        assert!(choice(&format!(r#"{{"model":"{fits}"}}"#)).is_ok());
    }

    #[test]
    fn a_body_that_is_not_an_object_has_no_choice() {
        assert_eq!(from_bytes(b"[1]"), Ok(Choice::Inherit));
        assert_eq!(from_bytes(b"not json"), Ok(Choice::Inherit));
        assert_eq!(from_bytes(&[0xff, 0xfe]), Ok(Choice::Inherit));
        assert_eq!(
            from_bytes(br#"{"routing":"x"}"#),
            Err(Invalid),
            "an object is read"
        );
    }

    fn features_reply(status: u16) -> server_account::Reply {
        server_account::Reply {
            status,
            body: r#"{"flags":{"toolGate":false,"routingModes":true}}"#.to_owned(),
            cookies: vec!["c=1".to_owned()],
            headers: vec![("x".to_owned(), "y".to_owned())],
        }
    }

    #[test]
    fn the_flag_is_added_only_when_on_and_only_to_the_features_reply() {
        let base = features_reply(200);
        // Off: the reply is untouched, byte for byte.
        assert_eq!(with_flag(false, "GET", "/api/features", base.clone()), base);
        // On: only `flags.perChatModel` is added; the rest of the reply stays.
        let on = with_flag(true, "GET", "/api/features", base.clone());
        assert_eq!(
            on.body,
            r#"{"flags":{"toolGate":false,"routingModes":true,"perChatModel":true}}"#
        );
        assert_eq!(
            (on.status, on.cookies, on.headers),
            (200, base.cookies.clone(), base.headers.clone())
        );
        // Another path, another method or an error reply is left alone.
        assert_eq!(
            with_flag(true, "GET", "/api/admin/features", base.clone()),
            base
        );
        assert_eq!(with_flag(true, "POST", "/api/features", base.clone()), base);
        let failed = features_reply(503);
        assert_eq!(
            with_flag(true, "GET", "/api/features", failed.clone()),
            failed
        );
        let odd = server_account::Reply {
            body: "[1]".into(),
            ..base.clone()
        };
        assert_eq!(with_flag(true, "GET", "/api/features", odd.clone()), odd);
    }

    #[test]
    fn the_refusals_carry_a_fixed_code() {
        assert_eq!(invalid_response().status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            deferred_response(&Choice::Auto).status(),
            StatusCode::CONFLICT
        );
    }

    #[test]
    fn the_flag_needs_the_switch_and_native_prepare() {
        let base = features_reply(200);
        for (switch, prepare, shown) in [
            (true, true, true),
            (true, false, false),
            (false, true, false),
            (false, false, false),
        ] {
            let out = with_flag(
                flag_live(switch, prepare),
                "GET",
                "/api/features",
                base.clone(),
            );
            assert_eq!(
                out.body.contains(r#""perChatModel":true"#),
                shown,
                "switch {switch} prepare {prepare}"
            );
            if !shown {
                assert_eq!(out, base, "absent means byte for byte today's reply");
            }
        }
    }

    #[test]
    fn the_deferred_text_names_the_refused_choice_and_never_says_choose_auto() {
        let manual = deferred_text(&Choice::Manual("alt-model".into()));
        assert!(manual.contains("alt-model"), "{manual}");
        let auto = deferred_text(&Choice::Auto);
        assert!(auto.contains("Auto chosen for this chat"), "{auto}");
        assert!(auto.contains("project"), "{auto}");
        for text in [&manual, &auto] {
            assert!(!text.contains("Choose Auto"), "{text}");
            assert!(!text.contains("choose Auto"), "{text}");
        }
    }
}
