//! Counts-only telemetry, non-silent fallback/timeout alerting, measured-p95 S1 deadline,
//! and feedback-driven route-table tuning proposals (v2.1 §9.1, §9.2, §9.8).
//!
//! HARD PRIVACY INVARIANT: This module stores ONLY enum keys, integer counts, and latency
//! histograms — NEVER raw turn text, prompts, responses, or Diary content.

use crate::types::{Category, ReasonCode, Rung, ThinkingEffort, Tier};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// Rolling window size for fallback-rate alerting (v2.1 §9.1: 50 turns).
pub const FALLBACK_WINDOW_TURNS: usize = 50;
/// Alert threshold for rolling fallback rate (v2.1 §9.1: > 3%).
pub const FALLBACK_ALERT_THRESHOLD: f64 = 0.03;
/// Alert threshold for rolling S1 timeout rate (v2.1 §9.2: > 2%).
pub const S1_TIMEOUT_ALERT_THRESHOLD: f64 = 0.02;
/// Minimum and maximum clamped S1 deadline in milliseconds (v2.1 §9.2).
pub const S1_DEADLINE_MIN_MS: u32 = 150;
pub const S1_DEADLINE_MAX_MS: u32 = 500;
/// Default S1 deadline before enough latency samples accumulate.
pub const S1_DEADLINE_DEFAULT_MS: u32 = 250;

/// Key for a counted fallback transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FallbackKey {
    pub from_rung: Rung,
    pub to_rung: Rung,
    pub reason_code: ReasonCode,
}

impl FallbackKey {
    /// Deterministic string key so `RouterMetrics` serializes cleanly to JSON.
    #[must_use]
    pub fn to_metric_key(self) -> String {
        format!(
            "{:?}->{:?}:{:?}",
            self.from_rung, self.to_rung, self.reason_code
        )
    }
}

/// Key for counts-only user feedback per `(category, tier, effort)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FeedbackBucketKey {
    pub category: Category,
    pub tier: Tier,
    pub effort: ThinkingEffort,
}

impl FeedbackBucketKey {
    /// Deterministic string key so `RouterMetrics` serializes cleanly to JSON.
    #[must_use]
    pub fn to_metric_key(self) -> String {
        format!(
            "{}:{:?}:{:?}",
            self.category.as_str(),
            self.tier,
            self.effort
        )
    }
}

/// Counts-only feedback counters (v2.1 §9.8: never turn text).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FeedbackCounts {
    pub turns_total: u64,
    pub regenerate_total: u64,
    pub try_smarter_total: u64,
    pub thumbs_up_total: u64,
    pub thumbs_down_total: u64,
}

/// Type of user feedback signal (enum only, zero text).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackEvent {
    Regenerate,
    TrySmarter,
    ThumbsUp,
    ThumbsDown,
}

/// Offline/admin-approved route-table adjustment proposal generated from feedback counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TuningAction {
    ProposePromote,
    FlagCostTest,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TuningProposal {
    pub key: FeedbackBucketKey,
    pub action: TuningAction,
    pub sample_size: u64,
    pub try_smarter_rate: f64,
    pub regenerate_rate: f64,
}

/// Snapshot of active telemetry alerts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RouterAlerts {
    pub fallback_rate: f64,
    pub fallback_alert_active: bool,
    pub s1_timeout_rate: f64,
    pub s1_timeout_alert_active: bool,
    pub s1_rolling_p95_ms: u32,
    pub s1_recommended_deadline_ms: u32,
}

/// Counts-only telemetry record emitted after each routing decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnTelemetryRecord {
    pub category: Category,
    pub rung: Rung,
    pub reason: ReasonCode,
    pub fallback_from: Option<Rung>,
    pub s1_attempted: bool,
    pub s1_latency_ms: Option<u32>,
    pub s1_timed_out: bool,
    pub swap_avoided: bool,
}

/// Trait for consuming counts-only router telemetry.
pub trait TelemetrySink {
    fn record_turn(&mut self, record: TurnTelemetryRecord);
    fn current_s1_deadline_ms(&self) -> u32;
}

/// In-memory counts-only metrics store implementing `TelemetrySink`.
///
/// Uses string map keys so `serde_json::to_string` ALWAYS succeeds even when maps are populated.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RouterMetrics {
    pub turns_total: u64,
    pub swap_avoided_total: u64,
    pub category_counts: BTreeMap<Category, u64>,
    pub rung_counts: BTreeMap<Rung, u64>,
    pub reason_counts: BTreeMap<ReasonCode, u64>,
    pub fallback_transitions: BTreeMap<String, u64>,
    pub feedback: BTreeMap<String, FeedbackBucketRecord>,
    recent_fallbacks: VecDeque<bool>,
    recent_s1_timeouts: VecDeque<bool>,
    recent_s1_latencies_ms: VecDeque<u32>,
}

/// Stored feedback entry pairing the typed key with its counts-only counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedbackBucketRecord {
    pub key: FeedbackBucketKey,
    pub counts: FeedbackCounts,
}

impl RouterMetrics {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a counts-only user feedback event for `(category, tier, effort)`.
    pub fn record_feedback(&mut self, key: FeedbackBucketKey, event: FeedbackEvent) {
        let entry = self
            .feedback
            .entry(key.to_metric_key())
            .or_insert(FeedbackBucketRecord {
                key,
                counts: FeedbackCounts::default(),
            });
        match event {
            FeedbackEvent::Regenerate => {
                entry.counts.regenerate_total = entry.counts.regenerate_total.saturating_add(1);
            }
            FeedbackEvent::TrySmarter => {
                entry.counts.try_smarter_total = entry.counts.try_smarter_total.saturating_add(1);
            }
            FeedbackEvent::ThumbsUp => {
                entry.counts.thumbs_up_total = entry.counts.thumbs_up_total.saturating_add(1);
            }
            FeedbackEvent::ThumbsDown => {
                entry.counts.thumbs_down_total = entry.counts.thumbs_down_total.saturating_add(1);
            }
        }
    }

    /// Increment the denominator `turns_total` for a feedback bucket when a turn completes.
    pub fn record_bucket_turn(&mut self, key: FeedbackBucketKey) {
        let entry = self
            .feedback
            .entry(key.to_metric_key())
            .or_insert(FeedbackBucketRecord {
                key,
                counts: FeedbackCounts::default(),
            });
        entry.counts.turns_total = entry.counts.turns_total.saturating_add(1);
    }

    /// Compute rolling p95 of S1 classifier latencies (ms).
    #[must_use]
    pub fn s1_rolling_p95_ms(&self) -> u32 {
        if self.recent_s1_latencies_ms.is_empty() {
            return 0;
        }
        let mut sorted: Vec<u32> = self.recent_s1_latencies_ms.iter().copied().collect();
        sorted.sort_unstable();
        let len = sorted.len();
        let idx = ((len.saturating_mul(95)).saturating_add(99) / 100).saturating_sub(1);
        sorted.get(idx).copied().unwrap_or(0)
    }

    /// Compute measured-p95 S1 deadline per v2.1 §9.2: `clamp(2.5 * p95, 150, 500)`.
    #[must_use]
    pub fn compute_s1_deadline_ms(&self) -> u32 {
        if self.recent_s1_latencies_ms.len() < 5 {
            return S1_DEADLINE_DEFAULT_MS;
        }
        let p95 = self.s1_rolling_p95_ms();
        let scaled = (f64::from(p95) * 2.5).round();
        let bounded = scaled.clamp(f64::from(S1_DEADLINE_MIN_MS), f64::from(S1_DEADLINE_MAX_MS));
        // bounded is guaranteed within [150.0, 500.0]
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            bounded as u32
        }
    }

    /// Evaluate current fallback-rate (> 3%) and S1-timeout-rate (> 2%) alert status.
    #[must_use]
    pub fn alerts(&self) -> RouterAlerts {
        let fallback_rate = window_rate(&self.recent_fallbacks);
        let s1_timeout_rate = window_rate(&self.recent_s1_timeouts);
        let p95 = self.s1_rolling_p95_ms();
        RouterAlerts {
            fallback_rate,
            fallback_alert_active: self.recent_fallbacks.len() >= 10
                && fallback_rate > FALLBACK_ALERT_THRESHOLD,
            s1_timeout_rate,
            s1_timeout_alert_active: self.recent_s1_timeouts.len() >= 10
                && s1_timeout_rate > S1_TIMEOUT_ALERT_THRESHOLD,
            s1_rolling_p95_ms: p95,
            s1_recommended_deadline_ms: self.compute_s1_deadline_ms(),
        }
    }

    /// Generate offline/admin-approved tuning proposals per v2.1 §9.8.
    #[must_use]
    pub fn tuning_proposals(&self) -> Vec<TuningProposal> {
        let mut out = Vec::new();
        for rec in self.feedback.values() {
            let key = rec.key;
            let counts = rec.counts;
            if counts.turns_total == 0 {
                continue;
            }
            let n = counts.turns_total;
            #[allow(clippy::cast_precision_loss)]
            let denom = n as f64;
            #[allow(clippy::cast_precision_loss)]
            let try_smarter_rate = (counts.try_smarter_total as f64) / denom;
            #[allow(clippy::cast_precision_loss)]
            let regenerate_rate = (counts.regenerate_total as f64) / denom;
            #[allow(clippy::cast_precision_loss)]
            let thumbs_down_rate = (counts.thumbs_down_total as f64) / denom;

            if n >= 20 && (try_smarter_rate > 0.15 || regenerate_rate > 0.20) {
                out.push(TuningProposal {
                    key,
                    action: TuningAction::ProposePromote,
                    sample_size: n,
                    try_smarter_rate,
                    regenerate_rate,
                });
            } else if n >= 50
                && key.tier.cost_rank() >= Tier::MainThinkBalanced.cost_rank()
                && try_smarter_rate < 0.02
                && thumbs_down_rate < 0.02
            {
                out.push(TuningProposal {
                    key,
                    action: TuningAction::FlagCostTest,
                    sample_size: n,
                    try_smarter_rate,
                    regenerate_rate,
                });
            }
        }
        out
    }
}

impl TelemetrySink for RouterMetrics {
    fn record_turn(&mut self, record: TurnTelemetryRecord) {
        self.turns_total = self.turns_total.saturating_add(1);
        if record.swap_avoided {
            self.swap_avoided_total = self.swap_avoided_total.saturating_add(1);
        }
        *self.category_counts.entry(record.category).or_insert(0) += 1;
        *self.rung_counts.entry(record.rung).or_insert(0) += 1;
        *self.reason_counts.entry(record.reason).or_insert(0) += 1;

        let fell_back = record.fallback_from.is_some();
        if let Some(from_rung) = record.fallback_from {
            let key = FallbackKey {
                from_rung,
                to_rung: record.rung,
                reason_code: record.reason,
            }
            .to_metric_key();
            *self.fallback_transitions.entry(key).or_insert(0) += 1;
        }
        push_bounded(&mut self.recent_fallbacks, fell_back, FALLBACK_WINDOW_TURNS);
        // Only record S1 timeout outcomes when System 1 was actually attempted (Rung 0 turns
        // like Diary-heavy traffic must never dilute or hide an S1 outage).
        if record.s1_attempted {
            push_bounded(
                &mut self.recent_s1_timeouts,
                record.s1_timed_out,
                FALLBACK_WINDOW_TURNS,
            );
        }
        if !record.s1_timed_out {
            if let Some(ms) = record.s1_latency_ms {
                push_bounded(&mut self.recent_s1_latencies_ms, ms, FALLBACK_WINDOW_TURNS);
            }
        }
    }

    fn current_s1_deadline_ms(&self) -> u32 {
        self.compute_s1_deadline_ms()
    }
}

fn push_bounded<T>(buf: &mut VecDeque<T>, item: T, max_len: usize) {
    if buf.len() >= max_len {
        let _ = buf.pop_front();
    }
    buf.push_back(item);
}

fn window_rate(buf: &VecDeque<bool>) -> f64 {
    if buf.is_empty() {
        return 0.0;
    }
    let hits = buf.iter().filter(|&&b| b).count();
    #[allow(clippy::cast_precision_loss)]
    {
        (hits as f64) / (buf.len() as f64)
    }
}
