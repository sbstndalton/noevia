//! Request/response types, validation and exact refusal sentences for Novie asking a bigger model.

use crate::hermes_diary_bridge::is_safe_ascii_id;
use axum::http::StatusCode;
use cli_runner_proto::Cli;
use serde::{de, Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fmt;

/// Maximum question length in UTF-8 bytes.
pub const MAX_QUESTION_BYTES: usize = 16 * 1024;
/// Maximum HTTP request body size for `POST /api/novie/v1/ask`.
pub const MAX_BODY_BYTES: usize = 64 * 1024;
/// Maximum number of chats accepted in `chats` before refusing as unclear (`ask_diary`).
pub const MAX_CHATS: usize = 32;
/// How long an answer remains fetchable by Novie on `GET /api/novie/v1/ask/{id}` (seconds).
pub const FETCH_WINDOW_S: i64 = 3600;
/// Maximum wait time for one long-poll on `GET /api/novie/v1/ask/{id}`.
pub const POLL_WAIT_SECS: u64 = 20;
/// Maximum runtime of one question before stopping with `ask_too_long`.
pub const QUESTION_TIMEOUT_SECS: u64 = 10 * 60;
/// Default pause length when a provider hits a limit without a reset time, or after 3 failures in a row.
pub const DEFAULT_PAUSE_S: i64 = 3600;
/// Consecutive failures that trigger a pause.
pub const FAILURES_TO_PAUSE: u32 = 3;
/// Truncation limit for question/answer in the admin list (`GET /api/novie-door/asks`).
pub const LIST_TEXT_CHARS: usize = 2000;
/// Max kept ask entries and max age (seconds).
pub const MAX_STORED_ASKS: usize = 500;
pub const MAX_ASK_AGE_S: i64 = 30 * 24 * 3600;
/// Max answer size retained from a provider (bytes).
pub const MAX_ANSWER_BYTES: usize = 256 * 1024;
/// Rolling window for `used` counts on the admin page (seconds).
pub const HOUR_S: i64 = 3600;
pub const DAY_S: i64 = 24 * 3600;

/// Providers available for sign-in asking (first version: sign-ins only).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AskProviderId {
    Claude,
    Chatgpt,
    Gemini,
}

impl AskProviderId {
    pub const ALL: [AskProviderId; 3] = [
        AskProviderId::Claude,
        AskProviderId::Chatgpt,
        AskProviderId::Gemini,
    ];

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "claude" => Some(Self::Claude),
            "chatgpt" => Some(Self::Chatgpt),
            "gemini" => Some(Self::Gemini),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Chatgpt => "chatgpt",
            Self::Gemini => "gemini",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Chatgpt => "ChatGPT",
            Self::Gemini => "Gemini",
        }
    }

    pub const fn cli(self) -> Cli {
        match self {
            Self::Claude => Cli::Claude,
            Self::Chatgpt => Cli::Codex,
            Self::Gemini => Cli::Agy,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TurnKind {
    His,
    Own,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Way {
    Noevia,
    Beat,
    T3,
    App,
}

/// Validated request body from `POST /api/novie/v1/ask`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskRequest {
    pub question: String,
    pub model: AskProviderId,
    pub chats: Vec<String>,
    pub turn: TurnKind,
    pub way: Way,
    /// True when `chats` exceeded [`MAX_CHATS`], contained `"unknown"`, or had an unsafe id.
    /// Passes body syntax check so check 5 refuses it with `ask_diary` (403).
    pub chats_unclear: bool,
}

/// Strict parser that rejects missing, extra, or duplicate keys.
struct RawAskBody {
    question: String,
    model: String,
    chats: Vec<String>,
    turn: String,
    way: String,
}

impl<'de> Deserialize<'de> for RawAskBody {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RawVisitor;
        impl<'de> de::Visitor<'de> for RawVisitor {
            type Value = RawAskBody;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object with exactly question, model, chats, turn and way")
            }

            fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<RawAskBody, A::Error> {
                let mut seen = HashSet::new();
                let mut question = None;
                let mut model = None;
                let mut chats = None;
                let mut turn = None;
                let mut way = None;

                while let Some(key) = map.next_key::<String>()? {
                    if !seen.insert(key.clone()) {
                        return Err(de::Error::custom("duplicate field"));
                    }
                    match key.as_str() {
                        "question" => question = Some(map.next_value::<String>()?),
                        "model" => model = Some(map.next_value::<String>()?),
                        "chats" => chats = Some(map.next_value::<Vec<String>>()?),
                        "turn" => turn = Some(map.next_value::<String>()?),
                        "way" => way = Some(map.next_value::<String>()?),
                        _ => return Err(de::Error::custom("unknown field")),
                    }
                }

                Ok(RawAskBody {
                    question: question.ok_or_else(|| de::Error::missing_field("question"))?,
                    model: model.ok_or_else(|| de::Error::missing_field("model"))?,
                    chats: chats.ok_or_else(|| de::Error::missing_field("chats"))?,
                    turn: turn.ok_or_else(|| de::Error::missing_field("turn"))?,
                    way: way.ok_or_else(|| de::Error::missing_field("way"))?,
                })
            }
        }
        deserializer.deserialize_map(RawVisitor)
    }
}

/// Parses and validates `POST /api/novie/v1/ask` bytes.
pub fn parse_ask_body(bytes: &[u8]) -> Result<AskRequest, AskRefusal> {
    if bytes.is_empty() || bytes.len() > MAX_BODY_BYTES {
        return Err(AskRefusal::Bad);
    }
    let raw: RawAskBody = serde_json::from_slice(bytes).map_err(|_| AskRefusal::Bad)?;
    if raw.question.is_empty()
        || raw.question.len() > MAX_QUESTION_BYTES
        || raw.question.contains('\0')
        || raw.question.trim().is_empty()
    {
        return Err(AskRefusal::Bad);
    }
    let model = AskProviderId::parse(&raw.model).ok_or(AskRefusal::Bad)?;
    let turn = match raw.turn.as_str() {
        "his" => TurnKind::His,
        "own" => TurnKind::Own,
        _ => return Err(AskRefusal::Bad),
    };
    let way = match raw.way.as_str() {
        "noevia" => Way::Noevia,
        "beat" => Way::Beat,
        "t3" => Way::T3,
        "app" => Way::App,
        _ => return Err(AskRefusal::Bad),
    };
    if raw.chats.is_empty() {
        return Err(AskRefusal::Bad);
    }
    let chats_unclear = raw.chats.len() > MAX_CHATS
        || raw
            .chats
            .iter()
            .any(|c| c == "unknown" || !is_safe_ascii_id(c));
    Ok(AskRequest {
        question: raw.question,
        model,
        chats: raw.chats,
        turn,
        way,
        chats_unclear,
    })
}

/// Checks the allowed `(turn, way)` pairs (Dec 25: `his`+`noevia` and `own`+`beat`).
pub fn check_turn_and_way(turn: TurnKind, way: Way) -> Result<(), AskRefusal> {
    match (turn, way) {
        (_, Way::T3 | Way::App) => Err(AskRefusal::Way),
        (TurnKind::His, Way::Noevia) | (TurnKind::Own, Way::Beat) => Ok(()),
        (TurnKind::His, Way::Beat) | (TurnKind::Own, Way::Noevia) => Err(AskRefusal::Bad),
    }
}

/// Refusal codes before a question starts (section 6b of BIGGER-MODEL-BUILD.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskRefusal {
    Off,
    Limit(i64),
    Paused(i64),
    Diary,
    OwnTurn,
    Way,
    DiaryAccount,
    NotReady,
    Busy,
    Money,
    Bad,
    Unavailable,
}

impl AskRefusal {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Off => "ask_off",
            Self::Limit(_) => "ask_limit",
            Self::Paused(_) => "ask_paused",
            Self::Diary => "ask_diary",
            Self::OwnTurn => "ask_own_turn",
            Self::Way => "ask_way",
            Self::DiaryAccount => "ask_diary_account",
            Self::NotReady => "ask_not_ready",
            Self::Busy => "ask_busy",
            Self::Money => "ask_money",
            Self::Bad => "ask_bad",
            Self::Unavailable => "ask_unavailable",
        }
    }

    pub const fn say(self) -> &'static str {
        match self {
            Self::Off => {
                "Asking this model is not switched on. Only he can switch it on, in Noevia's settings."
            }
            Self::Limit(_) => {
                "The limit for questions is reached. You can ask again after the time given."
            }
            Self::Paused(_) => {
                "The provider's own limit is reached. It works again after the time given."
            }
            Self::Diary => {
                "This chat has read the Diary, or it can't be ruled out, so nothing from it goes to an outside model. A new chat that hasn't read it can ask."
            }
            Self::OwnTurn => "You can only ask while you are answering a message of his.",
            Self::Way => {
                "From T3 and the phone app this doesn't work yet. It works on your page in Noevia."
            }
            Self::DiaryAccount => {
                "The Diary lock is on for the whole account, so nothing goes to an outside model."
            }
            Self::NotReady => "This model isn't ready. He can see why in Noevia's settings.",
            Self::Busy => {
                "Another question is running, or he is using it himself. Try again in a few minutes."
            }
            Self::Money => "His spending limit for this month is reached.",
            Self::Bad => {
                "The question wasn't sent in the right form. It can be at most 16,000 characters long, fewer with accents or emoji."
            }
            Self::Unavailable => {
                "Something in Noevia isn't working, so the question was not sent."
            }
        }
    }

    pub const fn status(self) -> StatusCode {
        match self {
            Self::Bad => StatusCode::BAD_REQUEST,
            Self::Off | Self::Diary | Self::OwnTurn | Self::Way | Self::DiaryAccount => {
                StatusCode::FORBIDDEN
            }
            Self::NotReady | Self::Busy => StatusCode::CONFLICT,
            Self::Limit(_) | Self::Paused(_) => StatusCode::TOO_MANY_REQUESTS,
            Self::Money => StatusCode::PAYMENT_REQUIRED,
            Self::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    pub const fn until(self) -> Option<i64> {
        match self {
            Self::Limit(t) | Self::Paused(t) => Some(t),
            _ => None,
        }
    }

    pub fn json_body(self) -> Value {
        let mut v = json!({"error": self.code(), "say": self.say()});
        if let (Some(until), Some(o)) = (self.until(), v.as_object_mut()) {
            o.insert("until".into(), json!(until));
        }
        v
    }
}

/// Terminal error codes after a question has started (`state: "failed"` on her poll endpoint).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskEndError {
    GaveWay,
    Paused(i64),
    SwitchedOff,
    Off,
    Failed,
    TooLong,
    Stopped,
}

impl AskEndError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::GaveWay => "ask_gave_way",
            Self::Paused(_) => "ask_paused",
            Self::SwitchedOff => "ask_switched_off",
            Self::Off => "ask_off",
            Self::Failed => "ask_failed",
            Self::TooLong => "ask_too_long",
            Self::Stopped => "ask_stopped",
        }
    }

    pub const fn say(self) -> &'static str {
        match self {
            Self::GaveWay => {
                "He needed the model himself, so your question was stopped. You can ask again later."
            }
            Self::Paused(_) => {
                "The provider's own limit is reached. It works again after the time given."
            }
            Self::SwitchedOff => {
                "The provider refused, so this model was switched off. He has been told."
            }
            Self::Off => {
                "Asking this model is not switched on. Only he can switch it on, in Noevia's settings."
            }
            Self::Failed => "No answer came. The question still counts.",
            Self::TooLong => "It took longer than 10 minutes and was stopped.",
            Self::Stopped => "He stopped your question, or your turn ended. It still counts.",
        }
    }

    pub const fn list_state(self) -> &'static str {
        match self {
            Self::GaveWay => "gave_way",
            Self::Paused(_) => "paused",
            Self::SwitchedOff | Self::Off => "refused",
            Self::Failed => "failed",
            Self::TooLong => "too_long",
            Self::Stopped => "stopped",
        }
    }

    pub const fn until(self) -> Option<i64> {
        match self {
            Self::Paused(t) => Some(t),
            _ => None,
        }
    }
}

/// Validates a 32-character lower-case hexadecimal ask id.
pub fn is_ask_id(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Truncates a string to at most `max_chars` Unicode scalar values.
pub fn truncate_chars(s: &str, max_chars: usize) -> (String, bool) {
    let mut chars = s.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    let cut = chars.next().is_some();
    (taken, cut)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn validates_exact_body_and_dec25_pairs() {
        let good_his = br#"{"question":"Why does a lighthouse lamp turn? Two sentences, please.","model":"claude","chats":["api_1798099000_0a1b2c3d","api_1798090000_4e5f6a7b"],"turn":"his","way":"noevia"}"#;
        let parsed = parse_ask_body(good_his).unwrap();
        assert_eq!(parsed.model, AskProviderId::Claude);
        assert_eq!(parsed.turn, TurnKind::His);
        assert_eq!(parsed.way, Way::Noevia);
        assert!(!parsed.chats_unclear);
        assert!(check_turn_and_way(parsed.turn, parsed.way).is_ok());

        let good_own = br#"{"question":"Check status?","model":"gemini","chats":["api_1798099000_0a1b2c3d"],"turn":"own","way":"beat"}"#;
        let parsed_own = parse_ask_body(good_own).unwrap();
        assert!(check_turn_and_way(parsed_own.turn, parsed_own.way).is_ok());

        assert_eq!(
            check_turn_and_way(TurnKind::His, Way::Beat),
            Err(AskRefusal::Bad)
        );
        assert_eq!(
            check_turn_and_way(TurnKind::Own, Way::Noevia),
            Err(AskRefusal::Bad)
        );
        assert_eq!(
            check_turn_and_way(TurnKind::His, Way::T3),
            Err(AskRefusal::Way)
        );
        assert_eq!(
            check_turn_and_way(TurnKind::Own, Way::App),
            Err(AskRefusal::Way)
        );

        // Duplicate key rejected.
        let dup = br#"{"question":"a","question":"b","model":"claude","chats":["api_1798099000_0a1b2c3d"],"turn":"his","way":"noevia"}"#;
        assert_eq!(parse_ask_body(dup), Err(AskRefusal::Bad));

        // Extra key rejected.
        let extra = br#"{"question":"a","model":"claude","chats":["api_1798099000_0a1b2c3d"],"turn":"his","way":"noevia","extra":1}"#;
        assert_eq!(parse_ask_body(extra), Err(AskRefusal::Bad));

        // Unknown chat passes syntax so check 5 refuses with ask_diary.
        let unk = br#"{"question":"a","model":"claude","chats":["api_1798099000_0a1b2c3d","unknown"],"turn":"his","way":"noevia"}"#;
        assert!(parse_ask_body(unk).unwrap().chats_unclear);
    }
}
