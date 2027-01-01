//! Duet Task Representation Canonical Contract & State Machine (`H22`).
//!
//! Closes Duet task parity Gaps #3 (`stuck`), #4 (spoof-proof structured `asks: true` /
//! `question.reply` & unified `not_now`/`rather_not`/`resume_at`), and #5 (canonical 14-kind
//! `ACTION-MOVEMENT` step feed & 8-state `LightState` projection) in an isolated, pure-Rust
//! contract module with zero edits to `Cargo.toml`, `Cargo.lock`, `tasks.rs`, or UI files.
//!
//! Non-negotiable invariants enforced by construction:
//! 1. **Owner-only `Done`:** ONLY `Actor::Owner` may transition a task to `DuetTaskState::Done`;
//!    `Actor::Agent` and `Actor::Harness` are always rejected with `OwnerOnlyDone`.
//! 2. **First-class `StuckOutcome` (`DUET-F4`):** distinct from `Failed` and `Question`; enforces
//!    `1 <= tried.len() <= 5`, `attempt_count >= 1`, non-empty bounded `reason` and `next_guess`,
//!    and rejects Diary/private canary text when `vouched == false` (`VOUCHED=false` zero-leak).
//! 3. **Spoof-proof structured `asks: true` / `question.reply` (`DUET-F7`):** `choose` (<= 3 tap
//!    chips) and `allow` (`link_only: true`, `user_only: true`) are never mixed; wire replies use
//!    `"question.reply"` (never colliding with door `do:"answer"`), settle at most once, and fail
//!    closed if carrying `allow` or `build_grant`. Unverified prose containing `TASK-QUESTION:`
//!    never produces a `StructuredQuestion`.
//! 4. **Unified `not_now` / `rather_not` / `resume_at` (`DUET-F8`):** `NotNow` with future
//!    `resume_at_ms` auto-resumes ONLY outside Diary, Novie's private time, and Novie's sleep hour
//!    (`PIC-2`); `RatherNot` never auto-resumes (`resume_at_ms` must be `None`).
//! 5. **Canonical 14-kind Step Feed (`ACTION-MOVEMENT.md` §5):** all 14 `ActionKind` values +
//!    `UnknownQuiet` silent fallback, all 8 `LightState` values with the strict 3-colour law, and
//!    complete step suppression (`steps: None`) on Diary, Novie private time, and Novie sleep hour.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Contract schema version for the Duet task representation contract.
pub const DUET_TASK_CONTRACT_VERSION: u32 = 1;

/// Minimum number of concrete attempts recorded in [`StuckOutcome::tried`].
pub const MIN_STUCK_TRIED: usize = 1;

/// Maximum number of concrete attempts recorded in [`StuckOutcome::tried`].
pub const MAX_STUCK_TRIED: usize = 5;

/// Maximum character length of [`StuckOutcome::reason`].
pub const MAX_STUCK_REASON_CHARS: usize = 240;

/// Maximum character length of [`StuckOutcome::next_guess`] and each entry in `tried`.
pub const MAX_STUCK_ENTRY_CHARS: usize = 200;

/// Maximum number of tap-chip choices on a [`StructuredQuestion`].
pub const MAX_QUESTION_CHOICES: usize = 3;

/// Canonical wire operation name for structured question replies (never `"answer"`).
pub const QUESTION_REPLY_WIRE_OP: &str = "question.reply";

/// Canonical `kind` string for link-only approval pointers.
pub const APPROVAL_KIND_ALLOW: &str = "allow";

/// Transport heartbeat staleness threshold in milliseconds (`> 15_000 ms` => stale `unknown`).
pub const HEARTBEAT_STALE_THRESHOLD_MS: u64 = 15_000;

/// Exact count of canonical `ACTION-MOVEMENT` §5 action kinds.
pub const CANONICAL_ACTION_KIND_COUNT: usize = 14;

/// Exact count of canonical `LightState` values.
pub const CANONICAL_LIGHT_STATE_COUNT: usize = 8;

/// Built-in Diary/private path and canary markers that must never leak into unvouched or public
/// task records.
const BUILTIN_DIARY_MARKERS: &[&str] = &[
    "/var/lib/noevia-diary",
    "/var/lib/diaryro",
    "noevia-diary",
    "diaryro",
    "diary-canary",
    "diary_entry",
    "diary:",
    "notes to check",
];

/// Additional private-context markers blocked when `vouched == false` (`VOUCHED=false` wall).
const UNVOUCHED_PRIVATE_MARKERS: &[&str] = &[
    "diary",
    "novie-home",
    "novie-dream",
    "novie-private",
    "opencloud-drive",
    "private-canary",
    "secret-canary",
    "private_note",
    "private:",
];

/// Legacy scraped prose markers that must never synthesize a structured question.
const LEGACY_SCRAPE_MARKERS: &[&str] = &["task-question:", "task-not-now:"];

/// Errors returned by Duet task contract validators and state transitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuetContractError {
    /// Only [`Actor::Owner`] may transition a task into [`DuetTaskState::Done`].
    OwnerOnlyDone,
    /// Only [`Actor::Owner`] may reopen a [`DuetTaskState::Done`] task.
    OwnerOnlyReopen,
    /// Requested state transition is not permitted from the current state.
    InvalidStateTransition {
        from: DuetTaskState,
        to: DuetTaskState,
    },
    /// [`StuckOutcome::attempt_count`] must be `>= 1`.
    InvalidStuckAttemptCount,
    /// [`StuckOutcome::tried`] must contain between 1 and 5 entries.
    InvalidStuckTriedCount,
    /// Every entry in [`StuckOutcome::tried`] must be non-empty and `<= 200` chars.
    InvalidStuckTriedEntry,
    /// [`StuckOutcome::reason`] must be non-empty and `<= 240` chars.
    InvalidStuckReason,
    /// [`StuckOutcome::next_guess`] must be non-empty and `<= 200` chars.
    InvalidStuckNextGuess,
    /// Diary or private canary text detected under `vouched == false` or Diary markers detected.
    UnvouchedPrivateLeak,
    /// [`StructuredQuestion::question_id`] must be non-empty.
    EmptyQuestionId,
    /// [`StructuredQuestion::prompt`] must be non-empty.
    EmptyQuestionPrompt,
    /// [`StructuredQuestion::choices`] exceeds the 3-choice tap-chip cap.
    TooManyQuestionChoices,
    /// Every choice label in [`StructuredQuestion::choices`] must be non-empty.
    EmptyQuestionChoice,
    /// A question with zero choices must enable `allow_own_words`.
    UnanswerableQuestion,
    /// `choose` questions and `allow` approvals are strictly separate and may never be mixed.
    ApprovalMustBeSeparate,
    /// [`ApprovalPointer`] must specify `kind == "allow"`, `link_only == true`, `user_only == true`,
    /// and a non-empty `approval_id`.
    InvalidApprovalPointer,
    /// Wire reply op must be `"question.reply"` (never `"answer"` or door `do:"answer"`).
    InvalidReplyWireOp,
    /// [`QuestionReply`] carrying `allow` or `build_grant` is strictly forbidden fail-closed.
    ApprovalViaReplyForbidden,
    /// The question slot has already been settled; duplicate replies are rejected.
    AlreadySettled,
    /// Reply `question_id` does not match the active question slot.
    QuestionIdMismatch,
    /// Reply revision does not match the active question revision (`moved_on`).
    StaleQuestionRevision,
    /// Reply choice index is out of range for the active question.
    InvalidChoiceIndex,
    /// Reply supplied own-words text when disallowed, or supplied neither a choice nor text.
    InvalidReplyContent,
    /// Quoted legacy `TASK-QUESTION:` text in unverified assistant prose is rejected.
    LegacyTextScrapeSpoofRejected,
    /// Structured question payloads require `asks: true`.
    AsksFlagRequired,
    /// Wire JSON payload could not be parsed as a valid question or approval envelope.
    MalformedWireQuestion,
    /// [`DeferralRecord::reason`] must be non-empty.
    EmptyDeferralReason,
    /// [`DeferralKind::RatherNot`] never auto-resumes; `resume_at_ms` must be `None`.
    RatherNotCannotAutoResume,
    /// [`DeferralKind::NotNow`] with `resume_at_ms` requires a timestamp strictly in the future.
    ResumeAtMustBeFuture,
    /// Auto-resume cannot be scheduled inside Diary, Novie private time, or Novie sleep hour.
    ProtectedWindowForbidsAutoResume,
    /// [`StepEvent::run`] must be non-empty.
    EmptyStepRunId,
    /// [`StepEvent::who`] must contain only a public model or helper name.
    NonPublicStepWho,
}

impl fmt::Display for DuetContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OwnerOnlyDone => write!(f, "only the owner may mark a task done"),
            Self::OwnerOnlyReopen => write!(f, "only the owner may reopen a done task"),
            Self::InvalidStateTransition { from, to } => {
                write!(f, "invalid task transition from {} to {}", from.as_str(), to.as_str())
            }
            Self::InvalidStuckAttemptCount => {
                write!(f, "stuck outcome requires attempt_count >= 1")
            }
            Self::InvalidStuckTriedCount => {
                write!(f, "stuck outcome requires 1..=5 tried entries")
            }
            Self::InvalidStuckTriedEntry => {
                write!(f, "stuck tried entry must be non-empty and <= 200 chars")
            }
            Self::InvalidStuckReason => {
                write!(f, "stuck reason must be non-empty and <= 240 chars")
            }
            Self::InvalidStuckNextGuess => {
                write!(f, "stuck next_guess must be non-empty and <= 200 chars")
            }
            Self::UnvouchedPrivateLeak => {
                write!(f, "diary or private canary text refused in unvouched stuck record")
            }
            Self::EmptyQuestionId => write!(f, "question_id must be non-empty"),
            Self::EmptyQuestionPrompt => write!(f, "question prompt must be non-empty"),
            Self::TooManyQuestionChoices => write!(f, "question choices capped at 3"),
            Self::EmptyQuestionChoice => write!(f, "question choice labels must be non-empty"),
            Self::UnanswerableQuestion => {
                write!(f, "question with no choices must allow own words")
            }
            Self::ApprovalMustBeSeparate => {
                write!(f, "choose questions and allow approvals must never be mixed")
            }
            Self::InvalidApprovalPointer => {
                write!(f, "approval pointer must be kind=allow, link_only=true, user_only=true")
            }
            Self::InvalidReplyWireOp => {
                write!(f, "wire reply op must be question.reply")
            }
            Self::ApprovalViaReplyForbidden => {
                write!(f, "question.reply may never carry allow or build_grant")
            }
            Self::AlreadySettled => write!(f, "question is already settled"),
            Self::QuestionIdMismatch => write!(f, "reply question_id does not match active slot"),
            Self::StaleQuestionRevision => write!(f, "reply question revision is stale"),
            Self::InvalidChoiceIndex => write!(f, "reply choice_index is out of bounds"),
            Self::InvalidReplyContent => write!(f, "reply content is empty or disallowed"),
            Self::LegacyTextScrapeSpoofRejected => {
                write!(f, "legacy TASK-QUESTION text scraping in unverified prose is rejected")
            }
            Self::AsksFlagRequired => {
                write!(f, "structured question requires asks=true")
            }
            Self::MalformedWireQuestion => write!(f, "malformed wire question payload"),
            Self::EmptyDeferralReason => write!(f, "deferral reason must be non-empty"),
            Self::RatherNotCannotAutoResume => {
                write!(f, "rather_not deferral may never schedule resume_at_ms")
            }
            Self::ResumeAtMustBeFuture => {
                write!(f, "not_now resume_at_ms must be strictly in the future")
            }
            Self::ProtectedWindowForbidsAutoResume => {
                write!(f, "auto-resume cannot be scheduled in a protected privacy/sleep window")
            }
            Self::EmptyStepRunId => write!(f, "step event run id must be non-empty"),
            Self::NonPublicStepWho => {
                write!(f, "step event who must be a public model or helper name only")
            }
        }
    }
}

impl std::error::Error for DuetContractError {}

// ============================================================================
// 1. Canonical Task State Machine & Owner-Only Done
// ============================================================================

/// Caller identity attempting a Duet task state transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    Owner,
    Agent,
    Harness,
}

/// Canonical Duet task lifecycle state.
///
/// Any unrecognized future wire string deserializes safely to [`Self::Unknown`] with zero
/// mutating actions enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuetTaskState {
    Queued,
    Working,
    NeedsYou,
    Ready,
    PutOff,
    Stuck,
    Failed,
    Done,
    #[serde(other)]
    Unknown,
}

impl DuetTaskState {
    /// Canonical snake_case wire representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Working => "working",
            Self::NeedsYou => "needs_you",
            Self::Ready => "ready",
            Self::PutOff => "put_off",
            Self::Stuck => "stuck",
            Self::Failed => "failed",
            Self::Done => "done",
            Self::Unknown => "unknown",
        }
    }

    /// Parse a wire state string, mapping any unknown string safely to [`Self::Unknown`].
    #[must_use]
    pub fn from_wire_str(raw: &str) -> Self {
        match raw.trim() {
            "queued" => Self::Queued,
            "working" => Self::Working,
            "needs_you" => Self::NeedsYou,
            "ready" => Self::Ready,
            "put_off" => Self::PutOff,
            "stuck" => Self::Stuck,
            "failed" => Self::Failed,
            "done" => Self::Done,
            _ => Self::Unknown,
        }
    }

    /// Notices fire ONLY on `NeedsYou`, `Ready`, `Failed`, and `Stuck` (never on steps, `Queued`,
    /// `Working`, `PutOff`, `Done`, or `Unknown`).
    #[must_use]
    pub const fn triggers_notice(self) -> bool {
        matches!(
            self,
            Self::NeedsYou | Self::Ready | Self::Failed | Self::Stuck
        )
    }

    /// An agent-settled run NEVER becomes `Done`; it projects to [`Self::Ready`] until the owner
    /// explicitly presses Done.
    #[must_use]
    pub const fn project_agent_settled() -> Self {
        Self::Ready
    }

    /// Project a task state to its canonical [`LightState`].
    #[must_use]
    pub const fn to_light_state(self, recoverable_stuck: bool) -> LightState {
        match self {
            Self::Queued | Self::PutOff | Self::Unknown => LightState::Waiting,
            Self::Working => LightState::Working,
            Self::NeedsYou => LightState::Needs,
            Self::Ready => LightState::Ready,
            Self::Stuck => {
                if recoverable_stuck {
                    LightState::Needs
                } else {
                    LightState::Failed
                }
            }
            Self::Failed => LightState::Failed,
            Self::Done => LightState::Done,
        }
    }
}

/// Strictly enforces that ONLY [`Actor::Owner`] may transition a task to [`DuetTaskState::Done`].
const fn actor_can_mark_done(actor: Actor) -> bool {
    matches!(actor, Actor::Owner)
}

/// Transition a task state to [`DuetTaskState::Done`], refusing any non-owner actor fail-closed.
pub fn transition_to_done(
    current: DuetTaskState,
    actor: Actor,
) -> Result<DuetTaskState, DuetContractError> {
    if !actor_can_mark_done(actor) {
        return Err(DuetContractError::OwnerOnlyDone);
    }
    if current == DuetTaskState::Unknown {
        return Err(DuetContractError::InvalidStateTransition {
            from: current,
            to: DuetTaskState::Done,
        });
    }
    Ok(DuetTaskState::Done)
}

// ============================================================================
// 2. First-Class StuckOutcome (DUET-F4)
// ============================================================================

/// Closed taxonomy of structured `stuck` codes (`SHARED-CONTRACT.md` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StuckCode {
    RetriesExhausted,
    NoProgress,
    DependencyMissing,
    PolicyRefused,
    ToolLoop,
    #[serde(other)]
    Unknown,
}

/// First-class `stuck` outcome (`DUET-F4`), distinct from `Failed` and `Question`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StuckOutcome {
    pub code: StuckCode,
    pub attempt_count: u32,
    pub reason: String,
    pub tried: Vec<String>,
    pub next_guess: String,
    pub recoverable: bool,
}

/// Distinct outcome union ensuring `Stuck` is never collapsed into `Failed`, `Ready`, or `Question`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum DuetTaskOutcome {
    Ready { summary: String },
    Failed { error_code: String },
    Stuck(StuckOutcome),
    Question(StructuredQuestion),
    Approval(ApprovalPointer),
}

/// Returns `true` if `text` contains any built-in Diary/private marker or caller-provided canary.
fn text_contains_private_leak(text: &str, vouched: bool, extra_canaries: &[&str]) -> bool {
    let lower = text.to_ascii_lowercase();
    if BUILTIN_DIARY_MARKERS.iter().any(|m| lower.contains(m)) {
        return true;
    }
    if !vouched {
        if UNVOUCHED_PRIVATE_MARKERS.iter().any(|m| lower.contains(m)) {
            return true;
        }
        if extra_canaries
            .iter()
            .filter(|c| !c.trim().is_empty())
            .any(|c| lower.contains(&c.to_ascii_lowercase()))
        {
            return true;
        }
    }
    false
}

impl StuckOutcome {
    /// Validate bounds and enforce the `VOUCHED=false` zero-leak rule with built-in Diary and
    /// private markers.
    pub fn validate(&self, vouched: bool) -> Result<(), DuetContractError> {
        self.validate_with_canaries(vouched, &[])
    }

    /// Validate bounds and enforce the `VOUCHED=false` zero-leak rule against built-in markers
    /// plus caller-supplied session canary strings.
    pub fn validate_with_canaries(
        &self,
        vouched: bool,
        extra_canaries: &[&str],
    ) -> Result<(), DuetContractError> {
        if self.attempt_count == 0 {
            return Err(DuetContractError::InvalidStuckAttemptCount);
        }
        if !(MIN_STUCK_TRIED..=MAX_STUCK_TRIED).contains(&self.tried.len()) {
            return Err(DuetContractError::InvalidStuckTriedCount);
        }
        let reason_trimmed = self.reason.trim();
        if reason_trimmed.is_empty() || self.reason.chars().count() > MAX_STUCK_REASON_CHARS {
            return Err(DuetContractError::InvalidStuckReason);
        }
        let guess_trimmed = self.next_guess.trim();
        if guess_trimmed.is_empty() || self.next_guess.chars().count() > MAX_STUCK_ENTRY_CHARS {
            return Err(DuetContractError::InvalidStuckNextGuess);
        }
        if text_contains_private_leak(&self.reason, vouched, extra_canaries)
            || text_contains_private_leak(&self.next_guess, vouched, extra_canaries)
        {
            return Err(DuetContractError::UnvouchedPrivateLeak);
        }
        for entry in &self.tried {
            let trimmed = entry.trim();
            if trimmed.is_empty() || entry.chars().count() > MAX_STUCK_ENTRY_CHARS {
                return Err(DuetContractError::InvalidStuckTriedEntry);
            }
            if text_contains_private_leak(entry, vouched, extra_canaries) {
                return Err(DuetContractError::UnvouchedPrivateLeak);
            }
        }
        Ok(())
    }
}

// ============================================================================
// 3. Spoof-Proof Structured Question & Approval Separation (DUET-F7)
// ============================================================================

/// Strictly closed kind for structured clarification questions (`choose` only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionKind {
    Choose,
}

/// Spoof-proof structured clarification question (`asks: true`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredQuestion {
    pub question_id: String,
    pub kind: QuestionKind,
    pub prompt: String,
    pub choices: Vec<String>,
    pub allow_own_words: bool,
}

impl StructuredQuestion {
    /// Validate question invariants (`<= 3` choices, non-empty prompt/id/choices, answerable).
    pub fn validate(&self) -> Result<(), DuetContractError> {
        if self.question_id.trim().is_empty() {
            return Err(DuetContractError::EmptyQuestionId);
        }
        if self.prompt.trim().is_empty() {
            return Err(DuetContractError::EmptyQuestionPrompt);
        }
        if self.choices.len() > MAX_QUESTION_CHOICES {
            return Err(DuetContractError::TooManyQuestionChoices);
        }
        for choice in &self.choices {
            if choice.trim().is_empty() {
                return Err(DuetContractError::EmptyQuestionChoice);
            }
        }
        if self.choices.is_empty() && !self.allow_own_words {
            return Err(DuetContractError::UnanswerableQuestion);
        }
        Ok(())
    }
}

/// Link-only permission approval pointer (`kind: "allow", link_only: true, user_only: true`).
///
/// Actual permission granting happens ONLY on the existing stationary, human-guarded ApprovalCard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalPointer {
    pub approval_id: String,
    pub kind: String,
    pub link_only: bool,
    pub user_only: bool,
}

impl ApprovalPointer {
    /// Construct a canonical link-only, user-only `allow` pointer.
    #[must_use]
    pub fn new(approval_id: impl Into<String>) -> Self {
        Self {
            approval_id: approval_id.into(),
            kind: APPROVAL_KIND_ALLOW.to_owned(),
            link_only: true,
            user_only: true,
        }
    }

    /// Validate that the pointer strictly obeys `kind == "allow"`, `link_only == true`,
    /// `user_only == true`, and has a non-empty `approval_id`.
    pub fn validate(&self) -> Result<(), DuetContractError> {
        if self.approval_id.trim().is_empty()
            || self.kind != APPROVAL_KIND_ALLOW
            || !self.link_only
            || !self.user_only
        {
            return Err(DuetContractError::InvalidApprovalPointer);
        }
        Ok(())
    }
}

/// Strictly separated wire union: either a `choose` question OR a link-only `allow` pointer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TaskQuestionPayload {
    Choose(StructuredQuestion),
    Allow(ApprovalPointer),
}

/// Parse an untrusted JSON wire payload into either a [`StructuredQuestion`] (`choose`) or an
/// [`ApprovalPointer`] (`allow`), rejecting any attempt to mix `choose` and `allow`.
pub fn parse_wire_question_payload(raw_json: &str) -> Result<TaskQuestionPayload, DuetContractError> {
    let value: serde_json::Value =
        serde_json::from_str(raw_json).map_err(|_| DuetContractError::MalformedWireQuestion)?;
    let Some(obj) = value.as_object() else {
        return Err(DuetContractError::MalformedWireQuestion);
    };
    let Some(kind) = obj.get("kind").and_then(serde_json::Value::as_str) else {
        return Err(DuetContractError::MalformedWireQuestion);
    };

    if kind == "choose" {
        const FORBIDDEN_APPROVAL_KEYS: &[&str] = &[
            "allow",
            "approval",
            "approval_id",
            "approvalId",
            "link_only",
            "linkOnly",
            "user_only",
            "userOnly",
            "build_grant",
            "buildGrant",
        ];
        if FORBIDDEN_APPROVAL_KEYS.iter().any(|k| obj.contains_key(*k)) {
            return Err(DuetContractError::ApprovalMustBeSeparate);
        }
        if matches!(obj.get("asks").and_then(serde_json::Value::as_bool), Some(false)) {
            return Err(DuetContractError::AsksFlagRequired);
        }
        let question: StructuredQuestion = serde_json::from_value(value)
            .map_err(|_| DuetContractError::MalformedWireQuestion)?;
        question.validate()?;
        return Ok(TaskQuestionPayload::Choose(question));
    }

    if kind == APPROVAL_KIND_ALLOW {
        const FORBIDDEN_CHOOSE_KEYS: &[&str] = &[
            "choices",
            "allow_own_words",
            "allowOwnWords",
            "prompt",
            "question_id",
            "questionId",
        ];
        if FORBIDDEN_CHOOSE_KEYS.iter().any(|k| obj.contains_key(*k)) {
            return Err(DuetContractError::ApprovalMustBeSeparate);
        }
        let pointer: ApprovalPointer = serde_json::from_value(value)
            .map_err(|_| DuetContractError::InvalidApprovalPointer)?;
        pointer.validate()?;
        return Ok(TaskQuestionPayload::Allow(pointer));
    }

    let lower_kind = kind.to_ascii_lowercase();
    if lower_kind.contains("allow") && lower_kind.contains("choose") {
        return Err(DuetContractError::ApprovalMustBeSeparate);
    }

    Err(DuetContractError::MalformedWireQuestion)
}

/// Canonical wire reply for a structured clarification question (`op: "question.reply"`).
///
/// Never collides with door `do:"answer"`, and fails closed if `allow` or `build_grant` is set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionReply {
    pub op: String,
    pub question_id: String,
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_grant: Option<bool>,
}

impl QuestionReply {
    /// Build a clean `question.reply` selecting one of the tap-chip choices.
    #[must_use]
    pub fn for_choice(question_id: impl Into<String>, rev: u64, choice_index: usize) -> Self {
        Self {
            op: QUESTION_REPLY_WIRE_OP.to_owned(),
            question_id: question_id.into(),
            rev,
            choice_index: Some(choice_index),
            text: None,
            allow: None,
            build_grant: None,
        }
    }

    /// Build a clean `question.reply` providing the owner's own words.
    #[must_use]
    pub fn for_own_words(
        question_id: impl Into<String>,
        rev: u64,
        text: impl Into<String>,
    ) -> Self {
        Self {
            op: QUESTION_REPLY_WIRE_OP.to_owned(),
            question_id: question_id.into(),
            rev,
            choice_index: None,
            text: Some(text.into()),
            allow: None,
            build_grant: None,
        }
    }
}

/// Fail-closed detector forbidding any `allow` or `build_grant` payload on `question.reply`.
const fn reply_attempts_approval_or_build_grant(reply: &QuestionReply) -> bool {
    reply.allow.is_some() || reply.build_grant.is_some()
}

/// Recorded result of settling a [`QuestionSlot`] once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettledQuestionReply {
    pub question_id: String,
    pub rev: u64,
    pub selected_choice: Option<String>,
    pub own_words: Option<String>,
}

/// Single-settlement holder for one active [`StructuredQuestion`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionSlot {
    question: StructuredQuestion,
    rev: u64,
    settled: bool,
    settled_reply: Option<SettledQuestionReply>,
}

impl QuestionSlot {
    /// Open a new unsettled slot after validating `question`.
    pub fn new(question: StructuredQuestion, rev: u64) -> Result<Self, DuetContractError> {
        question.validate()?;
        Ok(Self {
            question,
            rev,
            settled: false,
            settled_reply: None,
        })
    }

    /// Active question reference.
    #[must_use]
    pub const fn question(&self) -> &StructuredQuestion {
        &self.question
    }

    /// Active revision number.
    #[must_use]
    pub const fn rev(&self) -> u64 {
        self.rev
    }

    /// Whether this question slot has already been settled.
    #[must_use]
    pub const fn is_settled(&self) -> bool {
        self.settled
    }

    /// The recorded settlement reply, if this question slot has been settled.
    #[must_use]
    pub fn settled_reply(&self) -> Option<&SettledQuestionReply> {
        self.settled_reply.as_ref()
    }

    /// Settle this question slot exactly once via a validated `question.reply`.
    pub fn settle(&mut self, reply: &QuestionReply) -> Result<SettledQuestionReply, DuetContractError> {
        if reply_attempts_approval_or_build_grant(reply) {
            return Err(DuetContractError::ApprovalViaReplyForbidden);
        }
        if reply.op != QUESTION_REPLY_WIRE_OP {
            return Err(DuetContractError::InvalidReplyWireOp);
        }
        if self.settled {
            return Err(DuetContractError::AlreadySettled);
        }
        if reply.question_id != self.question.question_id {
            return Err(DuetContractError::QuestionIdMismatch);
        }
        if reply.rev != self.rev {
            return Err(DuetContractError::StaleQuestionRevision);
        }

        let selected_choice = match reply.choice_index {
            Some(idx) => {
                let Some(label) = self.question.choices.get(idx) else {
                    return Err(DuetContractError::InvalidChoiceIndex);
                };
                Some(label.clone())
            }
            None => None,
        };

        let own_words = match reply.text.as_deref() {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else if !self.question.allow_own_words {
                    return Err(DuetContractError::InvalidReplyContent);
                } else {
                    Some(trimmed.to_owned())
                }
            }
            None => None,
        };

        if selected_choice.is_none() && own_words.is_none() {
            return Err(DuetContractError::InvalidReplyContent);
        }

        let settled = SettledQuestionReply {
            question_id: self.question.question_id.clone(),
            rev: self.rev,
            selected_choice,
            own_words,
        };
        self.settled = true;
        self.settled_reply = Some(settled.clone());
        Ok(settled)
    }
}

/// Proves that quoted `TASK-QUESTION:` (or `TASK-NOT-NOW:`) text inside unverified model prose
/// NEVER produces a [`StructuredQuestion`].
///
/// - If legacy text-scrape markers appear in unverified prose, returns
///   `Err(DuetContractError::LegacyTextScrapeSpoofRejected)`.
/// - Otherwise returns `Ok(None)` — unverified prose never fabricates a question.
pub fn reject_legacy_text_scrape_spoof(
    raw_assistant_text: &str,
) -> Result<Option<StructuredQuestion>, DuetContractError> {
    let lower = raw_assistant_text.to_ascii_lowercase();
    if LEGACY_SCRAPE_MARKERS.iter().any(|m| lower.contains(m)) {
        return Err(DuetContractError::LegacyTextScrapeSpoofRejected);
    }
    Ok(None)
}

/// Extract a [`StructuredQuestion`] ONLY when emitted through the structured `asks: true` channel.
///
/// When `asks == false`, any structured payload is rejected (`AsksFlagRequired`) and unverified
/// prose is checked via [`reject_legacy_text_scrape_spoof`]. When `asks == true`, unverified prose
/// is never scraped; only the validated `structured_payload` is accepted.
pub fn extract_structured_question(
    asks: bool,
    structured_payload: Option<StructuredQuestion>,
    raw_assistant_text: &str,
) -> Result<Option<StructuredQuestion>, DuetContractError> {
    if !asks {
        if structured_payload.is_some() {
            return Err(DuetContractError::AsksFlagRequired);
        }
        return reject_legacy_text_scrape_spoof(raw_assistant_text);
    }
    match structured_payload {
        Some(question) => {
            question.validate()?;
            Ok(Some(question))
        }
        None => Ok(None),
    }
}

// ============================================================================
// 4. Unified `not_now` / `rather_not` / `resume_at` & Protected Time (DUET-F8)
// ============================================================================

/// Protected privacy/sleep window context (`PIC-2` mirror + Diary wall).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProtectedTimeContext {
    pub is_diary: bool,
    pub is_novie_private_time: bool,
    pub is_novie_sleep_hour: bool,
}

impl ProtectedTimeContext {
    /// Normal non-protected window (outside Diary, private time, and sleep hour).
    #[must_use]
    pub const fn open() -> Self {
        Self {
            is_diary: false,
            is_novie_private_time: false,
            is_novie_sleep_hour: false,
        }
    }

    /// Diary room context.
    #[must_use]
    pub const fn diary() -> Self {
        Self {
            is_diary: true,
            is_novie_private_time: false,
            is_novie_sleep_hour: false,
        }
    }

    /// Novie's private time window.
    #[must_use]
    pub const fn novie_private_time() -> Self {
        Self {
            is_diary: false,
            is_novie_private_time: true,
            is_novie_sleep_hour: false,
        }
    }

    /// Novie's sleep hour window (`PIC-2` mirror).
    #[must_use]
    pub const fn novie_sleep_hour() -> Self {
        Self {
            is_diary: false,
            is_novie_private_time: false,
            is_novie_sleep_hour: true,
        }
    }

    /// Returns `true` if any protected wall is active.
    #[must_use]
    pub const fn is_protected(self) -> bool {
        self.is_diary || self.is_novie_private_time || self.is_novie_sleep_hour
    }
}

/// Unified deferral kind reconciling `not_now` vs `rather_not` (`DUET-F8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeferralKind {
    NotNow,
    RatherNot,
}

/// Task deferral record with optional future `resume_at_ms` for `NotNow` only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeferralRecord {
    pub kind: DeferralKind,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_at_ms: Option<u64>,
}

/// Evaluation outcome when checking whether a deferred task may auto-resume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoResumeDecision {
    /// Outside protected windows and `now_ms >= resume_at_ms`: safe to auto-resume now.
    ResumeNow,
    /// `resume_at_ms` is still in the future.
    NotDueYet { resume_at_ms: u64 },
    /// `NotNow` without `resume_at_ms`: stays deferred until owner resumes manually.
    ManualOnly,
    /// `RatherNot`: never auto-resumes.
    NeverAutoResume,
    /// `now_ms >= resume_at_ms`, but Diary, private time, or sleep hour is active (`PIC-2`).
    DeferredByProtectedWindow,
}

impl DeferralRecord {
    /// Validate deferral fields relative to `now_ms`.
    pub fn validate(&self, now_ms: u64) -> Result<(), DuetContractError> {
        if self.reason.trim().is_empty() {
            return Err(DuetContractError::EmptyDeferralReason);
        }
        match self.kind {
            DeferralKind::RatherNot => {
                if self.resume_at_ms.is_some() {
                    return Err(DuetContractError::RatherNotCannotAutoResume);
                }
            }
            DeferralKind::NotNow => {
                if self
                    .resume_at_ms
                    .is_some_and(|resume_at| resume_at <= now_ms)
                {
                    return Err(DuetContractError::ResumeAtMustBeFuture);
                }
            }
        }
        Ok(())
    }

    /// Validate and schedule an optional auto-resume timestamp.
    ///
    /// Enforces that `NotNow` with future `resume_at_ms` schedules auto-resume ONLY outside
    /// Diary, Novie's private time, and Novie's sleep hour (`PIC-2`), while `RatherNot` never
    /// auto-resumes.
    pub fn schedule_auto_resume(
        &self,
        now_ms: u64,
        target_window: ProtectedTimeContext,
    ) -> Result<Option<u64>, DuetContractError> {
        self.validate(now_ms)?;
        match self.kind {
            DeferralKind::RatherNot => Ok(None),
            DeferralKind::NotNow => match self.resume_at_ms {
                Some(resume_at) => {
                    if target_window.is_protected() {
                        return Err(DuetContractError::ProtectedWindowForbidsAutoResume);
                    }
                    Ok(Some(resume_at))
                }
                None => Ok(None),
            },
        }
    }

    /// Evaluate whether an existing deferral may auto-resume at `now_ms` under `current_window`.
    pub fn evaluate_auto_resume(
        &self,
        now_ms: u64,
        current_window: ProtectedTimeContext,
    ) -> Result<AutoResumeDecision, DuetContractError> {
        if self.reason.trim().is_empty() {
            return Err(DuetContractError::EmptyDeferralReason);
        }
        match self.kind {
            DeferralKind::RatherNot => {
                if self.resume_at_ms.is_some() {
                    return Err(DuetContractError::RatherNotCannotAutoResume);
                }
                Ok(AutoResumeDecision::NeverAutoResume)
            }
            DeferralKind::NotNow => match self.resume_at_ms {
                None => Ok(AutoResumeDecision::ManualOnly),
                Some(resume_at) if now_ms < resume_at => {
                    Ok(AutoResumeDecision::NotDueYet {
                        resume_at_ms: resume_at,
                    })
                }
                Some(_) if current_window.is_protected() => {
                    Ok(AutoResumeDecision::DeferredByProtectedWindow)
                }
                Some(_) => Ok(AutoResumeDecision::ResumeNow),
            },
        }
    }
}

// ============================================================================
// 5. Canonical 14-Kind Step Feed & 8-State Light Projection (ACTION-MOVEMENT §5)
// ============================================================================

/// Canonical 14-kind step action taxonomy (`ACTION-MOVEMENT.md` §5), plus `UnknownQuiet`
/// deserializing any unrecognized wire string quietly without error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
    #[serde(other)]
    UnknownQuiet,
}

impl ActionKind {
    /// All 14 canonical `ACTION-MOVEMENT.md` §5 action kinds in canonical order.
    pub const CANONICAL_ALL: [Self; CANONICAL_ACTION_KIND_COUNT] = [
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

    /// Canonical wire string.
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
            Self::UnknownQuiet => "unknown_quiet",
        }
    }

    /// Map a wire kind string cleanly; unknown strings map quietly to [`Self::UnknownQuiet`].
    #[must_use]
    pub fn from_wire(raw: &str) -> Self {
        match raw.trim() {
            "thinking" => Self::Thinking,
            "ranking" => Self::Ranking,
            "reading" => Self::Reading,
            "searching" => Self::Searching,
            "writing" => Self::Writing,
            "drawing" => Self::Drawing,
            "code" => Self::Code,
            "testing" => Self::Testing,
            "tool" => Self::Tool,
            "listening" => Self::Listening,
            "speaking" => Self::Speaking,
            "handing" => Self::Handing,
            "back" => Self::Back,
            "helping" => Self::Helping,
            _ => Self::UnknownQuiet,
        }
    }

    /// Map legacy UI step keys (from `STEP_LABEL` in `NextTasks.tsx`) onto the canonical 14 kinds.
    #[must_use]
    pub fn from_legacy_ui_step(raw: &str) -> Self {
        match raw.trim() {
            "planning" | "asking" | "thinking" | "shortening" => Self::Thinking,
            "memory" | "reading" => Self::Reading,
            "looking" | "searching" | "browsing" | "screen" => Self::Searching,
            "listening" => Self::Listening,
            "writing" => Self::Writing,
            "drawing" => Self::Drawing,
            "terminal" | "code" => Self::Code,
            "helping" => Self::Helping,
            other => Self::from_wire(other),
        }
    }

    /// Returns `true` for the quiet unknown fallback variant.
    #[must_use]
    pub const fn is_quiet_unknown(self) -> bool {
        matches!(self, Self::UnknownQuiet)
    }
}

/// Strict three-colour light law (`ACTION-MOVEMENT.md` §1.3: white, yellow, green, or no light).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightColor {
    None,
    White,
    Yellow,
    Green,
}

/// Canonical 8-state light indicator taxonomy (`ACTION-MOVEMENT.md` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightState {
    Working,
    Stopping,
    #[serde(rename = "needs", alias = "needs_you")]
    Needs,
    Ready,
    Waiting,
    Done,
    Stopped,
    Failed,
}

impl LightState {
    /// All 8 canonical light states.
    pub const ALL: [Self; CANONICAL_LIGHT_STATE_COUNT] = [
        Self::Working,
        Self::Stopping,
        Self::Needs,
        Self::Ready,
        Self::Waiting,
        Self::Done,
        Self::Stopped,
        Self::Failed,
    ];

    /// Map each light state to the strict 3-colour law (white=working, yellow=needs, green=ready;
    /// no 4th colour).
    #[must_use]
    pub const fn color(self) -> LightColor {
        match self {
            Self::Working => LightColor::White,
            Self::Needs => LightColor::Yellow,
            Self::Ready => LightColor::Green,
            Self::Stopping | Self::Waiting | Self::Done | Self::Stopped | Self::Failed => {
                LightColor::None
            }
        }
    }

    /// A question, approval, or active stop freezes the background picture (`ACTION-MOVEMENT.md` §1.4).
    #[must_use]
    pub const fn freezes_picture(self) -> bool {
        matches!(self, Self::Needs | Self::Stopping)
    }
}

/// Canonical ordered step event emitted by Novie, the autorouter, and task harnesses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepEvent {
    pub run: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub seq: u64,
    pub at_ms: u64,
    pub kind: ActionKind,
    pub state: LightState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
}

/// Verify that `who` contains only a public model/helper name (never paths, URLs, addresses, or
/// private/Diary text).
fn is_public_who_name(who: &str) -> bool {
    let trimmed = who.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 64 {
        return false;
    }
    if trimmed.contains("://")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('@')
    {
        return false;
    }
    !text_contains_private_leak(trimmed, false, &[])
}

impl StepEvent {
    /// Validate event fields (`run` non-empty, `who` strictly public-name-only).
    pub fn validate(&self) -> Result<(), DuetContractError> {
        if self.run.trim().is_empty() {
            return Err(DuetContractError::EmptyStepRunId);
        }
        if self
            .who
            .as_deref()
            .is_some_and(|who| !is_public_who_name(who))
        {
            return Err(DuetContractError::NonPublicStepWho);
        }
        Ok(())
    }
}

/// Projected step feed snapshot ready for UI/API delivery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepFeedSnapshot {
    /// `None` on Diary, Novie private time, or Novie sleep hour (`steps: null` on wire).
    pub steps: Option<Vec<StepEvent>>,
    /// `true` if transport heartbeat exceeded [`HEARTBEAT_STALE_THRESHOLD_MS`] (15 s).
    pub stale_unknown: bool,
    /// Step events NEVER trigger user notifications (invariant: always `false`).
    pub triggers_notice: bool,
}

/// Isolated `PIC-2` sleep-hour step suppression predicate.
const fn suppress_step_feed_for_sleep_hour(window: ProtectedTimeContext) -> bool {
    window.is_novie_sleep_hour
}

/// Returns `true` when ALL step events must be suppressed (`steps: None`).
const fn should_suppress_step_feed(window: ProtectedTimeContext) -> bool {
    window.is_diary
        || window.is_novie_private_time
        || suppress_step_feed_for_sleep_hour(window)
}

/// Projects raw step events into a privacy-safe, ordered feed (`steps: None` during Diary,
/// Novie private time, or Novie sleep hour).
#[derive(Debug, Clone, Copy, Default)]
pub struct StepFeedProjector;

impl StepFeedProjector {
    /// Construct a new [`StepFeedProjector`].
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Project a single step event under `window`.
    ///
    /// Returns `Ok(None)` on Diary, Novie private time, or Novie sleep hour.
    pub fn project_event(
        &self,
        window: ProtectedTimeContext,
        event: &StepEvent,
    ) -> Result<Option<StepEvent>, DuetContractError> {
        if should_suppress_step_feed(window) {
            return Ok(None);
        }
        event.validate()?;
        Ok(Some(event.clone()))
    }

    /// Project a sequence of step events into a [`StepFeedSnapshot`].
    ///
    /// - Suppresses ALL step events (`steps: None`) on Diary, Novie private time, or Novie sleep hour.
    /// - Orders projected events deterministically by `(seq, at_ms)`.
    /// - Marks `stale_unknown = true` when `now_ms - last_heartbeat_ok_ms > 15_000`.
    /// - Always sets `triggers_notice = false`.
    pub fn project_feed(
        &self,
        window: ProtectedTimeContext,
        events: &[StepEvent],
        last_heartbeat_ok_ms: u64,
        now_ms: u64,
    ) -> Result<StepFeedSnapshot, DuetContractError> {
        if should_suppress_step_feed(window) {
            return Ok(StepFeedSnapshot {
                steps: None,
                stale_unknown: false,
                triggers_notice: false,
            });
        }

        let mut projected = Vec::with_capacity(events.len());
        for event in events {
            event.validate()?;
            projected.push(event.clone());
        }
        projected.sort_by_key(|ev| (ev.seq, ev.at_ms));

        let stale_unknown = now_ms.saturating_sub(last_heartbeat_ok_ms) > HEARTBEAT_STALE_THRESHOLD_MS;

        Ok(StepFeedSnapshot {
            steps: Some(projected),
            stale_unknown,
            triggers_notice: false,
        })
    }
}

// ============================================================================
// 6. Composite Duet Task Record State Machine
// ============================================================================

/// Complete in-memory state machine for a single Duet task, enforcing every contract invariant
/// across state transitions, `stuck` outcomes, structured questions, link-only approvals, and
/// `not_now`/`rather_not` deferrals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuetTaskRecord {
    pub task_id: String,
    pub state: DuetTaskState,
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stuck: Option<StuckOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_question: Option<QuestionSlot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_approval: Option<ApprovalPointer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferral: Option<DeferralRecord>,
}

impl DuetTaskRecord {
    /// Create a newly queued Duet task record.
    #[must_use]
    pub fn new(task_id: impl Into<String>) -> Self {
        Self {
            task_id: task_id.into(),
            state: DuetTaskState::Queued,
            version: 0,
            stuck: None,
            active_question: None,
            active_approval: None,
            deferral: None,
        }
    }

    /// Move the task into [`DuetTaskState::Working`].
    pub fn begin_working(&mut self) -> Result<(), DuetContractError> {
        match self.state {
            DuetTaskState::Queued
            | DuetTaskState::PutOff
            | DuetTaskState::Ready
            | DuetTaskState::Stuck
            | DuetTaskState::Working => {
                self.state = DuetTaskState::Working;
                self.stuck = None;
                self.deferral = None;
                Ok(())
            }
            from => Err(DuetContractError::InvalidStateTransition {
                from,
                to: DuetTaskState::Working,
            }),
        }
    }

    /// Complete a working round with a new version (`Ready` — never `Done`).
    pub fn mark_ready(&mut self) -> Result<(), DuetContractError> {
        if self.state != DuetTaskState::Working {
            return Err(DuetContractError::InvalidStateTransition {
                from: self.state,
                to: DuetTaskState::Ready,
            });
        }
        self.version = self.version.saturating_add(1);
        self.state = DuetTaskState::Ready;
        self.stuck = None;
        self.active_question = None;
        self.active_approval = None;
        self.deferral = None;
        Ok(())
    }

    /// Record a terminal failure (`Failed`, distinct from `Stuck`).
    pub fn mark_failed(&mut self) -> Result<(), DuetContractError> {
        match self.state {
            DuetTaskState::Queued | DuetTaskState::Working => {
                self.state = DuetTaskState::Failed;
                self.stuck = None;
                Ok(())
            }
            from => Err(DuetContractError::InvalidStateTransition {
                from,
                to: DuetTaskState::Failed,
            }),
        }
    }

    /// Record a first-class [`StuckOutcome`] (`DUET-F4`), validating bounds and `VOUCHED=false`
    /// zero-leak rules.
    pub fn record_stuck(
        &mut self,
        outcome: StuckOutcome,
        vouched: bool,
    ) -> Result<(), DuetContractError> {
        if self.state != DuetTaskState::Working {
            return Err(DuetContractError::InvalidStateTransition {
                from: self.state,
                to: DuetTaskState::Stuck,
            });
        }
        outcome.validate(vouched)?;
        self.state = DuetTaskState::Stuck;
        self.stuck = Some(outcome);
        self.active_question = None;
        self.active_approval = None;
        Ok(())
    }

    /// Attach a structured `choose` question (`asks: true`) — refuses if an `allow` approval is
    /// already active so `choose` and `allow` are never mixed.
    pub fn ask_question(
        &mut self,
        question: StructuredQuestion,
        rev: u64,
    ) -> Result<(), DuetContractError> {
        if self.active_approval.is_some() {
            return Err(DuetContractError::ApprovalMustBeSeparate);
        }
        if self.state != DuetTaskState::Working {
            return Err(DuetContractError::InvalidStateTransition {
                from: self.state,
                to: DuetTaskState::NeedsYou,
            });
        }
        let slot = QuestionSlot::new(question, rev)?;
        self.state = DuetTaskState::NeedsYou;
        self.active_question = Some(slot);
        Ok(())
    }

    /// Settle the active structured question via `question.reply` and resume [`DuetTaskState::Working`].
    pub fn reply_to_question(
        &mut self,
        reply: &QuestionReply,
    ) -> Result<SettledQuestionReply, DuetContractError> {
        if reply_attempts_approval_or_build_grant(reply) {
            return Err(DuetContractError::ApprovalViaReplyForbidden);
        }
        let Some(slot) = self.active_question.as_mut() else {
            return Err(DuetContractError::InvalidStateTransition {
                from: self.state,
                to: DuetTaskState::Working,
            });
        };
        let settled = slot.settle(reply)?;
        self.state = DuetTaskState::Working;
        Ok(settled)
    }

    /// Attach a link-only, user-only [`ApprovalPointer`] — refuses if an unsettled structured
    /// question is active so `choose` and `allow` are never mixed.
    pub fn request_approval(
        &mut self,
        pointer: ApprovalPointer,
    ) -> Result<(), DuetContractError> {
        if self
            .active_question
            .as_ref()
            .is_some_and(|slot| !slot.is_settled())
        {
            return Err(DuetContractError::ApprovalMustBeSeparate);
        }
        if self.state != DuetTaskState::Working {
            return Err(DuetContractError::InvalidStateTransition {
                from: self.state,
                to: DuetTaskState::NeedsYou,
            });
        }
        pointer.validate()?;
        self.state = DuetTaskState::NeedsYou;
        self.active_approval = Some(pointer);
        Ok(())
    }

    /// Put the task off with a validated [`DeferralRecord`] (`not_now` or `rather_not`).
    pub fn defer(
        &mut self,
        record: DeferralRecord,
        now_ms: u64,
        target_window: ProtectedTimeContext,
    ) -> Result<Option<u64>, DuetContractError> {
        if !matches!(
            self.state,
            DuetTaskState::Queued | DuetTaskState::Working | DuetTaskState::NeedsYou
        ) {
            return Err(DuetContractError::InvalidStateTransition {
                from: self.state,
                to: DuetTaskState::PutOff,
            });
        }
        let scheduled = record.schedule_auto_resume(now_ms, target_window)?;
        self.state = DuetTaskState::PutOff;
        self.deferral = Some(record);
        self.active_question = None;
        self.active_approval = None;
        Ok(scheduled)
    }

    /// Check auto-resume eligibility for a `PutOff` task at `now_ms` under `current_window`.
    pub fn evaluate_deferral_auto_resume(
        &mut self,
        now_ms: u64,
        current_window: ProtectedTimeContext,
    ) -> Result<AutoResumeDecision, DuetContractError> {
        let Some(record) = self.deferral.as_ref() else {
            return Ok(AutoResumeDecision::ManualOnly);
        };
        let decision = record.evaluate_auto_resume(now_ms, current_window)?;
        if decision == AutoResumeDecision::ResumeNow && self.state == DuetTaskState::PutOff {
            self.state = DuetTaskState::Queued;
            self.deferral = None;
        }
        Ok(decision)
    }

    /// Transition the task to [`DuetTaskState::Done`] — strictly owner-only.
    pub fn transition_to_done(&mut self, actor: Actor) -> Result<(), DuetContractError> {
        let next = transition_to_done(self.state, actor)?;
        self.state = next;
        self.active_question = None;
        self.active_approval = None;
        self.deferral = None;
        Ok(())
    }

    /// Reopen a [`DuetTaskState::Done`] task — strictly owner-only.
    pub fn reopen(&mut self, actor: Actor) -> Result<(), DuetContractError> {
        if !actor_can_mark_done(actor) {
            return Err(DuetContractError::OwnerOnlyReopen);
        }
        if self.state != DuetTaskState::Done {
            return Err(DuetContractError::InvalidStateTransition {
                from: self.state,
                to: DuetTaskState::Queued,
            });
        }
        self.state = DuetTaskState::Queued;
        Ok(())
    }
}
