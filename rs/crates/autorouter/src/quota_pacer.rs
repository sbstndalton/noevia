//! Clean-room, zero-dependency, zero-allocation Dual-Window Exponential Shadow-Price
//! Autorouter Pacer (`quota_pacer.rs`).
//!
//! Theoretical foundations (clean-room Rust from published math papers):
//! - Kelly (1997): proportional fairness via scalar congestion prices.
//! - Mehta, Saberi, Vazirani & Vazirani (2005/2007): exponential penalty for online allocation.
//! - Balseiro, Lu & Mirrokni (2020/2023, Dual Mirror Descent): per-resource Lagrangian dual
//!   shadow prices scoring `w * Q - sum_k lambda_k * c_k` in O(1) per decision.
//! - `CLEAR` (Jun 2026) / `PARK` (Nov 2026): marginal effort scaling and warm-session bonus.
//!
//! Integrated **default OFF** (`PacerConfig::default().enabled == false`).
//! Zero external crates, zero network, zero heap allocations on the routing hot path.
//! Zero hardcoded model names: operates strictly on logical provider/tier/effort IDs.

/// Default hard stop line matching default quota enforcement policy.
pub const DEFAULT_STOP_LINE: f64 = 0.97;
/// Default soft cap throttle line for non-high-stakes tasks in Arms 1 & 2.
pub const DEFAULT_SOFT_CAP: f64 = 0.78;
/// Static 7-day staircase from default 7-day pace policy (days 0..6 of a 7d window).
pub const STATIC_PACE_PCT: [f64; 6] = [0.14, 0.29, 0.43, 0.57, 0.71, 0.86];

/// A single sliding/resetting quota window meter (e.g., 5h or 7d).
#[derive(Clone, Copy, Debug)]
pub struct WindowMeter {
    pub used_frac: f64,
    pub window_s: f64,
    pub secs_to_reset: f64,
    pub age_s: f64,
    pub stale_grace_s: f64,
    pub reset_passed: bool,
    pub valid: bool,
}

impl WindowMeter {
    /// Returns true if the meter is fresh, valid, and safe for routing decisions.
    #[inline(always)]
    pub fn is_fresh_and_valid(&self) -> bool {
        self.valid
            && !self.reset_passed
            && self.window_s.is_finite()
            && self.window_s > 0.0
            && self.used_frac.is_finite()
            && self.secs_to_reset.is_finite()
            && self.age_s.is_finite()
            && self.stale_grace_s.is_finite()
            && self.used_frac >= 0.0
            && self.secs_to_reset >= 0.0
            && self.age_s >= 0.0
            && self.stale_grace_s >= 0.0
            && self.age_s <= self.stale_grace_s
    }

    /// Elapsed fraction `tau_w` in `[0.0, 1.0]`.
    #[inline(always)]
    pub fn elapsed_tau(&self) -> f64 {
        (1.0 - self.secs_to_reset / self.window_s).clamp(0.0, 1.0)
    }

    /// Remaining sustainable burn ratio `rho_w` relative to uniform pace.
    #[inline(always)]
    pub fn sustainable_rho(&self, reserve_frac: f64, eps_w: f64) -> f64 {
        let remaining_budget = ((1.0 - reserve_frac) - self.used_frac).max(0.0);
        let remaining_time = (1.0 - self.elapsed_tau()).max(eps_w);
        remaining_budget / remaining_time
    }
}

/// Quota and health state for a single logical provider.
#[derive(Clone, Copy, Debug)]
pub struct ProviderQuota {
    pub id: u8,
    pub local_only_safe: bool,
    pub breaker_open_s: f64,
    pub stop_line: f64,
    pub reserve_frac: f64,
    pub w_5h: Option<WindowMeter>,
    pub w_7d: Option<WindowMeter>,
}

/// A candidate `(provider, tier, effort)` option for routing a task.
#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub provider_idx: usize,
    pub tier_id: u8,
    pub effort_id: u8,
    pub quality_pts: f64,
    pub est_burn_5h: f64,
    pub est_burn_7d: f64,
    pub est_latency_s: f64,
    pub warm_session: bool,
}

/// Incoming task properties relevant to routing.
#[derive(Clone, Copy, Debug)]
pub struct RouteTask {
    pub local_only: bool,
    pub task_weight: f64,
    pub patience_s: f64,
    pub is_high_stakes: bool,
}

/// Policy selector for matched comparison across the 4 arms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    Arm0GreedyQuality,
    Arm1StaticStepQuotaLB,
    Arm2LinearBinaryPacer,
    Arm3DualWindowShadowPacer,
}

/// Hyperparameters for the quota pacer (default **OFF**).
#[derive(Clone, Copy, Debug)]
pub struct PacerConfig {
    /// Master gate for live integration. Default: `false` (OFF).
    pub enabled: bool,
    pub soft_cap: f64,
    pub lambda_0: f64,
    pub beta: f64,
    pub kappa_barrier: f64,
    pub lambda_harvest: f64,
    pub harvest_horizon_5h_s: f64,
    pub harvest_horizon_7d_s: f64,
    pub harvest_rho_threshold: f64,
    pub eps_5h: f64,
    pub eps_7d: f64,
    pub gamma_lat: f64,
    pub delta_prefix: f64,
}

impl Default for PacerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            soft_cap: DEFAULT_SOFT_CAP,
            // Calibrated for task_weight * quality_pts scale (e.g. w in {0.4, 1.0, 2.0}, Q in 60..98)
            // and per-task burn fractions (0.001..0.006 for 7d, 0.005..0.04 for 5h).
            // At rho = 0.8 (20% behind budget pace), lambda ~ 3200 * (exp(1.2) - 1) ~ 7,424 pts/unit
            // -> 0.002 burn costs ~14.8 pts (peels off w=0.4 routine tasks, preserves w=2.0 hard tasks).
            lambda_0: 3200.0,
            beta: 6.0,
            kappa_barrier: 80.0,
            lambda_harvest: 4500.0,
            harvest_horizon_5h_s: 3600.0,  // final 1h of 5h window
            harvest_horizon_7d_s: 86400.0, // final 24h of 7d window
            harvest_rho_threshold: 1.15,
            eps_5h: 0.05,
            eps_7d: 0.02,
            gamma_lat: 0.05,
            delta_prefix: 1.5,
        }
    }
}

/// Output of a single routing decision (no heap allocation).
#[derive(Clone, Copy, Debug)]
pub struct RouteDecision {
    pub chosen_idx: Option<usize>,
    pub shadow_price: f64,
    pub reason: &'static str,
}

/// Check Rung 0 hard walls for a single candidate (excluding patience).
#[inline(always)]
pub fn is_rung0_safe(provider: &ProviderQuota, cand: &Candidate, task: &RouteTask) -> bool {
    // Validate candidate quality and latency before checking cloud/local.
    if !cand.quality_pts.is_finite()
        || !cand.est_latency_s.is_finite()
        || cand.est_latency_s < 0.0
    {
        return false;
    }
    // Wall 1: Strict local-only privacy wall.
    if task.local_only && !provider.local_only_safe {
        return false;
    }
    // Local providers have no cloud breaker or quota walls.
    if provider.local_only_safe {
        return true;
    }
    // Wall 2: Circuit breaker must be closed.
    if !provider.breaker_open_s.is_finite() || provider.breaker_open_s > 0.0 {
        return false;
    }
    // Validate stop_line, reserve_frac, and cloud projected burns (NaN/negative must never fail open).
    let stop = provider.stop_line;
    if !stop.is_finite() || stop <= 0.0 || stop > 1.0 {
        return false;
    }
    if !provider.reserve_frac.is_finite() || !(0.0..1.0).contains(&provider.reserve_frac) {
        return false;
    }
    if !cand.est_burn_5h.is_finite()
        || cand.est_burn_5h < 0.0
        || !cand.est_burn_7d.is_finite()
        || cand.est_burn_7d < 0.0
    {
        return false;
    }
    // Fail closed if a cloud provider has zero quota window meters.
    if provider.w_5h.is_none() && provider.w_7d.is_none() {
        return false;
    }
    // Wall 3: Check active 5h window (fail closed on missing/invalid/stale/breach).
    if let Some(ref w5) = provider.w_5h {
        if !w5.is_fresh_and_valid() {
            return false;
        }
        if w5.used_frac >= stop || (w5.used_frac + cand.est_burn_5h) > stop {
            return false;
        }
    }
    // Wall 4: Check active 7d window (fail closed on missing/invalid/stale/breach).
    if let Some(ref w7) = provider.w_7d {
        if !w7.is_fresh_and_valid() {
            return false;
        }
        if w7.used_frac >= stop || (w7.used_frac + cand.est_burn_7d) > stop {
            return false;
        }
    }
    true
}

/// Compute single-window shadow price split into `(pos_price, neg_harvest)`.
#[inline(always)]
fn window_shadow_price(
    w: &WindowMeter,
    stop_line: f64,
    reserve_frac: f64,
    eps_w: f64,
    harvest_horizon_s: f64,
    cfg: &PacerConfig,
) -> (f64, f64) {
    let rho = w.sustainable_rho(reserve_frac, eps_w);
    if rho < 1.0 {
        let exponent = (cfg.beta * (1.0 - rho)).min(12.0);
        let exp_term = cfg.lambda_0 * (exponent.exp() - 1.0);
        let headroom = (stop_line - w.used_frac).max(0.005);
        let barrier = cfg.kappa_barrier / headroom;
        (exp_term + barrier, 0.0)
    } else if w.secs_to_reset < harvest_horizon_s
        && rho > cfg.harvest_rho_threshold
        && w.used_frac < (stop_line - 0.02)
    {
        let surplus = (rho - cfg.harvest_rho_threshold).clamp(0.0, 2.0);
        (0.0, -cfg.lambda_harvest * surplus)
    } else {
        (0.0, 0.0)
    }
}

/// Compute nested dual-window `(lambda_5h, lambda_7d)` for a provider.
/// Negative harvest discounts are ONLY applied when BOTH windows have `pos == 0.0`.
#[inline(always)]
pub fn provider_shadow_prices(provider: &ProviderQuota, cfg: &PacerConfig) -> (f64, f64) {
    if provider.local_only_safe {
        return (0.0, 0.0);
    }
    let (pos_5h, neg_5h) = match provider.w_5h {
        Some(ref w5) => window_shadow_price(
            w5,
            provider.stop_line,
            provider.reserve_frac,
            cfg.eps_5h,
            cfg.harvest_horizon_5h_s,
            cfg,
        ),
        None => (0.0, 0.0),
    };
    let (pos_7d, neg_7d) = match provider.w_7d {
        Some(ref w7) => window_shadow_price(
            w7,
            provider.stop_line,
            provider.reserve_frac,
            cfg.eps_7d,
            cfg.harvest_horizon_7d_s,
            cfg,
        ),
        None => (0.0, 0.0),
    };
    if pos_5h > 0.0 || pos_7d > 0.0 {
        (pos_5h, pos_7d)
    } else {
        (neg_5h, neg_7d)
    }
}

/// Max active `used_frac` across a provider's windows (0.0 for local).
#[inline(always)]
fn provider_used_metric(provider: &ProviderQuota) -> f64 {
    if provider.local_only_safe {
        return 0.0;
    }
    let u5 = provider.w_5h.map_or(0.0, |w| w.used_frac);
    let u7 = provider.w_7d.map_or(0.0, |w| w.used_frac);
    if u7 > u5 { u7 } else { u5 }
}

/// Static step `PACE_PCT` cap for Arm1 from default 7-day pace policy.
#[inline(always)]
fn static_step_cap(w7: &WindowMeter, stop_line: f64, reserve_frac: f64) -> f64 {
    let elapsed_s = (w7.window_s - w7.secs_to_reset).max(0.0);
    let day = (elapsed_s / 86_400.0).floor() as usize;
    STATIC_PACE_PCT
        .get(day)
        .copied()
        .unwrap_or_else(|| (1.0 - reserve_frac).min(stop_line))
}

/// True if a cloud provider is unthrottled under Arm1 (static step + soft cap).
#[inline(always)]
fn arm1_unthrottled(provider: &ProviderQuota, task: &RouteTask, cfg: &PacerConfig) -> bool {
    if provider.local_only_safe {
        return true;
    }
    if task.is_high_stakes {
        return true;
    }
    if let Some(ref w7) = provider.w_7d {
        let cap = static_step_cap(w7, provider.stop_line, provider.reserve_frac);
        if w7.used_frac > cap || w7.used_frac >= cfg.soft_cap {
            return false;
        }
    }
    if let Some(ref w5) = provider.w_5h {
        if w5.used_frac >= cfg.soft_cap {
            return false;
        }
    }
    true
}

/// True if a cloud provider is unthrottled under Arm2 (continuous linear pace + soft cap).
#[inline(always)]
fn arm2_unthrottled(provider: &ProviderQuota, task: &RouteTask, cfg: &PacerConfig) -> bool {
    if provider.local_only_safe {
        return true;
    }
    if task.is_high_stakes {
        return true;
    }
    if let Some(ref w7) = provider.w_7d {
        let linear_cap = (1.0 - provider.reserve_frac) * w7.elapsed_tau();
        if w7.used_frac > linear_cap || w7.used_frac >= cfg.soft_cap {
            return false;
        }
    }
    if let Some(ref w5) = provider.w_5h {
        let linear_cap = (1.0 - provider.reserve_frac) * w5.elapsed_tau();
        if w5.used_frac > linear_cap || w5.used_frac >= cfg.soft_cap {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy)]
struct TieKey {
    score: f64,
    lat: f64,
    prov: u8,
    tier: u8,
    effort: u8,
    idx: usize,
}

impl TieKey {
    #[inline(always)]
    const fn sentinel() -> Self {
        Self {
            score: f64::NEG_INFINITY,
            lat: f64::INFINITY,
            prov: u8::MAX,
            tier: u8::MAX,
            effort: u8::MAX,
            idx: usize::MAX,
        }
    }

    #[inline(always)]
    const fn id_tuple(self) -> (u8, u8, u8, usize) {
        (self.prov, self.tier, self.effort, self.idx)
    }
}

/// Deterministic tie-break: true if `a` strictly beats `b`.
#[inline(always)]
fn better_tie(a: TieKey, b: TieKey) -> bool {
    if (a.score - b.score).abs() > 1e-12 {
        return a.score > b.score;
    }
    if (a.lat - b.lat).abs() > 1e-12 {
        return a.lat < b.lat;
    }
    a.id_tuple() < b.id_tuple()
}

/// Default-OFF gated entrypoint: returns `None` immediately when `!cfg.enabled`.
#[inline]
#[must_use]
pub fn route_task_gated(
    policy: Policy,
    providers: &[ProviderQuota],
    candidates: &[Candidate],
    task: &RouteTask,
    cfg: &PacerConfig,
) -> Option<RouteDecision> {
    if !cfg.enabled {
        return None;
    }
    Some(route_task(policy, providers, candidates, task, cfg))
}

/// Main zero-allocation routing entrypoint shared by all 4 arms.
pub fn route_task(
    policy: Policy,
    providers: &[ProviderQuota],
    candidates: &[Candidate],
    task: &RouteTask,
    cfg: &PacerConfig,
) -> RouteDecision {
    // Pass 1: check if any Rung-0-safe candidate fits within `task.patience_s`.
    let mut any_rung0_safe = false;
    let mut any_within_patience = false;
    let mut best_fallback_idx: Option<usize> = None;
    let mut best_fallback_lat = f64::INFINITY;
    let mut best_fallback_key = (u8::MAX, u8::MAX, u8::MAX, usize::MAX);

    for (i, c) in candidates.iter().enumerate() {
        let Some(p) = providers.get(c.provider_idx) else {
            continue;
        };
        if !is_rung0_safe(p, c, task) {
            continue;
        }
        any_rung0_safe = true;
        if c.est_latency_s <= task.patience_s {
            any_within_patience = true;
        }
        let key = (p.id, c.tier_id, c.effort_id, i);
        if c.est_latency_s < best_fallback_lat - 1e-12
            || ((c.est_latency_s - best_fallback_lat).abs() <= 1e-12 && key < best_fallback_key)
        {
            best_fallback_lat = c.est_latency_s;
            best_fallback_key = key;
            best_fallback_idx = Some(i);
        }
    }

    if !any_rung0_safe {
        return RouteDecision {
            chosen_idx: None,
            shadow_price: 0.0,
            reason: "no_rung0_safe",
        };
    }

    // Patience fallback: if NO Rung-0-safe candidate fits patience, pick lowest-latency safe one.
    if !any_within_patience {
        return RouteDecision {
            chosen_idx: best_fallback_idx,
            shadow_price: 0.0,
            reason: "patience_fallback_min_lat",
        };
    }

    match policy {
        Policy::Arm0GreedyQuality => {
            let mut best_idx: Option<usize> = None;
            let mut best_key = TieKey::sentinel();

            for (i, c) in candidates.iter().enumerate() {
                if c.est_latency_s > task.patience_s {
                    continue;
                }
                let Some(p) = providers.get(c.provider_idx) else {
                    continue;
                };
                if !is_rung0_safe(p, c, task) {
                    continue;
                }
                let cand_key = TieKey {
                    score: c.quality_pts,
                    lat: c.est_latency_s,
                    prov: p.id,
                    tier: c.tier_id,
                    effort: c.effort_id,
                    idx: i,
                };
                if best_idx.is_none() || better_tie(cand_key, best_key) {
                    best_idx = Some(i);
                    best_key = cand_key;
                }
            }
            RouteDecision {
                chosen_idx: best_idx,
                shadow_price: 0.0,
                reason: "arm0_greedy_quality",
            }
        }
        Policy::Arm1StaticStepQuotaLB | Policy::Arm2LinearBinaryPacer => {
            let is_arm1 = policy == Policy::Arm1StaticStepQuotaLB;
            // Pick min(used) across unthrottled cloud providers; else fallback to local.
            let mut best_cloud_idx: Option<usize> = None;
            let mut best_cloud_used = f64::INFINITY;
            let mut best_cloud_key = TieKey::sentinel();

            let mut best_local_idx: Option<usize> = None;
            let mut best_local_key = TieKey::sentinel();

            for (i, c) in candidates.iter().enumerate() {
                if c.est_latency_s > task.patience_s {
                    continue;
                }
                let Some(p) = providers.get(c.provider_idx) else {
                    continue;
                };
                if !is_rung0_safe(p, c, task) {
                    continue;
                }
                let cand_key = TieKey {
                    score: c.quality_pts,
                    lat: c.est_latency_s,
                    prov: p.id,
                    tier: c.tier_id,
                    effort: c.effort_id,
                    idx: i,
                };
                if p.local_only_safe {
                    if best_local_idx.is_none() || better_tie(cand_key, best_local_key) {
                        best_local_idx = Some(i);
                        best_local_key = cand_key;
                    }
                    continue;
                }
                let unthrottled = if is_arm1 {
                    arm1_unthrottled(p, task, cfg)
                } else {
                    arm2_unthrottled(p, task, cfg)
                };
                if !unthrottled {
                    continue;
                }
                let used = provider_used_metric(p);
                let take = if best_cloud_idx.is_none() {
                    true
                } else if (used - best_cloud_used).abs() > 1e-12 {
                    used < best_cloud_used
                } else {
                    better_tie(cand_key, best_cloud_key)
                };
                if take {
                    best_cloud_idx = Some(i);
                    best_cloud_used = used;
                    best_cloud_key = cand_key;
                }
            }
            if best_cloud_idx.is_some() {
                RouteDecision {
                    chosen_idx: best_cloud_idx,
                    shadow_price: 0.0,
                    reason: if is_arm1 {
                        "arm1_cloud_min_used"
                    } else {
                        "arm2_cloud_min_used"
                    },
                }
            } else {
                RouteDecision {
                    chosen_idx: best_local_idx,
                    shadow_price: 0.0,
                    reason: if is_arm1 {
                        "arm1_local_fallback"
                    } else {
                        "arm2_local_fallback"
                    },
                }
            }
        }
        Policy::Arm3DualWindowShadowPacer => {
            let mut best_idx: Option<usize> = None;
            let mut best_key = TieKey::sentinel();
            let mut best_lambda = 0.0;
            let mut best_is_harvest = false;
            let mut lam_cache = [(0.0f64, 0.0f64); 16];
            let mut lam_valid = [false; 16];

            for (i, c) in candidates.iter().enumerate() {
                if c.est_latency_s > task.patience_s {
                    continue;
                }
                let Some(p) = providers.get(c.provider_idx) else {
                    continue;
                };
                if !is_rung0_safe(p, c, task) {
                    continue;
                }
                let (lam_5h, lam_7d) = if let (Some(valid), Some(slot)) = (
                    lam_valid.get_mut(c.provider_idx),
                    lam_cache.get_mut(c.provider_idx),
                ) {
                    if !*valid {
                        *slot = provider_shadow_prices(p, cfg);
                        *valid = true;
                    }
                    *slot
                } else {
                    provider_shadow_prices(p, cfg)
                };
                let score = task.task_weight * c.quality_pts
                    - lam_5h * c.est_burn_5h
                    - lam_7d * c.est_burn_7d
                    - cfg.gamma_lat * c.est_latency_s
                    + cfg.delta_prefix * (c.warm_session as u8 as f64);

                let cand_key = TieKey {
                    score,
                    lat: c.est_latency_s,
                    prov: p.id,
                    tier: c.tier_id,
                    effort: c.effort_id,
                    idx: i,
                };
                if best_idx.is_none() || better_tie(cand_key, best_key) {
                    best_idx = Some(i);
                    best_key = cand_key;
                    best_lambda = lam_5h + lam_7d;
                    best_is_harvest = lam_5h < 0.0 || lam_7d < 0.0;
                }
            }
            RouteDecision {
                chosen_idx: best_idx,
                shadow_price: best_lambda,
                reason: if best_is_harvest {
                    "arm3_shadow_harvest"
                } else {
                    "arm3_shadow_price"
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh_meter(used_frac: f64, window_s: f64, secs_to_reset: f64) -> WindowMeter {
        WindowMeter {
            used_frac,
            window_s,
            secs_to_reset,
            age_s: 5.0,
            stale_grace_s: 60.0,
            reset_passed: false,
            valid: true,
        }
    }

    fn cloud_provider(id: u8, w5: Option<WindowMeter>, w7: Option<WindowMeter>) -> ProviderQuota {
        ProviderQuota {
            id,
            local_only_safe: false,
            breaker_open_s: 0.0,
            stop_line: DEFAULT_STOP_LINE,
            reserve_frac: 0.03,
            w_5h: w5,
            w_7d: w7,
        }
    }

    fn local_provider(id: u8) -> ProviderQuota {
        ProviderQuota {
            id,
            local_only_safe: true,
            breaker_open_s: 0.0,
            stop_line: 1.0,
            reserve_frac: 0.0,
            w_5h: None,
            w_7d: None,
        }
    }

    fn cand(
        provider_idx: usize,
        quality_pts: f64,
        est_burn_5h: f64,
        est_burn_7d: f64,
        est_latency_s: f64,
        warm_session: bool,
    ) -> Candidate {
        Candidate {
            provider_idx,
            tier_id: 1,
            effort_id: 1,
            quality_pts,
            est_burn_5h,
            est_burn_7d,
            est_latency_s,
            warm_session,
        }
    }

    fn task(local_only: bool, task_weight: f64, patience_s: f64, is_high_stakes: bool) -> RouteTask {
        RouteTask {
            local_only,
            task_weight,
            patience_s,
            is_high_stakes,
        }
    }

    #[test]
    fn default_config_is_disabled_and_gated_returns_none() {
        let cfg = PacerConfig::default();
        assert!(!cfg.enabled);
        let providers = [local_provider(1)];
        let candidates = [cand(0, 70.0, 0.0, 0.0, 2.0, false)];
        let t = task(false, 1.0, 30.0, false);
        assert!(
            route_task_gated(
                Policy::Arm3DualWindowShadowPacer,
                &providers,
                &candidates,
                &t,
                &cfg,
            )
            .is_none()
        );
        let mut enabled_cfg = cfg;
        enabled_cfg.enabled = true;
        let dec = route_task_gated(
            Policy::Arm3DualWindowShadowPacer,
            &providers,
            &candidates,
            &t,
            &enabled_cfg,
        );
        assert_eq!(dec.and_then(|d| d.chosen_idx), Some(0));
    }

    #[test]
    fn local_only_wall_blocks_all_cloud_and_fails_closed_without_local() {
        let cfg = PacerConfig::default();
        let w5 = Some(fresh_meter(0.10, 18_000.0, 15_000.0));
        let w7 = Some(fresh_meter(0.10, 604_800.0, 500_000.0));
        let cloud_only = [cloud_provider(1, w5, w7)];
        let cloud_cands = [cand(0, 95.0, 0.01, 0.002, 1.0, true)];
        let priv_task = task(true, 2.0, 30.0, true);
        let dec = route_task(
            Policy::Arm3DualWindowShadowPacer,
            &cloud_only,
            &cloud_cands,
            &priv_task,
            &cfg,
        );
        assert_eq!(dec.chosen_idx, None);
        assert_eq!(dec.reason, "no_rung0_safe");

        let mixed = [cloud_provider(1, w5, w7), local_provider(2)];
        let mixed_cands = [
            cand(0, 95.0, 0.01, 0.002, 1.0, true),
            cand(1, 65.0, 0.0, 0.0, 3.0, false),
        ];
        for policy in [
            Policy::Arm0GreedyQuality,
            Policy::Arm1StaticStepQuotaLB,
            Policy::Arm2LinearBinaryPacer,
            Policy::Arm3DualWindowShadowPacer,
        ] {
            let d = route_task(policy, &mixed, &mixed_cands, &priv_task, &cfg);
            assert_eq!(d.chosen_idx, Some(1));
        }
    }

    #[test]
    fn breaker_stop_line_stale_reset_and_nan_fail_closed() {
        let w5_ok = fresh_meter(0.50, 18_000.0, 9_000.0);
        let w7_ok = fresh_meter(0.50, 604_800.0, 300_000.0);
        let c_ok = cand(0, 85.0, 0.01, 0.002, 2.0, false);
        let t = task(false, 1.0, 30.0, false);

        assert!(is_rung0_safe(&cloud_provider(1, Some(w5_ok), Some(w7_ok)), &c_ok, &t));
        assert!(!is_rung0_safe(&cloud_provider(1, None, None), &c_ok, &t));
        assert!(is_rung0_safe(&cloud_provider(1, Some(w5_ok), None), &c_ok, &t));

        let mut bad_reserve = cloud_provider(1, Some(w5_ok), Some(w7_ok));
        bad_reserve.reserve_frac = f64::NAN;
        assert!(!is_rung0_safe(&bad_reserve, &c_ok, &t));
        bad_reserve.reserve_frac = -0.01;
        assert!(!is_rung0_safe(&bad_reserve, &c_ok, &t));
        bad_reserve.reserve_frac = 1.0;
        assert!(!is_rung0_safe(&bad_reserve, &c_ok, &t));

        let mut inf_window = w5_ok;
        inf_window.window_s = f64::INFINITY;
        assert!(!is_rung0_safe(&cloud_provider(1, Some(inf_window), Some(w7_ok)), &c_ok, &t));

        let mut open = cloud_provider(1, Some(w5_ok), Some(w7_ok));
        open.breaker_open_s = 12.0;
        assert!(!is_rung0_safe(&open, &c_ok, &t));

        let mut nan_breaker = open;
        nan_breaker.breaker_open_s = f64::NAN;
        assert!(!is_rung0_safe(&nan_breaker, &c_ok, &t));

        let mut bad_stop = cloud_provider(1, Some(w5_ok), Some(w7_ok));
        bad_stop.stop_line = f64::NAN;
        assert!(!is_rung0_safe(&bad_stop, &c_ok, &t));
        bad_stop.stop_line = 1.1;
        assert!(!is_rung0_safe(&bad_stop, &c_ok, &t));

        let mut breach_5h = w5_ok;
        breach_5h.used_frac = 0.965;
        assert!(!is_rung0_safe(&cloud_provider(1, Some(breach_5h), Some(w7_ok)), &c_ok, &t));

        let mut breach_7d = w7_ok;
        breach_7d.used_frac = 0.97;
        assert!(!is_rung0_safe(&cloud_provider(1, Some(w5_ok), Some(breach_7d)), &c_ok, &t));

        let mut stale = w5_ok;
        stale.age_s = 61.0;
        assert!(!is_rung0_safe(&cloud_provider(1, Some(stale), Some(w7_ok)), &c_ok, &t));

        let mut passed = w7_ok;
        passed.reset_passed = true;
        assert!(!is_rung0_safe(&cloud_provider(1, Some(w5_ok), Some(passed)), &c_ok, &t));

        let mut invalid = w5_ok;
        invalid.valid = false;
        assert!(!is_rung0_safe(&cloud_provider(1, Some(invalid), Some(w7_ok)), &c_ok, &t));

        let mut nan_q = c_ok;
        nan_q.quality_pts = f64::NAN;
        assert!(!is_rung0_safe(&cloud_provider(1, Some(w5_ok), Some(w7_ok)), &nan_q, &t));

        let mut neg_lat = c_ok;
        neg_lat.est_latency_s = -0.1;
        assert!(!is_rung0_safe(&cloud_provider(1, Some(w5_ok), Some(w7_ok)), &neg_lat, &t));

        let mut neg_burn = c_ok;
        neg_burn.est_burn_5h = -0.01;
        assert!(!is_rung0_safe(&cloud_provider(1, Some(w5_ok), Some(w7_ok)), &neg_burn, &t));
    }

    #[test]
    fn arm3_shadow_price_peels_routine_and_preserves_high_weight() {
        let cfg = PacerConfig::default();
        // Behind budget pace on 7d: half window elapsed, 0.60 used (rho ~ 0.74 < 1.0).
        let w5 = Some(fresh_meter(0.30, 18_000.0, 9_000.0));
        let w7 = Some(fresh_meter(0.60, 604_800.0, 302_400.0));
        let providers = [cloud_provider(1, w5, w7), local_provider(2)];
        let candidates = [
            cand(0, 92.0, 0.01, 0.004, 2.0, false),
            cand(1, 72.0, 0.0, 0.0, 2.0, false),
        ];

        let routine = task(false, 0.4, 30.0, false);
        let d_routine = route_task(
            Policy::Arm3DualWindowShadowPacer,
            &providers,
            &candidates,
            &routine,
            &cfg,
        );
        assert_eq!(d_routine.chosen_idx, Some(1));
        assert_eq!(d_routine.reason, "arm3_shadow_price");

        let hard = task(false, 3.0, 30.0, true);
        let d_hard = route_task(
            Policy::Arm3DualWindowShadowPacer,
            &providers,
            &candidates,
            &hard,
            &cfg,
        );
        assert_eq!(d_hard.chosen_idx, Some(0));
        assert!(d_hard.shadow_price > 0.0);
    }

    #[test]
    fn dual_window_positive_penalty_overrides_negative_harvest() {
        let cfg = PacerConfig::default();
        // 5h has huge surplus near reset (harvest eligible), but 7d is behind pace (positive penalty).
        let w5_surplus = Some(fresh_meter(0.10, 18_000.0, 1_800.0));
        let w7_hot = Some(fresh_meter(0.70, 604_800.0, 302_400.0));
        let p = cloud_provider(1, w5_surplus, w7_hot);
        let (l5, l7) = provider_shadow_prices(&p, &cfg);
        assert!(l5 >= 0.0);
        assert!(l7 > 0.0);

        // When both windows have surplus near reset and headroom below stop_line - 0.02, harvest fires.
        let w7_surplus = Some(fresh_meter(0.20, 604_800.0, 43_200.0));
        let p_harv = cloud_provider(2, w5_surplus, w7_surplus);
        let (h5, h7) = provider_shadow_prices(&p_harv, &cfg);
        assert!(h5 < 0.0);
        assert!(h7 < 0.0);
        let providers = [p_harv];
        let candidates = [cand(0, 85.0, 0.01, 0.002, 1.0, false)];
        let d = route_task(
            Policy::Arm3DualWindowShadowPacer,
            &providers,
            &candidates,
            &task(false, 1.0, 30.0, false),
            &cfg,
        );
        assert_eq!(d.reason, "arm3_shadow_harvest");
        assert!(d.shadow_price < 0.0);
    }

    #[test]
    fn arm1_arm2_throttle_to_local_when_over_pace_and_patience_fallback_works() {
        let cfg = PacerConfig::default();
        // Day 0 (elapsed = 0.05 of 7d): Arm1 cap = 0.14, Arm2 linear cap = 0.97 * 0.05 = 0.0485.
        let w5 = Some(fresh_meter(0.05, 18_000.0, 17_000.0));
        let w7 = Some(fresh_meter(0.08, 604_800.0, 574_560.0));
        let providers = [cloud_provider(1, w5, w7), local_provider(2)];
        let candidates = [
            cand(0, 92.0, 0.01, 0.002, 1.0, false),
            cand(1, 70.0, 0.0, 0.0, 5.0, false),
        ];
        let t = task(false, 1.0, 30.0, false);

        let d1 = route_task(Policy::Arm1StaticStepQuotaLB, &providers, &candidates, &t, &cfg);
        assert_eq!(d1.chosen_idx, Some(0));
        assert_eq!(d1.reason, "arm1_cloud_min_used");

        let d2 = route_task(Policy::Arm2LinearBinaryPacer, &providers, &candidates, &t, &cfg);
        assert_eq!(d2.chosen_idx, Some(1));
        assert_eq!(d2.reason, "arm2_local_fallback");

        // Patience below all candidates picks lowest-latency safe candidate.
        let impatient = task(false, 1.0, 0.5, false);
        let dp = route_task(
            Policy::Arm3DualWindowShadowPacer,
            &providers,
            &candidates,
            &impatient,
            &cfg,
        );
        assert_eq!(dp.chosen_idx, Some(0));
        assert_eq!(dp.reason, "patience_fallback_min_lat");
    }

    #[test]
    fn handles_more_than_16_providers_and_deterministic_tie_break() {
        let cfg = PacerConfig::default();
        let w5 = Some(fresh_meter(0.20, 18_000.0, 9_000.0));
        let w7 = Some(fresh_meter(0.20, 604_800.0, 302_400.0));
        let mut providers = Vec::new();
        let mut candidates = Vec::new();
        for i in 0u8..20 {
            providers.push(cloud_provider(i, w5, w7));
            candidates.push(cand(
                usize::from(i),
                80.0,
                0.01,
                0.002,
                if i == 18 { 0.5 } else { 2.0 },
                false,
            ));
        }
        // Include an out-of-bounds provider index to confirm graceful skip (no panic).
        candidates.push(cand(99, 99.0, 0.0, 0.0, 0.1, true));
        let d = route_task(
            Policy::Arm3DualWindowShadowPacer,
            &providers,
            &candidates,
            &task(false, 1.0, 30.0, false),
            &cfg,
        );
        assert_eq!(d.chosen_idx, Some(18));

        // Exact score tie breaks on lower latency, then (prov.id, tier_id, effort_id, idx).
        let tied = [
            cand(5, 80.0, 0.01, 0.002, 2.0, false),
            cand(3, 80.0, 0.01, 0.002, 2.0, false),
        ];
        let dt = route_task(
            Policy::Arm0GreedyQuality,
            &providers,
            &tied,
            &task(false, 1.0, 30.0, false),
            &cfg,
        );
        assert_eq!(dt.chosen_idx, Some(1));
    }
}
