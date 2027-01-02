//! Pure opt-in harness quest pattern detector using structural shapes and counts only
//! (Goal Item 57 Slice 1).
//!
//! Strictly OFF by default (`NOEVIA_HARNESS_QUESTS` unset or empty) and NOT wired to any live
//! route. Pure in-memory analysis logic: zero `std::fs`, zero network/cloud calls, zero
//! auto-apply, zero Diary/private-time reads, zero raw chat text, zero quotes, zero names.

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Environment switch enabling the harness quest pattern detector (unset or empty = OFF).
pub const HARNESS_QUESTS_ENV: &str = "NOEVIA_HARNESS_QUESTS";

/// Hard bounds on analysis window, thresholds, token lengths, and event batch size.
pub const MAX_ANALYSIS_WINDOW_DAYS: u64 = 14;
pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;
pub const MIN_REPEAT_THRESHOLD: usize = 3;
pub const MIN_FAILURE_THRESHOLD: usize = 2;
pub const MAX_SHAPE_TOKEN_LEN: usize = 48;
pub const MAX_EVENTS: usize = 2048;

/// Feature flag configuration (strictly OFF by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HarnessQuestsConfig {
    pub enabled: bool,
}

impl HarnessQuestsConfig {
    fn parse_value(val: Option<&str>) -> Result<Self, QuestError> {
        match val {
            None | Some("") => Ok(Self { enabled: false }),
            Some("1") => Ok(Self { enabled: true }),
            Some(_) => Err(QuestError::InvalidConfig),
        }
    }

    /// Parse `NOEVIA_HARNESS_QUESTS` via a lookup closure.
    /// Unset or `""` -> OFF (`enabled: false`); `"1"` -> ON; anything else -> fail closed.
    pub fn from_lookup<F>(get: &F) -> Result<Self, QuestError>
    where
        F: Fn(&str) -> Option<String>,
    {
        Self::parse_value(get(HARNESS_QUESTS_ENV).as_deref())
    }

    pub fn from_env() -> Result<Self, QuestError> {
        match std::env::var_os(HARNESS_QUESTS_ENV) {
            None => Self::parse_value(None),
            Some(os_val) => {
                let s = os_val.to_str().ok_or(QuestError::InvalidConfig)?;
                Self::parse_value(Some(s))
            }
        }
    }
}

/// Structured fail-closed error returned by the harness quest detector.
/// Never echoes raw tokens or environment values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestError {
    InvalidConfig,
    Disabled,
    UserNotOptedIn,
    InvalidWindow,
    SensitiveSourceForbidden,
    InvalidShapeToken,
    InvalidTimestamp,
    TooManyEvents,
}

impl QuestError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::Disabled => "disabled",
            Self::UserNotOptedIn => "user_not_opted_in",
            Self::InvalidWindow => "invalid_window",
            Self::SensitiveSourceForbidden => "sensitive_source_forbidden",
            Self::InvalidShapeToken => "invalid_shape_token",
            Self::InvalidTimestamp => "invalid_timestamp",
            Self::TooManyEvents => "too_many_events",
        }
    }
}

impl fmt::Display for QuestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for QuestError {}

/// Source tag for quest pattern events.
/// ONLY `NonPrivateChat` and `HarnessWorkflow` are permitted; every private/sensitive or unknown
/// variant fails closed with `QuestError::SensitiveSourceForbidden`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventSourceKind {
    NonPrivateChat,
    HarnessWorkflow,
    Diary,
    PrivateTime,
    Dreams,
    Mail,
    Credentials,
    NovieHome,
    #[serde(other)]
    Unknown,
}

impl EventSourceKind {
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::NonPrivateChat | Self::HarnessWorkflow)
    }
}

/// Structured outcome class of a tool/workflow pattern event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternOutcome {
    Success,
    Failure,
    Timeout,
    RetryNeeded,
}

/// Opt-in scope governing one analysis pass (default `user_opted_in: false`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuestSourceScope {
    pub user_opted_in: bool,
    pub analysis_window_days: u64,
    pub source_kind: EventSourceKind,
}

impl Default for QuestSourceScope {
    fn default() -> Self {
        Self {
            user_opted_in: false,
            analysis_window_days: MAX_ANALYSIS_WINDOW_DAYS,
            source_kind: EventSourceKind::Unknown,
        }
    }
}

fn has_secret_prefix_or_marker(raw: &str, folded: &str) -> bool {
    if raw.starts_with("sk-")
        || raw.starts_with("sk_")
        || raw.starts_with("ghp_")
        || raw.starts_with("gho_")
        || raw.starts_with("github_pat_")
        || raw.starts_with("xoxb-")
        || raw.starts_with("xoxp-")
        || raw.starts_with("nvs_")
        || raw.starts_with("akia")
        || raw.starts_with("aiza")
    {
        return true;
    }
    if raw.split(['_', '-']).any(|seg| {
        matches!(
            seg,
            "bearer" | "secret" | "password" | "passwd" | "apikey" | "token"
        ) || (seg.len() >= 24 && seg.bytes().any(|b| b.is_ascii_digit()))
    }) {
        return true;
    }
    folded.contains("apikey")
        || folded.contains("privatekey")
        || folded.contains("githubpat")
}

fn has_sensitive_marker(raw: &str, folded: &str) -> bool {
    if folded.contains("noeviadiary")
        || folded.contains("diaryro")
        || folded.contains("notestocheck")
        || folded.contains("noviehome")
        || folded.contains("opencloud")
        || folded.contains("privatetime")
        || folded.contains("credentials")
        || folded.contains("jellyfin")
    {
        return true;
    }
    raw.split(['_', '-']).any(|seg| {
        matches!(
            seg,
            "diary" | "diaryro" | "novie" | "dreams" | "mail" | "credential" | "credentials" | "sshd"
        )
    })
}

/// Type-level privacy wall: accepts ONLY strict lowercase structural shape tokens
/// (`[a-z0-9][a-z0-9_-]{0,47}`). Rejects spaces, quotes, emails, URLs, paths, secret prefixes,
/// opaque digit-bearing runs `>= 24` chars, sensitive Diary/Novie/private markers, and any
/// control/bidi/zero-width/non-ASCII characters.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct SafeShapeToken(String);

impl SafeShapeToken {
    pub fn try_new(raw: &str) -> Result<Self, QuestError> {
        if raw.is_empty() || raw.len() > MAX_SHAPE_TOKEN_LEN {
            return Err(QuestError::InvalidShapeToken);
        }
        let bytes = raw.as_bytes();
        let Some(&first) = bytes.first() else {
            return Err(QuestError::InvalidShapeToken);
        };
        if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
            return Err(QuestError::InvalidShapeToken);
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(*b, b'_' | b'-'))
        {
            return Err(QuestError::InvalidShapeToken);
        }
        let folded: String = raw
            .chars()
            .filter(|c| !matches!(*c, '_' | '-'))
            .collect();
        if has_secret_prefix_or_marker(raw, &folded) || has_sensitive_marker(raw, &folded) {
            return Err(QuestError::InvalidShapeToken);
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl<'de> Deserialize<'de> for SafeShapeToken {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct TokenVisitor;

        impl Visitor<'_> for TokenVisitor {
            type Value = SafeShapeToken;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict lowercase structural shape token ([a-z0-9][a-z0-9_-]{0,47})")
            }

            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                SafeShapeToken::try_new(v).map_err(|_| E::custom("invalid shape token"))
            }
        }

        deserializer.deserialize_str(TokenVisitor)
    }
}

/// Strictly structural event input — contains NO raw chat text, quotes, paths, or names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolPatternEvent {
    pub source: EventSourceKind,
    pub outcome: PatternOutcome,
    pub pattern_token: SafeShapeToken,
    pub tool_class_token: SafeShapeToken,
    pub occurred_at_ms: u64,
}

/// Aggregated harness quest suggestion containing structural tokens and counts ONLY.
/// Hard invariants: `auto_apply_allowed == false`, `novie_notified_required == true`,
/// `local_novie_planned_only == true`, `cloud_plan_brief_sanitized == true`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestProposal {
    pub pattern_token: SafeShapeToken,
    pub tool_class_token: SafeShapeToken,
    pub repeat_count: usize,
    pub failure_count: usize,
    pub retry_count: usize,
    pub window_days: u64,
    pub auto_apply_allowed: bool,
    pub novie_notified_required: bool,
    pub local_novie_planned_only: bool,
    pub cloud_plan_brief_sanitized: bool,
}

#[derive(Default)]
struct PatternStats {
    repeat_count: usize,
    failure_count: usize,
    retry_count: usize,
}

/// Detect repeated non-private structural patterns over a `<= 14`-day opted-in window and emit
/// deterministically sorted [`QuestProposal`] records.
/// Pure in-memory logic: zero `std::fs`, zero network/cloud calls, zero auto-apply.
pub fn detect_harness_quests(
    config: HarnessQuestsConfig,
    scope: &QuestSourceScope,
    events: &[ToolPatternEvent],
    now_ms: u64,
) -> Result<Vec<QuestProposal>, QuestError> {
    if !config.enabled {
        return Err(QuestError::Disabled);
    }
    if !scope.user_opted_in {
        return Err(QuestError::UserNotOptedIn);
    }
    if scope.analysis_window_days == 0 || scope.analysis_window_days > MAX_ANALYSIS_WINDOW_DAYS {
        return Err(QuestError::InvalidWindow);
    }
    if !scope.source_kind.is_allowed() {
        return Err(QuestError::SensitiveSourceForbidden);
    }
    if events.len() > MAX_EVENTS {
        return Err(QuestError::TooManyEvents);
    }

    let window_ms = scope
        .analysis_window_days
        .checked_mul(DAY_MS)
        .ok_or(QuestError::InvalidWindow)?;
    let window_start_ms = now_ms.saturating_sub(window_ms);

    let mut counts: BTreeMap<(&SafeShapeToken, &SafeShapeToken), PatternStats> = BTreeMap::new();
    for event in events {
        // Hard per-event privacy check: refuse ANY forbidden source anywhere in the batch.
        if !event.source.is_allowed() {
            return Err(QuestError::SensitiveSourceForbidden);
        }
        if event.occurred_at_ms > now_ms {
            return Err(QuestError::InvalidTimestamp);
        }
        if event.occurred_at_ms < window_start_ms {
            continue;
        }
        let stats = counts
            .entry((&event.pattern_token, &event.tool_class_token))
            .or_default();
        stats.repeat_count += 1;
        match event.outcome {
            PatternOutcome::Failure | PatternOutcome::Timeout => {
                stats.failure_count += 1;
            }
            PatternOutcome::RetryNeeded => {
                stats.retry_count += 1;
            }
            PatternOutcome::Success => {}
        }
    }

    let mut proposals = Vec::new();
    for ((pattern_token, tool_class_token), stats) in counts {
        if stats.repeat_count >= MIN_REPEAT_THRESHOLD
            || stats.failure_count >= MIN_FAILURE_THRESHOLD
        {
            proposals.push(QuestProposal {
                pattern_token: pattern_token.clone(),
                tool_class_token: tool_class_token.clone(),
                repeat_count: stats.repeat_count,
                failure_count: stats.failure_count,
                retry_count: stats.retry_count,
                window_days: scope.analysis_window_days,
                auto_apply_allowed: false,
                novie_notified_required: true,
                local_novie_planned_only: true,
                cloud_plan_brief_sanitized: true,
            });
        }
    }

    proposals.sort_by(|a, b| {
        b.failure_count
            .cmp(&a.failure_count)
            .then_with(|| b.repeat_count.cmp(&a.repeat_count))
            .then_with(|| a.pattern_token.cmp(&b.pattern_token))
            .then_with(|| a.tool_class_token.cmp(&b.tool_class_token))
    });

    Ok(proposals)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE_NOW: u64 = 30 * DAY_MS;

    fn on_cfg() -> HarnessQuestsConfig {
        HarnessQuestsConfig { enabled: true }
    }

    fn opted_in_scope(days: u64, source_kind: EventSourceKind) -> QuestSourceScope {
        QuestSourceScope {
            user_opted_in: true,
            analysis_window_days: days,
            source_kind,
        }
    }

    fn ev(
        source: EventSourceKind,
        outcome: PatternOutcome,
        pattern: &str,
        tool: &str,
        occurred_at_ms: u64,
    ) -> Result<ToolPatternEvent, QuestError> {
        Ok(ToolPatternEvent {
            source,
            outcome,
            pattern_token: SafeShapeToken::try_new(pattern)?,
            tool_class_token: SafeShapeToken::try_new(tool)?,
            occurred_at_ms,
        })
    }

    #[test]
    fn config_and_opt_in_and_window_fail_closed() {
        assert!(!HarnessQuestsConfig::default().enabled);
        assert!(!QuestSourceScope::default().user_opted_in);
        assert_eq!(
            HarnessQuestsConfig::from_lookup(&|_| None),
            Ok(HarnessQuestsConfig { enabled: false })
        );
        assert_eq!(
            HarnessQuestsConfig::from_lookup(&|_| Some(String::new())),
            Ok(HarnessQuestsConfig { enabled: false })
        );
        assert_eq!(
            HarnessQuestsConfig::from_lookup(&|_| Some("1".to_owned())),
            Ok(HarnessQuestsConfig { enabled: true })
        );
        for bad in ["0", "true", "yes", " 1", "1 "] {
            assert_eq!(
                HarnessQuestsConfig::from_lookup(&|_| Some(bad.to_owned())),
                Err(QuestError::InvalidConfig)
            );
        }

        let scope = opted_in_scope(14, EventSourceKind::HarnessWorkflow);
        assert_eq!(
            detect_harness_quests(HarnessQuestsConfig::default(), &scope, &[], BASE_NOW),
            Err(QuestError::Disabled)
        );
        assert_eq!(
            detect_harness_quests(on_cfg(), &QuestSourceScope::default(), &[], BASE_NOW),
            Err(QuestError::UserNotOptedIn)
        );
        assert_eq!(
            detect_harness_quests(
                on_cfg(),
                &opted_in_scope(0, EventSourceKind::HarnessWorkflow),
                &[],
                BASE_NOW
            ),
            Err(QuestError::InvalidWindow)
        );
        assert_eq!(
            detect_harness_quests(
                on_cfg(),
                &opted_in_scope(MAX_ANALYSIS_WINDOW_DAYS + 1, EventSourceKind::HarnessWorkflow),
                &[],
                BASE_NOW
            ),
            Err(QuestError::InvalidWindow)
        );
    }

    #[test]
    fn forbidden_sources_refused_in_scope_and_per_event() -> Result<(), QuestError> {
        let forbidden = [
            EventSourceKind::Diary,
            EventSourceKind::PrivateTime,
            EventSourceKind::Dreams,
            EventSourceKind::Mail,
            EventSourceKind::Credentials,
            EventSourceKind::NovieHome,
            EventSourceKind::Unknown,
        ];
        for src in forbidden {
            assert_eq!(
                detect_harness_quests(on_cfg(), &opted_in_scope(7, src), &[], BASE_NOW),
                Err(QuestError::SensitiveSourceForbidden),
                "expected scope forbid for {src:?}"
            );
            // Even when scope is allowed and event is outside 14d window, forbidden event fails closed!
            let bad_event = ev(src, PatternOutcome::Success, "retry_step", "build_tool", 1)?;
            assert_eq!(
                detect_harness_quests(
                    on_cfg(),
                    &opted_in_scope(7, EventSourceKind::HarnessWorkflow),
                    &[bad_event],
                    BASE_NOW
                ),
                Err(QuestError::SensitiveSourceForbidden),
                "expected event forbid for {src:?}"
            );
        }
        // Unknown serde source maps to EventSourceKind::Unknown -> refused.
        let unk: EventSourceKind = serde_json::from_str("\"private_journal\"")
            .map_err(|_| QuestError::InvalidConfig)?;
        assert_eq!(unk, EventSourceKind::Unknown);
        assert!(!unk.is_allowed());
        Ok(())
    }

    #[test]
    fn safe_shape_token_blocks_raw_text_quotes_secrets_paths_and_sensitive_markers() {
        for good in [
            "tool_retry_timeout",
            "build-cache-miss",
            "search_zero_results",
            "step2_parse_error",
            "a",
        ] {
            assert!(
                SafeShapeToken::try_new(good).is_ok(),
                "expected accept for {good:?}"
            );
        }
        let too_long = "a".repeat(MAX_SHAPE_TOKEN_LEN + 1);
        for bad in [
            "",
            too_long.as_str(),
            "_leading_underscore",
            "-leading-dash",
            "UpperCase",
            "has space",
            "has\"quote",
            "has'quote",
            "user@example.com",
            "https://example.test",
            "/var/lib/foo",
            "a\\b",
            "a.b",
            "a:b",
            "bad\u{202E}token",
            "bad\u{200B}token",
            "sk-1234567890",
            "sk_test_1234",
            "ghp_abc123",
            "github_pat_123",
            "nvs_abc123",
            "xoxb-123",
            "akiaiosfodnn7example",
            "aizasy123",
            "api_key_leak",
            "my_secret_value",
            "user_password",
            "bearer_auth",
            "0123456789abcdef0123456789abcdef",
            "diary_entry_read",
            "notes_to_check",
            "novie_home_dir",
            "opencloud_drive",
            "private_time_log",
            "dreams_summary",
            "mail_inbox",
            "credentials_dump",
        ] {
            assert_eq!(
                SafeShapeToken::try_new(bad),
                Err(QuestError::InvalidShapeToken),
                "expected reject for {bad:?}"
            );
        }
        assert!(serde_json::from_str::<SafeShapeToken>("\"hello world\"").is_err());
        assert!(serde_json::from_str::<ToolPatternEvent>(
            r#"{"source":"harness_workflow","outcome":"failure","patternToken":"retry_step","toolClassToken":"build_tool","occurredAtMs":1,"rawText":"secret"}"#
        )
        .is_err());
    }

    #[test]
    fn detector_aggregates_window_thresholds_sorts_and_forbids_auto_apply(
    ) -> Result<(), QuestError> {
        let events = vec![
            // Below threshold: 2 successes only -> NOT emitted.
            ev(
                EventSourceKind::HarnessWorkflow,
                PatternOutcome::Success,
                "rare_ok",
                "search_tool",
                BASE_NOW - DAY_MS,
            )?,
            ev(
                EventSourceKind::HarnessWorkflow,
                PatternOutcome::Success,
                "rare_ok",
                "search_tool",
                BASE_NOW - 2 * DAY_MS,
            )?,
            // Outside 14d window -> excluded (would otherwise push rare_ok to 3!).
            ev(
                EventSourceKind::HarnessWorkflow,
                PatternOutcome::Success,
                "rare_ok",
                "search_tool",
                BASE_NOW - 15 * DAY_MS,
            )?,
            // Repeat threshold met (3 events, 0 failures, 1 retry) -> emitted second.
            ev(
                EventSourceKind::NonPrivateChat,
                PatternOutcome::Success,
                "repeat_three",
                "format_tool",
                BASE_NOW - 14 * DAY_MS, // exact 14d boundary included!
            )?,
            ev(
                EventSourceKind::NonPrivateChat,
                PatternOutcome::RetryNeeded,
                "repeat_three",
                "format_tool",
                BASE_NOW - 3 * DAY_MS,
            )?,
            ev(
                EventSourceKind::NonPrivateChat,
                PatternOutcome::Success,
                "repeat_three",
                "format_tool",
                BASE_NOW - DAY_MS,
            )?,
            // Failure threshold met (2 failures/timeouts) -> emitted FIRST!
            ev(
                EventSourceKind::HarnessWorkflow,
                PatternOutcome::Failure,
                "build_timeout",
                "compiler_tool",
                BASE_NOW - 2 * DAY_MS,
            )?,
            ev(
                EventSourceKind::HarnessWorkflow,
                PatternOutcome::Timeout,
                "build_timeout",
                "compiler_tool",
                BASE_NOW - DAY_MS,
            )?,
        ];

        let scope = opted_in_scope(14, EventSourceKind::HarnessWorkflow);
        let proposals = detect_harness_quests(on_cfg(), &scope, &events, BASE_NOW)?;
        assert_eq!(proposals.len(), 2);

        let p0 = proposals.first().ok_or(QuestError::InvalidConfig)?;
        let p1 = proposals.get(1).ok_or(QuestError::InvalidConfig)?;

        assert_eq!(p0.pattern_token.as_str(), "build_timeout");
        assert_eq!(p0.repeat_count, 2);
        assert_eq!(p0.failure_count, 2);
        assert_eq!(p0.retry_count, 0);
        assert_eq!(p0.window_days, 14);
        assert!(!p0.auto_apply_allowed);
        assert!(p0.novie_notified_required);
        assert!(p0.local_novie_planned_only);
        assert!(p0.cloud_plan_brief_sanitized);

        assert_eq!(p1.pattern_token.as_str(), "repeat_three");
        assert_eq!(p1.repeat_count, 3);
        assert_eq!(p1.failure_count, 0);
        assert_eq!(p1.retry_count, 1);
        assert!(!p1.auto_apply_allowed);
        assert!(p1.novie_notified_required);
        assert!(p1.local_novie_planned_only);
        assert!(p1.cloud_plan_brief_sanitized);

        // Future timestamp fails closed.
        let future_ev = ev(
            EventSourceKind::HarnessWorkflow,
            PatternOutcome::Success,
            "future_step",
            "build_tool",
            BASE_NOW + 1,
        )?;
        assert_eq!(
            detect_harness_quests(on_cfg(), &scope, &[future_ev], BASE_NOW),
            Err(QuestError::InvalidTimestamp)
        );

        // TooManyEvents fails closed.
        let mut many = Vec::with_capacity(MAX_EVENTS + 1);
        for _ in 0..=MAX_EVENTS {
            many.push(ev(
                EventSourceKind::HarnessWorkflow,
                PatternOutcome::Success,
                "bulk_step",
                "build_tool",
                BASE_NOW,
            )?);
        }
        assert_eq!(
            detect_harness_quests(on_cfg(), &scope, &many, BASE_NOW),
            Err(QuestError::TooManyEvents)
        );
        Ok(())
    }
}
