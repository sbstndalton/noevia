//! Canonical `ACTION-MOVEMENT.md` §5 Event Emitter + Novie `PIC-2` Hard Silence Gate.
//!
//! Emits one shared event shape across Novie, T3, and the autorouter:
//! `{ run, task?, seq, at, kind, state, who?, n? }`
//!
//! Hard invariants:
//! 1. Exact 14 `ActionKind`s (`thinking | ranking | reading | searching | writing | drawing |
//!    code | testing | tool | listening | speaking | handing | back | helping`).
//!    Unknown incoming wire kinds map cleanly to quiet (`Ok(None)`) — NEVER an error, NEVER a guess.
//! 2. Exact 8 `LightState`s (`working | needs_you | ready | done | stopping | stopped |
//!    failed | unknown`), with 3 light colours only (white / yellow / green; no 4th colour).
//! 3. `who` carries a public model/helper name ONLY — rejects/strips hostnames, IPs, URLs,
//!    filesystem paths, emails, and topic/task/diary/private words.
//! 4. Hard Silence Gate (Novie 7:58 AM `PIC-2` YES): emits ZERO events (`None`, without
//!    advancing observable `seq`) when `is_diary == true` OR `novie_private_time == true`
//!    OR `novie_sleep_hour == true` (mirroring her screen card so the light behind her words
//!    never betrays an hour that is hers).
//! 5. Stale heartbeat (`now_ms - last_heartbeat_ok_ms > 15_000`) degrades light state to
//!    `LightState::Unknown`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Maximum staleness window (15 seconds) before a light state degrades to `Unknown`.
pub const HEARTBEAT_STALE_MS: u64 = 15_000;

/// Maximum length of a sanitized public `who` actor name.
pub const MAX_PUBLIC_WHO_LEN: usize = 64;

/// Exact 14 canonical `ActionKind`s (`ACTION-MOVEMENT.md` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Thinking,
    Ranking,
    Reading,
    Searching,
    Writing,
    Drawing,
    Code,
    Testing,
    Tool,
    Listening,
    Speaking,
    Handing,
    Back,
    Helping,
}

impl ActionKind {
    /// All 14 canonical `ActionKind` values in spec order.
    pub const ALL: [Self; 14] = [
        Self::Thinking,
        Self::Ranking,
        Self::Reading,
        Self::Searching,
        Self::Writing,
        Self::Drawing,
        Self::Code,
        Self::Testing,
        Self::Tool,
        Self::Listening,
        Self::Speaking,
        Self::Handing,
        Self::Back,
        Self::Helping,
    ];

    /// Canonical wire string for this action kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Thinking => "thinking",
            Self::Ranking => "ranking",
            Self::Reading => "reading",
            Self::Searching => "searching",
            Self::Writing => "writing",
            Self::Drawing => "drawing",
            Self::Code => "code",
            Self::Testing => "testing",
            Self::Tool => "tool",
            Self::Listening => "listening",
            Self::Speaking => "speaking",
            Self::Handing => "handing",
            Self::Back => "back",
            Self::Helping => "helping",
        }
    }

    /// Parse an incoming wire `kind` string.
    ///
    /// Unknown wire kinds map cleanly to `None` (quiet picture — NEVER an error, NEVER a guess).
    #[must_use]
    pub fn parse_wire(raw: &str) -> Option<Self> {
        match raw.trim() {
            "thinking" => Some(Self::Thinking),
            "ranking" => Some(Self::Ranking),
            "reading" => Some(Self::Reading),
            "searching" => Some(Self::Searching),
            "writing" => Some(Self::Writing),
            "drawing" => Some(Self::Drawing),
            "code" => Some(Self::Code),
            "testing" => Some(Self::Testing),
            "tool" => Some(Self::Tool),
            "listening" => Some(Self::Listening),
            "speaking" => Some(Self::Speaking),
            "handing" => Some(Self::Handing),
            "back" => Some(Self::Back),
            "helping" => Some(Self::Helping),
            _ => None,
        }
    }
}

/// Exact 8 canonical `LightState` values (`ACTION-MOVEMENT.md` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightState {
    Working,
    NeedsYou,
    Ready,
    Done,
    Stopping,
    Stopped,
    Failed,
    #[serde(other)]
    Unknown,
}

impl LightState {
    /// All 8 canonical `LightState` values in spec order.
    pub const ALL: [Self; 8] = [
        Self::Working,
        Self::NeedsYou,
        Self::Ready,
        Self::Done,
        Self::Stopping,
        Self::Stopped,
        Self::Failed,
        Self::Unknown,
    ];

    /// Canonical wire string for this light state.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::NeedsYou => "needs_you",
            Self::Ready => "ready",
            Self::Done => "done",
            Self::Stopping => "stopping",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }

    /// Project to one of the three allowed light colours (white, yellow, green) or none.
    ///
    /// Law 3 (`ACTION-MOVEMENT.md`): three light colours and no fourth.
    #[must_use]
    pub const fn light_color(self) -> LightColor {
        match self {
            Self::Working => LightColor::White,
            Self::NeedsYou => LightColor::Yellow,
            Self::Ready => LightColor::Green,
            Self::Done | Self::Stopping | Self::Stopped | Self::Failed | Self::Unknown => {
                LightColor::None
            }
        }
    }
}

/// Three light colours only (`ACTION-MOVEMENT.md` Law 3: white, yellow, green; no fourth).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightColor {
    White,
    Yellow,
    Green,
    None,
}

/// Apply the 15-second heartbeat freshness rule (`SHARED-CONTRACT.md` §2 & `ACTION-MOVEMENT.md` §5).
#[must_use]
pub const fn apply_heartbeat_freshness(
    state: LightState,
    last_heartbeat_ok_ms: u64,
    now_ms: u64,
) -> LightState {
    if now_ms.saturating_sub(last_heartbeat_ok_ms) > HEARTBEAT_STALE_MS {
        LightState::Unknown
    } else {
        state
    }
}

/// Map a T3 tool/activity identifier to its canonical `ActionKind` (`ACTION-MOVEMENT.md` §5).
/// Tools without an explicit row fall back to `ActionKind::Tool`.
#[must_use]
pub fn map_t3_activity_to_action_kind(raw: &str) -> ActionKind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "reasoning" | "thinking" | "plan" | "planning" => ActionKind::Thinking,
        "read" | "read_file" | "reading" | "view" => ActionKind::Reading,
        "search" | "grep" | "find" | "web_search" | "browse" | "searching" => ActionKind::Searching,
        "write" | "write_file" | "edit" | "edit_file" | "writing" => ActionKind::Writing,
        "code" | "terminal" | "shell" | "run_command" | "bash" => ActionKind::Code,
        "test" | "testing" | "check" | "lint" | "verify" => ActionKind::Testing,
        "subagent" | "delegate" | "delegate_task" | "helping" => ActionKind::Helping,
        _ => ActionKind::Tool,
    }
}

/// Hard silence context evaluated before every dot/action event emission.
///
/// Mirrors Novie's 7:58 AM `PIC-2` YES: emits ZERO events when in Diary,
/// during Novie's private time, OR during Novie's sleep hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionSilenceContext {
    pub is_diary: bool,
    pub novie_private_time: bool,
    pub novie_sleep_hour: bool,
}

impl ActionSilenceContext {
    /// Quiet context (no silence wall active).
    pub const NONE: Self = Self {
        is_diary: false,
        novie_private_time: false,
        novie_sleep_hour: false,
    };

    /// Returns true if Diary silence is active.
    #[must_use]
    pub const fn is_diary_silent(self) -> bool {
        self.is_diary
    }

    /// Returns true if Novie private-time silence is active.
    #[must_use]
    pub const fn is_private_time_silent(self) -> bool {
        self.novie_private_time
    }

    /// Returns true if Novie sleep-hour silence is active (mirroring her screen card).
    #[must_use]
    pub const fn is_sleep_hour_silent(self) -> bool {
        self.novie_sleep_hour
    }

    /// Hard silence gate: returns `true` when ZERO action events may be emitted.
    #[must_use]
    pub const fn must_emit_nothing(self) -> bool {
        self.is_diary_silent() || self.is_private_time_silent() || self.is_sleep_hour_silent()
    }
}

/// Canonical `ACTION-MOVEMENT.md` §5 event payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionEvent {
    pub run: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub seq: u64,
    pub at: String,
    pub kind: ActionKind,
    pub state: LightState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
}

/// Typed validation errors for `ActionEvent` construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionEventError {
    EmptyRunId,
    EmptyTimestamp,
    EmptyTaskId,
    ZeroCountN,
    UnsafeWho(&'static str),
}

impl std::fmt::Display for ActionEventError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyRunId => write!(f, "action event run id must not be empty"),
            Self::EmptyTimestamp => write!(f, "action event timestamp must not be empty"),
            Self::EmptyTaskId => write!(f, "action event task id must not be blank when provided"),
            Self::ZeroCountN => write!(f, "action event helper count n must be >= 1"),
            Self::UnsafeWho(reason) => write!(f, "action event who rejected: {reason}"),
        }
    }
}

impl std::error::Error for ActionEventError {}

/// Disallowed domain suffixes for private/internal hostnames in `who`.
const FORBIDDEN_HOST_SUFFIXES: [&str; 6] =
    [".local", ".internal", ".lan", ".home", ".arpa", ".work"];

/// Disallowed private/topic/task keywords in `who` (case-insensitive word/substring check).
const FORBIDDEN_WHO_KEYWORDS: [&str; 12] = [
    "diary",
    "journal",
    "private",
    "secret",
    "password",
    "token",
    "dream",
    "sleep",
    "localhost",
    "task:",
    "topic:",
    "prompt:",
];

/// Strictly validate that `raw` is a safe public model/helper name for `ActionEvent::who`.
///
/// Rejects hostnames, IPv4/IPv6 addresses, URLs, filesystem paths, email-like addresses,
/// control characters, overly long names, and topic/task/diary/private words.
pub fn validate_public_who(raw: &str) -> Result<String, ActionEventError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ActionEventError::UnsafeWho("empty"));
    }
    if trimmed.len() > MAX_PUBLIC_WHO_LEN {
        return Err(ActionEventError::UnsafeWho("too_long"));
    }
    if trimmed.contains("://") || trimmed.contains('/') || trimmed.contains('\\') {
        return Err(ActionEventError::UnsafeWho("path_or_url"));
    }
    if trimmed.contains('@') {
        return Err(ActionEventError::UnsafeWho("address_marker"));
    }
    if trimmed.contains("::") {
        return Err(ActionEventError::UnsafeWho("ipv6_address"));
    }

    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return Err(ActionEventError::UnsafeWho("empty"));
    };
    if !first.is_ascii_alphanumeric() {
        return Err(ActionEventError::UnsafeWho("invalid_leading_char"));
    }
    for ch in chars {
        let allowed = ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '.' | '_' | '+' | ':' | '-');
        if !allowed {
            return Err(ActionEventError::UnsafeWho("disallowed_char"));
        }
    }

    if contains_ipv4_literal(trimmed) {
        return Err(ActionEventError::UnsafeWho("ipv4_address"));
    }

    let lower = trimmed.to_ascii_lowercase();
    for suffix in FORBIDDEN_HOST_SUFFIXES {
        if lower.ends_with(suffix) || lower.contains(&format!("{suffix}:")) {
            return Err(ActionEventError::UnsafeWho("private_hostname"));
        }
    }
    for kw in FORBIDDEN_WHO_KEYWORDS {
        if lower.contains(kw) {
            return Err(ActionEventError::UnsafeWho("private_or_topic_word"));
        }
    }
    // Reject multi-word sentences/topics (public model/helper names are at most 3 tokens).
    if trimmed.split_whitespace().count() > 3 {
        return Err(ActionEventError::UnsafeWho("topic_phrase"));
    }

    Ok(trimmed.to_owned())
}

/// Sanitize an optional `who` value: returns `Some(clean)` if valid public actor name,
/// or `None` if omitted or unsafe (strips unsafe host/IP/path/topic values cleanly).
#[must_use]
pub fn sanitize_public_who(raw: Option<&str>) -> Option<String> {
    raw.and_then(|value| validate_public_who(value).ok())
}

fn contains_ipv4_literal(s: &str) -> bool {
    for token in s.split(|c: char| !c.is_ascii_digit() && c != '.') {
        if token.is_empty() {
            continue;
        }
        let mut parts = token.split('.');
        let mut octets = 0usize;
        let mut all_valid = true;
        for part in &mut parts {
            if part.is_empty() || part.len() > 3 || part.parse::<u8>().is_err() {
                all_valid = false;
                break;
            }
            octets = octets.saturating_add(1);
        }
        if all_valid && octets == 4 {
            return true;
        }
    }
    false
}

/// Input parameters for emitting one `ActionEvent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionEmitInput<'a> {
    pub run: &'a str,
    pub task: Option<&'a str>,
    pub at: &'a str,
    pub wire_kind: &'a str,
    pub state: LightState,
    pub who: Option<&'a str>,
    pub n: Option<u32>,
    pub silence: ActionSilenceContext,
}

/// Stateful per-run `ActionEvent` emitter enforcing ordering (`seq: u64`), unknown->quiet,
/// public-`who`-only sanitization, and the `PIC-2` hard silence gate.
#[derive(Debug, Default, Clone)]
pub struct ActionEventEmitter {
    next_seq_by_run: BTreeMap<String, u64>,
}

impl ActionEventEmitter {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            next_seq_by_run: BTreeMap::new(),
        }
    }

    /// Return the next sequence number that will be assigned for `run` (for diagnostics/tests).
    #[must_use]
    pub fn peek_seq(&self, run: &str) -> u64 {
        self.next_seq_by_run.get(run).copied().unwrap_or(0)
    }

    /// Emit an event, sanitizing unsafe `who` values to `None`.
    ///
    /// Returns:
    /// - `Ok(None)` when silenced by Diary / Novie private time / Novie sleep hour, OR when
    ///   `wire_kind` is an unknown wire string (quiet movement, never an error).
    /// - `Ok(Some(ActionEvent))` with strictly monotonic `seq` for `run`.
    /// - `Err(ActionEventError)` only for structural bugs (`run`/`at` empty, blank `task`, `n == 0`).
    pub fn emit(&mut self, input: &ActionEmitInput<'_>) -> Result<Option<ActionEvent>, ActionEventError> {
        self.emit_inner(input, false)
    }

    /// Emit an event, hard-rejecting an unsafe `who` string with `Err(ActionEventError::UnsafeWho)`
    /// instead of stripping it.
    pub fn emit_strict_who(
        &mut self,
        input: &ActionEmitInput<'_>,
    ) -> Result<Option<ActionEvent>, ActionEventError> {
        self.emit_inner(input, true)
    }

    /// Convenience helper when the caller already holds a typed [`ActionKind`].
    #[allow(clippy::too_many_arguments)]
    pub fn emit_kind(
        &mut self,
        run: &str,
        task: Option<&str>,
        at: &str,
        kind: ActionKind,
        state: LightState,
        who: Option<&str>,
        n: Option<u32>,
        silence: ActionSilenceContext,
    ) -> Result<Option<ActionEvent>, ActionEventError> {
        self.emit(&ActionEmitInput {
            run,
            task,
            at,
            wire_kind: kind.as_str(),
            state,
            who,
            n,
            silence,
        })
    }

    fn emit_inner(
        &mut self,
        input: &ActionEmitInput<'_>,
        strict_who: bool,
    ) -> Result<Option<ActionEvent>, ActionEventError> {
        // Hard Silence Gate FIRST (Novie 7:58 AM PIC-2 YES):
        // Diary, Novie private time, and Novie sleep hour emit ZERO events and never advance seq.
        if input.silence.must_emit_nothing() {
            return Ok(None);
        }

        let run = input.run.trim();
        if run.is_empty() {
            return Err(ActionEventError::EmptyRunId);
        }
        let at = input.at.trim();
        if at.is_empty() {
            return Err(ActionEventError::EmptyTimestamp);
        }
        let task = match input.task {
            Some(t) => {
                let trimmed = t.trim();
                if trimmed.is_empty() {
                    return Err(ActionEventError::EmptyTaskId);
                }
                Some(trimmed.to_owned())
            }
            None => None,
        };
        if input.n == Some(0) {
            return Err(ActionEventError::ZeroCountN);
        }

        // Unknown wire kind -> quiet movement (Ok(None)), NEVER an error, NEVER a guess.
        let Some(kind) = ActionKind::parse_wire(input.wire_kind) else {
            return Ok(None);
        };

        let who = match input.who {
            Some(raw) if strict_who => Some(validate_public_who(raw)?),
            other => sanitize_public_who(other),
        };

        let entry = self.next_seq_by_run.entry(run.to_owned()).or_insert(0);
        let seq = *entry;
        *entry = seq.saturating_add(1);

        Ok(Some(ActionEvent {
            run: run.to_owned(),
            task,
            seq,
            at: at.to_owned(),
            kind,
            state: input.state,
            who,
            n: input.n,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_14_action_kinds_and_8_light_states_round_trip() {
        assert_eq!(ActionKind::ALL.len(), 14);
        for kind in ActionKind::ALL {
            assert_eq!(ActionKind::parse_wire(kind.as_str()), Some(kind));
        }
        assert_eq!(ActionKind::parse_wire("unknown_future_kind"), None);
        assert_eq!(ActionKind::parse_wire(""), None);

        assert_eq!(LightState::ALL.len(), 8);
        let parsed_unknown: Result<LightState, _> = serde_json::from_str("\"future_state_v9\"");
        assert_eq!(parsed_unknown.ok(), Some(LightState::Unknown));
    }
}
