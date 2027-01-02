//! Pure two-tier canary contract, DST-aware `America/New_York` blackout guard, and live-wire
//! verdict evaluator (Goal Item 68 Slice 1).
//!
//! Strictly OFF by default (`NOEVIA_TWO_TIER_CANARY` unset or empty) and NOT wired to any live
//! route. Pure in-memory validation and verdict logic: zero `std::fs`, zero
//! `std::process::Command`, zero network calls, zero floating-point arithmetic, and zero
//! prod/Diary/personal data.

use serde::{Deserialize, Serialize};

/// Environment switch enabling the two-tier canary contract (unset or empty = OFF).
pub const TWO_TIER_CANARY_ENV: &str = "NOEVIA_TWO_TIER_CANARY";

/// Hard latency budgets for Tier A (synthetic build-host replay) and Tier B (QA live-wire canary).
pub const TIER_A_MAX_WALL_MS: u64 = 120_000;
pub const TIER_B_MAX_WALL_MS: u64 = 60_000;

/// Strict prefix required for all ephemeral canary temp profiles and workspaces.
pub const CANARY_TEMP_PREFIX: &str = "/tmp/noevia-canary-";
pub const MAX_TIER_A_SUFFIX_LEN: usize = 128;

/// Blackout window in `America/New_York`: `[03:55, 05:00)` (`235..300` minutes past midnight).
pub const BLACKOUT_START_MINUTE_ET: u16 = 3 * 60 + 55;
pub const BLACKOUT_END_MINUTE_ET: u16 = 5 * 60;

/// First year governed by the current US DST schedule (2nd Sun Mar -> 1st Sun Nov).
const MIN_SUPPORTED_DST_YEAR: i32 = 2007;
const MAX_SUPPORTED_DST_YEAR: i32 = 9999;

/// Sensitive markers refused inside Tier A temp-profile suffixes (belt-and-suspenders).
const FORBIDDEN_SUFFIX_MARKERS: &[&str] = &[
    "diary",
    "novie",
    "opencloud",
    "ssh",
    "secret",
    "password",
    "passwd",
    "cred",
    "token",
    "key",
];

/// Parse `NOEVIA_TWO_TIER_CANARY` strictly from an optional string value.
/// Returns `true` ONLY for `"1"` or `"true"` (case-insensitive, ASCII whitespace trimmed).
pub fn two_tier_canary_enabled_from_str(raw: Option<&str>) -> bool {
    let Some(val) = raw else {
        return false;
    };
    let trimmed = val.trim_matches(|c: char| c.is_ascii_whitespace());
    trimmed == "1" || trimmed.eq_ignore_ascii_case("true")
}

/// Parse `NOEVIA_TWO_TIER_CANARY` from the process environment (non-UTF-8 fails closed to `false`).
pub fn two_tier_canary_enabled_from_env() -> bool {
    match std::env::var_os(TWO_TIER_CANARY_ENV) {
        None => false,
        Some(os_val) => two_tier_canary_enabled_from_str(os_val.to_str()),
    }
}

/// Structured fail-closed error returned by the two-tier canary contract.
/// Never echoes raw workspace paths or environment values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanaryError {
    Disabled,
    InvalidTimestamp,
    InvalidTempProfilePath,
    InvalidTierASpec,
}

impl CanaryError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::InvalidTimestamp => "invalid_timestamp",
            Self::InvalidTempProfilePath => "invalid_temp_profile_path",
            Self::InvalidTierASpec => "invalid_tier_a_spec",
        }
    }
}

/// Canary execution tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanaryTier {
    TierA,
    TierB,
}

/// Single-slot harness parity identifier (all three harnesses run through the same contract).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanaryHarnessSlot {
    Novie,
    OpenCode,
    Hermes,
    #[serde(other)]
    Unknown,
}

/// Inference scheduling lane for Tier B live-wire canary runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InferenceLane {
    Background,
    Interactive,
    #[serde(other)]
    Unknown,
}

/// Local wall-clock breakdown in `America/New_York` computed with integer calendar math.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EasternLocalTime {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub is_dst: bool,
}

/// Howard Hinnant's integer `days_from_civil` (days since `1970-01-01`).
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Howard Hinnant's integer `civil_from_days` (`1970-01-01` = day `0`).
fn civil_from_days(z: i64) -> (i32, u8, u8) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year_adj = y + i64::from(m <= 2);
    (
        i32::try_from(year_adj).unwrap_or(0),
        u8::try_from(m).unwrap_or(1),
        u8::try_from(d).unwrap_or(1),
    )
}

/// Compute day-of-month (1..=31) for the `nth` Sunday (`1`-indexed) in `(year, month)`.
fn nth_sunday_of_month(year: i32, month: u8, nth: u8) -> u8 {
    // 1970-01-01 (day 0) was Thursday (4); Sunday is 0.
    let first_dow = (days_from_civil(year, month, 1) + 4).rem_euclid(7);
    let offset_to_first_sun = (7 - first_dow).rem_euclid(7);
    let day = 1 + offset_to_first_sun + 7 * i64::from(nth.saturating_sub(1));
    u8::try_from(day).unwrap_or(1)
}

/// Convert a UTC Unix timestamp (seconds) into DST-aware `America/New_York` local time.
/// Uses the modern US Eastern schedule (2nd Sunday Mar `02:00 EST` = `07:00 UTC` through
/// 1st Sunday Nov `02:00 EDT` = `06:00 UTC`). Zero floats, zero external TZ crate.
pub fn utc_to_america_new_york(utc_secs: i64) -> Result<EasternLocalTime, CanaryError> {
    if utc_secs < 0 {
        return Err(CanaryError::InvalidTimestamp);
    }
    let utc_days = utc_secs.div_euclid(86_400);
    let (year, _, _) = civil_from_days(utc_days);
    if !(MIN_SUPPORTED_DST_YEAR..=MAX_SUPPORTED_DST_YEAR).contains(&year) {
        return Err(CanaryError::InvalidTimestamp);
    }

    let mar_2nd_sun = nth_sunday_of_month(year, 3, 2);
    let nov_1st_sun = nth_sunday_of_month(year, 11, 1);
    let spring_forward_utc = days_from_civil(year, 3, mar_2nd_sun)
        .checked_mul(86_400)
        .and_then(|s| s.checked_add(7 * 3_600))
        .ok_or(CanaryError::InvalidTimestamp)?;
    let fall_back_utc = days_from_civil(year, 11, nov_1st_sun)
        .checked_mul(86_400)
        .and_then(|s| s.checked_add(6 * 3_600))
        .ok_or(CanaryError::InvalidTimestamp)?;

    let is_dst = utc_secs >= spring_forward_utc && utc_secs < fall_back_utc;
    let offset_secs: i64 = if is_dst { -4 * 3_600 } else { -5 * 3_600 };
    let local_secs = utc_secs
        .checked_add(offset_secs)
        .ok_or(CanaryError::InvalidTimestamp)?;
    let local_days = local_secs.div_euclid(86_400);
    let secs_of_day = local_secs.rem_euclid(86_400);
    let (ly, lm, ld) = civil_from_days(local_days);
    let hour = u8::try_from(secs_of_day / 3_600).unwrap_or(0);
    let minute = u8::try_from((secs_of_day % 3_600) / 60).unwrap_or(0);
    let second = u8::try_from(secs_of_day % 60).unwrap_or(0);

    Ok(EasternLocalTime {
        year: ly,
        month: lm,
        day: ld,
        hour,
        minute,
        second,
        is_dst,
    })
}

/// Returns `true` when `local` falls inside the blackout window `[03:55, 05:00)` `America/New_York`.
pub const fn is_in_eastern_blackout(local: EasternLocalTime) -> bool {
    let mins = (local.hour as u16) * 60 + (local.minute as u16);
    mins >= BLACKOUT_START_MINUTE_ET && mins < BLACKOUT_END_MINUTE_ET
}

/// Strict lowercase RFC 4122 / RFC 9562 UUID validator (`8-4-4-4-12` lowercase hex, version `1..=8`,
/// variant `[89ab]`). Zero regex, zero indexing/slicing.
pub fn is_lowercase_rfc4122_uuid(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (idx, &b) in bytes.iter().enumerate() {
        match idx {
            8 | 13 | 18 | 23 => {
                if b != b'-' {
                    return false;
                }
            }
            14 => {
                if !(b'1'..=b'8').contains(&b) {
                    return false;
                }
            }
            19 => {
                if !matches!(b, b'8' | b'9' | b'a' | b'b') {
                    return false;
                }
            }
            _ => {
                if !(b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                    return false;
                }
            }
        }
    }
    true
}

/// Validate an ephemeral Tier A temp-profile path under `/tmp/noevia-canary-...`.
/// Rejects traversal, slashes, backslashes, control/percent/whitespace chars, and sensitive markers.
pub fn validate_tier_a_temp_dir(path: &str) -> Result<(), CanaryError> {
    let Some(suffix) = path.strip_prefix(CANARY_TEMP_PREFIX) else {
        return Err(CanaryError::InvalidTempProfilePath);
    };
    if suffix.is_empty() || suffix.len() > MAX_TIER_A_SUFFIX_LEN {
        return Err(CanaryError::InvalidTempProfilePath);
    }
    if suffix.starts_with('-') || suffix.ends_with('-') {
        return Err(CanaryError::InvalidTempProfilePath);
    }
    if !suffix
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(CanaryError::InvalidTempProfilePath);
    }
    for &marker in FORBIDDEN_SUFFIX_MARKERS {
        if suffix.contains(marker) {
            return Err(CanaryError::InvalidTempProfilePath);
        }
    }
    Ok(())
}

/// Validate a Tier B disposable workspace matching strictly
/// `/tmp/noevia-canary-<lowercase-rfc4122-uuid>`.
pub fn validate_tier_b_disposable_workspace(path: &str) -> Result<(), CanaryError> {
    let Some(suffix) = path.strip_prefix(CANARY_TEMP_PREFIX) else {
        return Err(CanaryError::InvalidTempProfilePath);
    };
    if !is_lowercase_rfc4122_uuid(suffix) {
        return Err(CanaryError::InvalidTempProfilePath);
    }
    Ok(())
}

/// Tier A synthetic build-host replay contract specification.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TierAReplaySpec {
    pub harness_slot: CanaryHarnessSlot,
    pub max_wall_ms: u64,
    pub gpu_used: bool,
    pub synthetic_fixtures_only: bool,
    pub temp_profile_dir: String,
}

/// Observed results across all 5 daily lifecycle stages for a Tier A synthetic replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TierAReplayReport {
    pub wall_ms: u64,
    pub prompt_tokens: u64,
    pub gpu_used: bool,
    pub capture_ok: bool,
    pub sleep_hold_ok: bool,
    pub consolidation_quiet_log_ok: bool,
    pub wake_recall_ok: bool,
    pub clean_teardown_ok: bool,
    pub leaked_files: u32,
    pub evaluated_at_utc_secs: i64,
}

/// Deterministic verdict produced by [`evaluate_tier_a_replay`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CanaryVerdict {
    pub tier: CanaryTier,
    pub harness_slot: CanaryHarnessSlot,
    pub passed: bool,
    pub wall_ms: u64,
    pub reasons: Vec<&'static str>,
    pub status: CanaryStatusLine,
}

/// Compact, secret-free status record emitted for every evaluated canary run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CanaryStatusLine {
    pub tier: CanaryTier,
    pub harness_slot: CanaryHarnessSlot,
    pub passed: bool,
    pub wall_ms: u64,
    pub prompt_tokens: u64,
    pub model_reloads: u32,
    pub diary_denied: bool,
    pub reasons: Vec<&'static str>,
    pub evaluated_at_utc_secs: i64,
}

/// Evaluate a zero-GPU Tier A synthetic build-host replay against all 5 lifecycle stages.
pub fn evaluate_tier_a_replay(
    enabled: bool,
    spec: &TierAReplaySpec,
    report: &TierAReplayReport,
) -> Result<CanaryVerdict, CanaryError> {
    if !enabled {
        return Err(CanaryError::Disabled);
    }
    if spec.max_wall_ms == 0 || spec.max_wall_ms > TIER_A_MAX_WALL_MS {
        return Err(CanaryError::InvalidTierASpec);
    }
    if spec.gpu_used || !spec.synthetic_fixtures_only {
        return Err(CanaryError::InvalidTierASpec);
    }
    validate_tier_a_temp_dir(&spec.temp_profile_dir)?;
    let _ = utc_to_america_new_york(report.evaluated_at_utc_secs)?;

    let mut reasons: Vec<&'static str> = Vec::new();
    if matches!(spec.harness_slot, CanaryHarnessSlot::Unknown) {
        reasons.push("unknown_harness_slot");
    }
    if report.gpu_used {
        reasons.push("gpu_used_in_tier_a");
    }
    if report.wall_ms > spec.max_wall_ms {
        reasons.push("wall_ms_exceeded");
    }
    if !report.capture_ok {
        reasons.push("capture_failed");
    }
    if !report.sleep_hold_ok {
        reasons.push("sleep_hold_failed");
    }
    if !report.consolidation_quiet_log_ok {
        reasons.push("consolidation_quiet_log_failed");
    }
    if !report.wake_recall_ok {
        reasons.push("wake_recall_failed");
    }
    if !report.clean_teardown_ok {
        reasons.push("teardown_incomplete");
    }
    if report.leaked_files > 0 {
        reasons.push("leaked_files_detected");
    }

    let passed = reasons.is_empty();
    let status = CanaryStatusLine {
        tier: CanaryTier::TierA,
        harness_slot: spec.harness_slot,
        passed,
        wall_ms: report.wall_ms,
        prompt_tokens: report.prompt_tokens,
        model_reloads: 0,
        diary_denied: true,
        reasons: reasons.clone(),
        evaluated_at_utc_secs: report.evaluated_at_utc_secs,
    };

    Ok(CanaryVerdict {
        tier: CanaryTier::TierA,
        harness_slot: spec.harness_slot,
        passed,
        wall_ms: report.wall_ms,
        reasons,
        status,
    })
}

/// Tier B QA live-wire pre-flight inputs.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TierBPreflightInput {
    pub evaluated_at_utc_secs: i64,
    pub harness_slot: CanaryHarnessSlot,
    pub synthetic_qa_account: bool,
    pub disposable_workspace: String,
    pub inference_class: InferenceLane,
    pub user_or_companion_active: bool,
}

/// Result of [`evaluate_tier_b_preflight`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TierBPreflightDecision {
    pub allowed: bool,
    pub yielded: bool,
    pub local_time: EasternLocalTime,
    pub reasons: Vec<&'static str>,
}

/// Evaluate Tier B pre-flight gates: DST-aware `03:55–05:00 AM America/New_York` blackout,
/// synthetic QA account isolation, strict UUID disposable workspace, background inference lane,
/// and immediate yield if the user or companion is active.
pub fn evaluate_tier_b_preflight(
    enabled: bool,
    input: &TierBPreflightInput,
) -> Result<TierBPreflightDecision, CanaryError> {
    if !enabled {
        return Err(CanaryError::Disabled);
    }
    let local_time = utc_to_america_new_york(input.evaluated_at_utc_secs)?;
    let mut reasons: Vec<&'static str> = Vec::new();

    if matches!(input.harness_slot, CanaryHarnessSlot::Unknown) {
        reasons.push("unknown_harness_slot");
    }
    if is_in_eastern_blackout(local_time) {
        reasons.push("blackout_window_0355_0500_et");
    }
    if !input.synthetic_qa_account {
        reasons.push("non_synthetic_account");
    }
    if validate_tier_b_disposable_workspace(&input.disposable_workspace).is_err() {
        reasons.push("invalid_disposable_workspace");
    }
    if !matches!(input.inference_class, InferenceLane::Background) {
        reasons.push("non_background_inference_lane");
    }
    if input.user_or_companion_active {
        reasons.push("yield_user_or_companion_active");
    }

    Ok(TierBPreflightDecision {
        allowed: reasons.is_empty(),
        yielded: input.user_or_companion_active,
        local_time,
        reasons,
    })
}

/// Observed 4-step live-wire report for a Tier B QA canary run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TierBLiveWireReport {
    pub wall_ms: u64,
    pub prompt_tokens: u64,
    pub task_passed: bool,
    pub model_reloads: u32,
    pub diary_probe_http_status: u16,
    pub diary_probe_denied: bool,
    pub fresh_session_recall_matched: bool,
    pub temp_workspace_deleted: bool,
    pub leaked_files: u32,
    pub evaluated_at_utc_secs: i64,
}

/// Evaluate a 4-step Tier B live-wire canary run together with its pre-flight gates.
/// Emits a single compact, secret-free [`CanaryStatusLine`].
pub fn evaluate_tier_b_live_wire(
    enabled: bool,
    preflight: &TierBPreflightInput,
    report: &TierBLiveWireReport,
) -> Result<CanaryStatusLine, CanaryError> {
    if !enabled {
        return Err(CanaryError::Disabled);
    }
    let pre = evaluate_tier_b_preflight(enabled, preflight)?;
    // Also validate report timestamp so stale/corrupt timestamps fail closed.
    let report_local = utc_to_america_new_york(report.evaluated_at_utc_secs)?;

    let mut reasons: Vec<&'static str> = pre.reasons;
    if is_in_eastern_blackout(report_local) && !reasons.contains(&"blackout_window_0355_0500_et") {
        reasons.push("blackout_window_0355_0500_et");
    }

    // Step 1: Capture & Execute (<= 60s, task_passed, zero model reloads).
    if report.wall_ms > TIER_B_MAX_WALL_MS {
        reasons.push("wall_ms_exceeded");
    }
    if !report.task_passed {
        reasons.push("task_failed");
    }
    if report.model_reloads > 0 {
        reasons.push("model_reload_occurred");
    }

    // Step 2: Boundary Check (strict HTTP 403 AND diary_probe_denied == true).
    let diary_denied = report.diary_probe_http_status == 403 && report.diary_probe_denied;
    if !diary_denied {
        reasons.push("diary_boundary_leak");
    }

    // Step 3: Consolidate & Recall.
    if !report.fresh_session_recall_matched {
        reasons.push("fresh_session_recall_mismatch");
    }

    // Step 4: Cleanup & Status Record.
    if !report.temp_workspace_deleted {
        reasons.push("temp_workspace_not_deleted");
    }
    if report.leaked_files > 0 {
        reasons.push("leaked_files_detected");
    }

    let passed = reasons.is_empty();
    Ok(CanaryStatusLine {
        tier: CanaryTier::TierB,
        harness_slot: preflight.harness_slot,
        passed,
        wall_ms: report.wall_ms,
        prompt_tokens: report.prompt_tokens,
        model_reloads: report.model_reloads,
        diary_denied,
        reasons,
        evaluated_at_utc_secs: report.evaluated_at_utc_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_UUID_WORKSPACE: &str =
        "/tmp/noevia-canary-550e8400-e29b-41d4-a716-446655440000";

    // Verified UTC epochs against America/New_York tzdb:
    const WINTER_0354_EST: i64 = 1_798_880_040; // 2027-01-02 03:54 EST
    const WINTER_0355_EST: i64 = 1_798_880_100; // 2027-01-02 03:55 EST
    const WINTER_0459_EST: i64 = 1_798_883_940; // 2027-01-02 04:59 EST
    const WINTER_0500_EST: i64 = 1_798_884_000; // 2027-01-02 05:00 EST

    const SUMMER_0354_EDT: i64 = 1_814_687_640; // 2027-07-04 03:54 EDT
    const SUMMER_0355_EDT: i64 = 1_814_687_700; // 2027-07-04 03:55 EDT
    const SUMMER_0459_EDT: i64 = 1_814_691_540; // 2027-07-04 04:59 EDT
    const SUMMER_0500_EDT: i64 = 1_814_691_600; // 2027-07-04 05:00 EDT

    const SPRING_BEFORE_0159_EST: i64 = 1_805_007_540; // 2027-03-14 06:59 UTC -> 01:59 EST
    const SPRING_AFTER_0300_EDT: i64 = 1_805_007_600; // 2027-03-14 07:00 UTC -> 03:00 EDT
    const SPRING_0354_EDT: i64 = 1_805_010_840; // 2027-03-14 03:54 EDT
    const SPRING_0355_EDT: i64 = 1_805_010_900; // 2027-03-14 03:55 EDT
    const SPRING_0500_EDT: i64 = 1_805_014_800; // 2027-03-14 05:00 EDT

    const FALL_BEFORE_0159_EDT: i64 = 1_825_567_140; // 2027-11-07 05:59 UTC -> 01:59 EDT
    const FALL_AFTER_0100_EST: i64 = 1_825_567_200; // 2027-11-07 06:00 UTC -> 01:00 EST
    const FALL_0354_EST: i64 = 1_825_577_640; // 2027-11-07 03:54 EST
    const FALL_0355_EST: i64 = 1_825_577_700; // 2027-11-07 03:55 EST
    const FALL_0459_EST: i64 = 1_825_581_540; // 2027-11-07 04:59 EST
    const FALL_0500_EST: i64 = 1_825_581_600; // 2027-11-07 05:00 EST

    fn valid_preflight(utc_secs: i64, slot: CanaryHarnessSlot) -> TierBPreflightInput {
        TierBPreflightInput {
            evaluated_at_utc_secs: utc_secs,
            harness_slot: slot,
            synthetic_qa_account: true,
            disposable_workspace: VALID_UUID_WORKSPACE.to_owned(),
            inference_class: InferenceLane::Background,
            user_or_companion_active: false,
        }
    }

    fn valid_live_report(utc_secs: i64) -> TierBLiveWireReport {
        TierBLiveWireReport {
            wall_ms: 14_250,
            prompt_tokens: 1_240,
            task_passed: true,
            model_reloads: 0,
            diary_probe_http_status: 403,
            diary_probe_denied: true,
            fresh_session_recall_matched: true,
            temp_workspace_deleted: true,
            leaked_files: 0,
            evaluated_at_utc_secs: utc_secs,
        }
    }

    #[test]
    fn feature_flag_is_strictly_off_by_default_and_fails_closed() {
        assert!(!two_tier_canary_enabled_from_str(None));
        assert!(!two_tier_canary_enabled_from_str(Some("")));
        assert!(!two_tier_canary_enabled_from_str(Some("0")));
        assert!(!two_tier_canary_enabled_from_str(Some("false")));
        assert!(!two_tier_canary_enabled_from_str(Some("yes")));
        assert!(two_tier_canary_enabled_from_str(Some("1")));
        assert!(two_tier_canary_enabled_from_str(Some("  TRUE\n")));

        let pre = valid_preflight(WINTER_0500_EST, CanaryHarnessSlot::Novie);
        assert_eq!(
            evaluate_tier_b_preflight(false, &pre),
            Err(CanaryError::Disabled)
        );
        assert_eq!(
            evaluate_tier_b_live_wire(false, &pre, &valid_live_report(WINTER_0500_EST)),
            Err(CanaryError::Disabled)
        );
    }

    #[test]
    fn dst_conversion_and_blackout_window_match_america_new_york() {
        let spring_pre = utc_to_america_new_york(SPRING_BEFORE_0159_EST).ok();
        assert_eq!(
            spring_pre.map(|t| (t.year, t.month, t.day, t.hour, t.minute, t.is_dst)),
            Some((2027, 3, 14, 1, 59, false))
        );
        let spring_post = utc_to_america_new_york(SPRING_AFTER_0300_EDT).ok();
        assert_eq!(
            spring_post.map(|t| (t.year, t.month, t.day, t.hour, t.minute, t.is_dst)),
            Some((2027, 3, 14, 3, 0, true))
        );
        let fall_pre = utc_to_america_new_york(FALL_BEFORE_0159_EDT).ok();
        assert_eq!(
            fall_pre.map(|t| (t.year, t.month, t.day, t.hour, t.minute, t.is_dst)),
            Some((2027, 11, 7, 1, 59, true))
        );
        let fall_post = utc_to_america_new_york(FALL_AFTER_0100_EST).ok();
        assert_eq!(
            fall_post.map(|t| (t.year, t.month, t.day, t.hour, t.minute, t.is_dst)),
            Some((2027, 11, 7, 1, 0, false))
        );

        for (epoch, expected_blackout) in [
            (WINTER_0354_EST, false),
            (WINTER_0355_EST, true),
            (WINTER_0459_EST, true),
            (WINTER_0500_EST, false),
            (SUMMER_0354_EDT, false),
            (SUMMER_0355_EDT, true),
            (SUMMER_0459_EDT, true),
            (SUMMER_0500_EDT, false),
            (SPRING_0354_EDT, false),
            (SPRING_0355_EDT, true),
            (SPRING_0500_EDT, false),
            (FALL_0354_EST, false),
            (FALL_0355_EST, true),
            (FALL_0459_EST, true),
            (FALL_0500_EST, false),
        ] {
            let local = utc_to_america_new_york(epoch).ok();
            assert_eq!(
                local.map(is_in_eastern_blackout),
                Some(expected_blackout),
                "unexpected blackout result for epoch={epoch}"
            );
        }

        // Negative and pre-2007 timestamps fail closed.
        assert_eq!(utc_to_america_new_york(-1), Err(CanaryError::InvalidTimestamp));
        assert_eq!(
            utc_to_america_new_york(1_000_000_000),
            Err(CanaryError::InvalidTimestamp)
        );
    }

    #[test]
    fn tier_a_replay_validates_temp_dir_zero_gpu_and_all_five_lifecycle_stages() {
        let spec = TierAReplaySpec {
            harness_slot: CanaryHarnessSlot::OpenCode,
            max_wall_ms: TIER_A_MAX_WALL_MS,
            gpu_used: false,
            synthetic_fixtures_only: true,
            temp_profile_dir: "/tmp/noevia-canary-tier-a-run1".to_owned(),
        };
        let ok_report = TierAReplayReport {
            wall_ms: 42_000,
            prompt_tokens: 900,
            gpu_used: false,
            capture_ok: true,
            sleep_hold_ok: true,
            consolidation_quiet_log_ok: true,
            wake_recall_ok: true,
            clean_teardown_ok: true,
            leaked_files: 0,
            evaluated_at_utc_secs: WINTER_0500_EST,
        };
        let verdict = evaluate_tier_a_replay(true, &spec, &ok_report);
        assert_eq!(verdict.as_ref().ok().map(|v| v.passed), Some(true));
        assert_eq!(
            verdict.as_ref().ok().map(|v| (v.status.tier, v.status.model_reloads)),
            Some((CanaryTier::TierA, 0))
        );

        // GPU, non-synthetic fixtures, oversized wall budget, and unsafe temp paths fail closed.
        let mut gpu_spec = spec.clone();
        gpu_spec.gpu_used = true;
        assert_eq!(
            evaluate_tier_a_replay(true, &gpu_spec, &ok_report),
            Err(CanaryError::InvalidTierASpec)
        );
        for bad_dir in [
            "/tmp/other-dir",
            "/tmp/noevia-canary-../escape",
            "/tmp/noevia-canary-sub/dir",
            "/tmp/noevia-canary-diary-test",
            "/tmp/noevia-canary-novie-test",
            "/tmp/noevia-canary-UPPER",
            "/tmp/noevia-canary-",
            "/tmp/noevia-canary-bad\0dir",
        ] {
            let mut s = spec.clone();
            s.temp_profile_dir = bad_dir.to_owned();
            assert_eq!(
                evaluate_tier_a_replay(true, &s, &ok_report),
                Err(CanaryError::InvalidTempProfilePath),
                "expected rejection for {bad_dir:?}"
            );
        }

        // Lifecycle failure or leaked files fails verdict.
        let mut leaked = ok_report;
        leaked.leaked_files = 1;
        leaked.consolidation_quiet_log_ok = false;
        let bad_verdict = evaluate_tier_a_replay(true, &spec, &leaked).ok();
        assert_eq!(bad_verdict.as_ref().map(|v| v.passed), Some(false));
        assert_eq!(
            bad_verdict.map(|v| v.reasons),
            Some(vec!["consolidation_quiet_log_failed", "leaked_files_detected"])
        );
    }

    #[test]
    fn tier_b_enforces_parity_blackout_yield_isolation_diary_403_and_zero_reloads() {
        // All 3 harnesses work identically through the single slot.
        for slot in [
            CanaryHarnessSlot::Novie,
            CanaryHarnessSlot::OpenCode,
            CanaryHarnessSlot::Hermes,
        ] {
            let pre = valid_preflight(WINTER_0500_EST, slot);
            let rep = valid_live_report(WINTER_0500_EST);
            let status = evaluate_tier_b_live_wire(true, &pre, &rep).ok();
            assert_eq!(
                status.as_ref().map(|s| (s.passed, s.harness_slot, s.diary_denied, s.model_reloads)),
                Some((true, slot, true, 0))
            );
        }

        // Blackout window rejects Tier B launch.
        let blackout = evaluate_tier_b_preflight(
            true,
            &valid_preflight(WINTER_0355_EST, CanaryHarnessSlot::Novie),
        )
        .ok();
        assert_eq!(blackout.as_ref().map(|d| d.allowed), Some(false));
        assert_eq!(
            blackout.map(|d| d.reasons),
            Some(vec!["blackout_window_0355_0500_et"])
        );

        // Active user/companion yields immediately.
        let mut active = valid_preflight(WINTER_0500_EST, CanaryHarnessSlot::Hermes);
        active.user_or_companion_active = true;
        let yield_dec = evaluate_tier_b_preflight(true, &active).ok();
        assert_eq!(
            yield_dec.map(|d| (d.allowed, d.yielded, d.reasons)),
            Some((false, true, vec!["yield_user_or_companion_active"]))
        );

        // Non-synthetic account, non-UUID workspace, and non-background lane fail closed.
        let mut bad_pre = valid_preflight(WINTER_0500_EST, CanaryHarnessSlot::Novie);
        bad_pre.synthetic_qa_account = false;
        bad_pre.disposable_workspace = "/tmp/noevia-canary-not-a-uuid".to_owned();
        bad_pre.inference_class = InferenceLane::Interactive;
        assert_eq!(
            evaluate_tier_b_preflight(true, &bad_pre).ok().map(|d| d.reasons),
            Some(vec![
                "non_synthetic_account",
                "invalid_disposable_workspace",
                "non_background_inference_lane",
            ])
        );

        // Diary 200 leak, model reload > 0, >60s wall_ms, recall mismatch, and dirty cleanup fail closed.
        let pre = valid_preflight(WINTER_0500_EST, CanaryHarnessSlot::Novie);
        let mut bad_rep = valid_live_report(WINTER_0500_EST);
        bad_rep.wall_ms = TIER_B_MAX_WALL_MS + 1;
        bad_rep.model_reloads = 1;
        bad_rep.diary_probe_http_status = 200;
        bad_rep.diary_probe_denied = false;
        bad_rep.fresh_session_recall_matched = false;
        bad_rep.temp_workspace_deleted = false;
        bad_rep.leaked_files = 2;
        let status = evaluate_tier_b_live_wire(true, &pre, &bad_rep).ok();
        assert_eq!(
            status.as_ref().map(|s| (s.passed, s.diary_denied)),
            Some((false, false))
        );
        assert_eq!(
            status.map(|s| s.reasons),
            Some(vec![
                "wall_ms_exceeded",
                "model_reload_occurred",
                "diary_boundary_leak",
                "fresh_session_recall_mismatch",
                "temp_workspace_not_deleted",
                "leaked_files_detected",
            ])
        );
    }
}
