//! Shadow-mode comparator (`v1` serves traffic, `v2` runs in parallel, counts-only telemetry).
//!
//! Hard invariants:
//! - Shadow mode NEVER alters the `v1` decision served to the user.
//! - All recorded metrics and comparison events are strictly counts, enums, and latencies —
//!   NEVER raw prompt text, response text, or Diary content.
//! - Tracks `diary_v1_cloud_gap_total` whenever `v2` locks a turn `local_only = true` while `v1`
//!   would have allowed cloud egress (hard safety signal for PR5 switch-on).

use crate::telemetry::TelemetrySink;
use crate::types::{
    Category, DevicePlane, QueueDepthProvider, Role, RouteRequest, Rung, SystemOneClassifier,
    ThinkingPolicyProvider, TurnPlan,
};
use crate::Autorouter;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// Rolling latency window size for shadow p50/p95 tracking.
pub const SHADOW_LATENCY_WINDOW: usize = 200;

/// Minimal projection of what `v1` actually served for a turn (counts/enums only, zero text).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct V1ServedDecision {
    pub role: Role,
    pub thinking_enabled: bool,
    pub tools_enabled: bool,
    pub local_only: bool,
    pub device_plane: DevicePlane,
    pub swap_triggered: bool,
    pub latency_us: u32,
}

/// Counts-only per-turn shadow comparison event (zero turn text, JSON-serializable).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShadowComparison {
    pub v1_role: Role,
    pub v2_role: Role,
    pub v2_category: Category,
    pub v2_rung: Rung,
    pub role_agreed: bool,
    pub thinking_agreed: bool,
    pub tools_agreed: bool,
    pub local_only_agreed: bool,
    /// True when `v2` locked `local_only = true` on a turn where `v1` did NOT lock `local_only`.
    pub diary_v1_cloud_gap: bool,
    /// True when `v1` triggered a swap that `v2` avoided (`swap_avoided = true`).
    pub v2_avoided_v1_swap: bool,
    /// True when `v2` would have triggered a swap that `v1` did not.
    pub v2_extra_swap: bool,
    pub v1_latency_us: u32,
    pub v2_latency_us: u32,
}

/// Aggregate counts-only shadow metrics (JSON-serializable, zero turn text).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShadowMetrics {
    pub turns_total: u64,
    pub role_agreed_total: u64,
    pub thinking_agreed_total: u64,
    pub tools_agreed_total: u64,
    pub local_only_agreed_total: u64,
    pub diary_v1_cloud_gap_total: u64,
    pub v2_avoided_v1_swap_total: u64,
    pub v2_extra_swap_total: u64,
    pub category_counts: BTreeMap<Category, u64>,
    pub rung_counts: BTreeMap<Rung, u64>,
    pub role_pair_counts: BTreeMap<String, u64>,
    v2_latencies_us: VecDeque<u32>,
}

/// Summary snapshot of shadow-mode agreement and latency gates for PR5 switch-on review.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ShadowSummary {
    pub turns_total: u64,
    pub role_agreement_pct: f64,
    pub thinking_agreement_pct: f64,
    pub tools_agreement_pct: f64,
    pub local_only_agreement_pct: f64,
    pub diary_v1_cloud_gap_total: u64,
    pub net_swaps_saved: i64,
    pub v2_latency_p50_us: u32,
    pub v2_latency_p95_us: u32,
}

impl ShadowMetrics {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one counts-only shadow comparison.
    pub fn record(&mut self, cmp: &ShadowComparison) {
        self.turns_total = self.turns_total.saturating_add(1);
        if cmp.role_agreed {
            self.role_agreed_total = self.role_agreed_total.saturating_add(1);
        }
        if cmp.thinking_agreed {
            self.thinking_agreed_total = self.thinking_agreed_total.saturating_add(1);
        }
        if cmp.tools_agreed {
            self.tools_agreed_total = self.tools_agreed_total.saturating_add(1);
        }
        if cmp.local_only_agreed {
            self.local_only_agreed_total = self.local_only_agreed_total.saturating_add(1);
        }
        if cmp.diary_v1_cloud_gap {
            self.diary_v1_cloud_gap_total = self.diary_v1_cloud_gap_total.saturating_add(1);
        }
        if cmp.v2_avoided_v1_swap {
            self.v2_avoided_v1_swap_total = self.v2_avoided_v1_swap_total.saturating_add(1);
        }
        if cmp.v2_extra_swap {
            self.v2_extra_swap_total = self.v2_extra_swap_total.saturating_add(1);
        }

        *self.category_counts.entry(cmp.v2_category).or_insert(0) += 1;
        *self.rung_counts.entry(cmp.v2_rung).or_insert(0) += 1;
        let pair_key = format!("{}->{}", cmp.v1_role.as_str(), cmp.v2_role.as_str());
        *self.role_pair_counts.entry(pair_key).or_insert(0) += 1;

        if self.v2_latencies_us.len() >= SHADOW_LATENCY_WINDOW {
            let _ = self.v2_latencies_us.pop_front();
        }
        self.v2_latencies_us.push_back(cmp.v2_latency_us);
    }

    /// Compute summary rates and p50/p95 latencies for PR5 switch-on review.
    #[must_use]
    pub fn summary(&self) -> ShadowSummary {
        let n = self.turns_total;
        let saved = i64::try_from(self.v2_avoided_v1_swap_total).unwrap_or(i64::MAX);
        let extra = i64::try_from(self.v2_extra_swap_total).unwrap_or(i64::MAX);
        ShadowSummary {
            turns_total: n,
            role_agreement_pct: pct(self.role_agreed_total, n),
            thinking_agreement_pct: pct(self.thinking_agreed_total, n),
            tools_agreement_pct: pct(self.tools_agreed_total, n),
            local_only_agreement_pct: pct(self.local_only_agreed_total, n),
            diary_v1_cloud_gap_total: self.diary_v1_cloud_gap_total,
            net_swaps_saved: saved.saturating_sub(extra),
            v2_latency_p50_us: percentile_u32(&self.v2_latencies_us, 50),
            v2_latency_p95_us: percentile_u32(&self.v2_latencies_us, 95),
        }
    }
}

/// Compare a served `v1` decision against a shadow `v2` `TurnPlan` (counts/enums only).
#[must_use]
pub fn compare_v1_and_v2(v1: &V1ServedDecision, v2: &TurnPlan) -> ShadowComparison {
    let v2_triggered_swap = !v2.audit.swap_avoided;
    ShadowComparison {
        v1_role: v1.role,
        v2_role: v2.role,
        v2_category: v2.category,
        v2_rung: v2.audit.rung,
        role_agreed: v1.role == v2.role,
        thinking_agreed: v1.thinking_enabled == v2.thinking.enabled,
        tools_agreed: v1.tools_enabled == v2.tools.enabled,
        local_only_agreed: v1.local_only == v2.local_only,
        diary_v1_cloud_gap: v2.local_only && !v1.local_only,
        v2_avoided_v1_swap: v1.swap_triggered && v2.audit.swap_avoided,
        v2_extra_swap: !v1.swap_triggered && v2_triggered_swap,
        v1_latency_us: v1.latency_us,
        v2_latency_us: v2.audit.total_latency_us,
    }
}

/// Borrowed dependencies for running one shadow-mode evaluation turn.
pub struct ShadowDeps<'a, S1, Q, TP, T> {
    pub s1: &'a S1,
    pub queue_provider: &'a Q,
    pub thinking_policy: &'a TP,
    pub router_telemetry: &'a mut T,
}

/// Run `Autorouter` in shadow mode beside an already-served `v1` decision.
///
/// Returns `(v2_plan, ShadowComparison)` while recording counts-only metrics into `shadow_metrics`.
/// Never alters `v1`.
pub fn evaluate_shadow_turn<S1, Q, TP, T>(
    router: &Autorouter,
    req: &RouteRequest,
    v1_served: &V1ServedDecision,
    deps: ShadowDeps<'_, S1, Q, TP, T>,
    shadow_metrics: &mut ShadowMetrics,
) -> (TurnPlan, ShadowComparison)
where
    S1: SystemOneClassifier,
    Q: QueueDepthProvider,
    TP: ThinkingPolicyProvider,
    T: TelemetrySink,
{
    let v2_plan = router.route(
        req,
        deps.s1,
        deps.queue_provider,
        deps.thinking_policy,
        deps.router_telemetry,
    );
    let cmp = compare_v1_and_v2(v1_served, &v2_plan);
    shadow_metrics.record(&cmp);
    (v2_plan, cmp)
}

fn pct(num: u64, denom: u64) -> f64 {
    if denom == 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    {
        ((100.0 * (num as f64)) / (denom as f64) * 100.0).round() / 100.0
    }
}

fn percentile_u32(buf: &VecDeque<u32>, p: usize) -> u32 {
    if buf.is_empty() {
        return 0;
    }
    let mut sorted: Vec<u32> = buf.iter().copied().collect();
    sorted.sort_unstable();
    let len = sorted.len();
    let idx = ((len.saturating_mul(p)).saturating_add(99) / 100).saturating_sub(1);
    sorted.get(idx).copied().unwrap_or(0)
}
