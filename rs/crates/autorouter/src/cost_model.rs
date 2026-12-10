//! `(Model Profile x Machine)` time-cost model, Inference Machines Registry,
//! loaded-model-first swap avoidance, and specialist arbiter (v2.1 §5, §9.5–§9.7).
//!
//! All rates are loaded from config/telemetry — zero hard-coded model names.

use crate::types::{
    CallerClass, Capability, Category, DevicePlane, QueuePriority, QueueSnapshot, RouteRequest,
    SpecialistAction, Tier,
};
use serde::{Deserialize, Serialize};

/// Patience budget tiers for candidate filtering (v2.1 §9.5).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PatienceBudgets {
    pub fast_s: f64,
    pub standard_s: f64,
    pub deep_s: f64,
}

impl Default for PatienceBudgets {
    fn default() -> Self {
        Self {
            fast_s: 3.0,
            standard_s: 30.0,
            deep_s: 90.0,
        }
    }
}

impl PatienceBudgets {
    #[must_use]
    pub const fn for_category(&self, category: Category) -> f64 {
        match category {
            Category::Chitchat | Category::QuickFact | Category::CreativeShort => self.fast_s,
            Category::ReasoningMath
            | Category::Planning
            | Category::CodeDebug
            | Category::DocumentRag => self.deep_s,
            _ => self.standard_s,
        }
    }
}

/// Measured performance profile for one `(profile_id, machine_id)` entry
/// in Settings -> Inference Machines (v2.1 §9.5 & §9.7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineProfile {
    pub machine_id: String,
    pub profile_id: String,
    pub device_plane: DevicePlane,
    pub local_only_safe: bool,
    pub supported_tiers: Vec<Tier>,
    pub capabilities: Vec<Capability>,
    /// Currently resident without a swap.
    pub currently_loaded: bool,
    /// Cold prompt prefill rate (tokens/sec).
    pub pp_tok_s_cold: f64,
    /// Warm LCP cache-hit prompt prefill rate (tokens/sec).
    pub pp_tok_s_warm: f64,
    /// Decode generation rate (tokens/sec).
    pub tg_tok_s: f64,
    /// Measured unload + reload + re-warm swap cost (seconds).
    pub swap_cost_s: f64,
    /// Estimated mean queue wait per pending request on this machine (seconds).
    pub queue_wait_per_item_s: f64,
    /// Relative quality score (0..100) for ranking candidates within patience budget.
    pub quality_score: f64,
}

impl MachineProfile {
    /// Returns true if this profile satisfies every required capability.
    #[must_use]
    pub fn satisfies(&self, required: &[Capability]) -> bool {
        required.iter().all(|cap| {
            if *cap == Capability::LocalOnly {
                self.local_only_safe
            } else if *cap == Capability::Embed || *cap == Capability::Rerank {
                // Embed/rerank run on companion CPU/NPU planes, not required on the text generator.
                true
            } else {
                self.capabilities.contains(cap)
            }
        })
    }
}

/// Registry of available inference machines & profiles (loaded from config).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineRegistry {
    pub profiles: Vec<MachineProfile>,
    pub patience: PatienceBudgets,
    /// Minimum batch size required to amortize a full 2-card swap when a specialist is optional.
    pub batch_swap_min_items: u16,
}

impl Default for MachineRegistry {
    fn default() -> Self {
        Self::default_config_1()
    }
}

impl MachineRegistry {
    /// Config 1 default fleet profile using live-measured 2026-12-09 rates (zero model names).
    #[must_use]
    pub fn default_config_1() -> Self {
        Self {
            profiles: vec![
                MachineProfile {
                    machine_id: "primary-gpu-node".to_owned(),
                    profile_id: "main_deep".to_owned(),
                    device_plane: DevicePlane::SyclMain,
                    local_only_safe: true,
                    supported_tiers: vec![
                        Tier::MainNoThink,
                        Tier::MainThinkBalanced,
                        Tier::MainThinkHigh,
                    ],
                    capabilities: vec![
                        Capability::Text,
                        Capability::LongCtx,
                        Capability::Code,
                        Capability::Tools,
                    ],
                    currently_loaded: true,
                    pp_tok_s_cold: 118.0,
                    pp_tok_s_warm: 220.0,
                    tg_tok_s: 32.0,
                    swap_cost_s: 88.0,
                    queue_wait_per_item_s: 12.0,
                    quality_score: 95.0,
                },
                MachineProfile {
                    machine_id: "primary-cpu-plane".to_owned(),
                    profile_id: "cpu_fast".to_owned(),
                    device_plane: DevicePlane::CpuFast,
                    local_only_safe: true,
                    supported_tiers: vec![Tier::CpuFast],
                    capabilities: vec![Capability::Text, Capability::Code],
                    currently_loaded: true,
                    pp_tok_s_cold: 180.0,
                    pp_tok_s_warm: 180.0,
                    tg_tok_s: 40.0,
                    swap_cost_s: 0.0,
                    queue_wait_per_item_s: 1.5,
                    quality_score: 80.0,
                },
                MachineProfile {
                    machine_id: "primary-gpu-node".to_owned(),
                    profile_id: "vision_specialist".to_owned(),
                    device_plane: DevicePlane::SyclMain,
                    local_only_safe: true,
                    supported_tiers: vec![Tier::MainNoThink, Tier::MainThinkBalanced],
                    capabilities: vec![Capability::Text, Capability::Vision, Capability::Tools],
                    currently_loaded: false,
                    pp_tok_s_cold: 900.0,
                    pp_tok_s_warm: 900.0,
                    tg_tok_s: 70.0,
                    swap_cost_s: 88.0,
                    queue_wait_per_item_s: 12.0,
                    quality_score: 90.0,
                },
            ],
            patience: PatienceBudgets::default(),
            batch_swap_min_items: 4,
        }
    }
}

/// Time-cost estimate for running a turn on a specific `MachineProfile`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeCostEstimate {
    pub swap_s: f64,
    pub queue_wait_s: f64,
    pub prefill_s: f64,
    pub decode_s: f64,
    pub est_ttft_s: f64,
    pub est_total_s: f64,
}

/// Compute `est_ttft_s` and `est_total_s` per v2.1 §9.5.
#[must_use]
pub fn estimate_time_cost(
    profile: &MachineProfile,
    cold_prompt_tokens: u32,
    expected_out_tokens: u32,
    cache_hit_likely: bool,
    queue_items_ahead: u16,
    needs_swap: bool,
) -> TimeCostEstimate {
    let swap_s = if needs_swap {
        profile.swap_cost_s.max(0.0)
    } else {
        0.0
    };
    let queue_wait_s = f64::from(queue_items_ahead) * profile.queue_wait_per_item_s.max(0.0);
    let pp_rate = if cache_hit_likely {
        profile.pp_tok_s_warm.max(1.0)
    } else {
        profile.pp_tok_s_cold.max(1.0)
    };
    let tg_rate = profile.tg_tok_s.max(1.0);
    let prefill_s = f64::from(cold_prompt_tokens) / pp_rate;
    let decode_s = f64::from(expected_out_tokens) / tg_rate;
    let est_ttft_s = swap_s + queue_wait_s + prefill_s;
    let est_total_s = est_ttft_s + decode_s;
    TimeCostEstimate {
        swap_s,
        queue_wait_s,
        prefill_s,
        decode_s,
        est_ttft_s,
        est_total_s,
    }
}

/// Result of the Specialist & Machine Arbiter.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacementDecision {
    pub device_plane: DevicePlane,
    pub target_machine_id: Option<String>,
    pub target_profile_id: Option<String>,
    pub specialist_action: SpecialistAction,
    pub swap_avoided: bool,
    pub est_ttft_s: f64,
    pub est_total_s: f64,
}

/// Determine queue priority from `CallerClass` (user > agent > background).
#[must_use]
pub const fn priority_for_caller(caller: CallerClass) -> QueuePriority {
    match caller {
        CallerClass::UserInteractive => QueuePriority::P0User,
        CallerClass::UserAgent => QueuePriority::P1Agent,
        CallerClass::BackgroundJob => QueuePriority::P2Background,
    }
}

/// Inputs to the Specialist & Machine Arbiter.
#[derive(Debug, Clone, Copy)]
pub struct PlacementInput<'a> {
    pub req: &'a RouteRequest,
    pub category: Category,
    pub tier: Tier,
    pub required_caps: &'a [Capability],
    pub expected_out_tokens: u32,
    pub local_only: bool,
    pub queue: QueueSnapshot,
}

/// Select the best `(DevicePlane, machine_id, SpecialistAction)` using the time-cost model,
/// loaded-model-first preference, Mode B Card-1 specialist check, and background isolation.
#[must_use]
pub fn arbitrate_placement(
    registry: &MachineRegistry,
    input: PlacementInput<'_>,
) -> PlacementDecision {
    let PlacementInput {
        req,
        category,
        tier,
        required_caps,
        expected_out_tokens,
        local_only,
        queue,
    } = input;
    let prompt_tokens = req
        .features
        .est_tokens
        .saturating_add(req.attachments.total_doc_tokens_est)
        .max(16);

    // 1. Background jobs isolate to CPU fast when a verified CPU profile satisfies all required caps.
    if req.caller_class == CallerClass::BackgroundJob {
        if let Some(cpu) = registry.profiles.iter().find(|p| {
            p.device_plane == DevicePlane::CpuFast
                && (!local_only || p.local_only_safe)
                && p.satisfies(required_caps)
        }) {
            let cost = estimate_time_cost(
                cpu,
                prompt_tokens,
                expected_out_tokens,
                req.runtime.cache_hit_likely,
                queue.p2_bg,
                false,
            );
            return PlacementDecision {
                device_plane: DevicePlane::CpuFast,
                target_machine_id: Some(cpu.machine_id.clone()),
                target_profile_id: Some(cpu.profile_id.clone()),
                specialist_action: SpecialistAction::InvokeCpu,
                swap_avoided: true,
                est_ttft_s: cost.est_ttft_s,
                est_total_s: cost.est_total_s,
            };
        }
    }

    // 2. Mode B (future 1-card main + 1-card specialist): only emit InvokeCard1 when a verified
    //    local-safe (if required) SyclCard1 profile actually exists in the registry.
    let loaded_has_all_caps = required_caps.iter().all(|c| {
        matches!(
            c,
            Capability::LocalOnly | Capability::Embed | Capability::Rerank
        ) || req.runtime.loaded_main_caps.contains(c)
    });
    if !loaded_has_all_caps && req.runtime.card1_free_for_specialist {
        if let Some(card1_profile) = registry.profiles.iter().find(|p| {
            p.device_plane == DevicePlane::SyclCard1
                && (!local_only || p.local_only_safe)
                && p.satisfies(required_caps)
        }) {
            let est = estimate_time_cost(
                card1_profile,
                prompt_tokens,
                expected_out_tokens,
                false,
                queue.p0_user,
                false,
            );
            return PlacementDecision {
                device_plane: DevicePlane::SyclCard1,
                target_machine_id: Some(card1_profile.machine_id.clone()),
                target_profile_id: Some(card1_profile.profile_id.clone()),
                specialist_action: SpecialistAction::InvokeCard1,
                swap_avoided: true,
                est_ttft_s: est.est_ttft_s,
                est_total_s: est.est_total_s,
            };
        }
    }

    // 3. Evaluate all eligible profiles in the Inference Machines Registry.
    //    - Enforce Card 1 availability on BOTH shortcut and general paths.
    //    - Apply loaded-model-first & batch-amortisation gate BEFORE tier ranking so a cold
    //      tier-matched profile can never force an unnecessary single-turn swap.
    let patience_s = registry.patience.for_category(category);
    let queue_ahead = match req.caller_class {
        CallerClass::UserInteractive => queue.p0_user,
        CallerClass::UserAgent => queue.p0_user.saturating_add(queue.p1_agent),
        CallerClass::BackgroundJob => queue
            .p0_user
            .saturating_add(queue.p1_agent)
            .saturating_add(queue.p2_bg),
    };

    let eligible: Vec<&MachineProfile> = registry
        .profiles
        .iter()
        .filter(|p| {
            (!local_only || p.local_only_safe)
                && p.satisfies(required_caps)
                && (p.device_plane != DevicePlane::SyclCard1
                    || req.runtime.card1_free_for_specialist)
        })
        .collect();

    let loaded_eligible: Vec<&MachineProfile> = eligible
        .iter()
        .copied()
        .filter(|p| p.currently_loaded)
        .collect();
    let min_batch = registry.batch_swap_min_items.max(2);
    let batch_amortizes_swap = req.runtime.batch_job_items >= min_batch;
    let base_pool: &[&MachineProfile] = if !loaded_eligible.is_empty() && !batch_amortizes_swap {
        &loaded_eligible
    } else {
        &eligible
    };

    let tier_matched: Vec<&MachineProfile> = base_pool
        .iter()
        .copied()
        .filter(|p| p.supported_tiers.contains(&tier))
        .collect();
    let pool: &[&MachineProfile] = if tier_matched.is_empty() {
        base_pool
    } else {
        &tier_matched
    };

    let mut best_within_budget: Option<(&MachineProfile, TimeCostEstimate, bool, f64)> = None;
    let mut best_fallback: Option<(&MachineProfile, TimeCostEstimate, bool, f64)> = None;

    for &profile in pool {
        // Loaded status comes strictly from the profile's own residency (never assumed across machines).
        let is_loaded = profile.currently_loaded;
        let needs_swap = !is_loaded && profile.device_plane == DevicePlane::SyclMain;

        let cost = estimate_time_cost(
            profile,
            prompt_tokens,
            expected_out_tokens,
            req.runtime.cache_hit_likely && is_loaded,
            if profile.device_plane == DevicePlane::SyclMain {
                queue_ahead
            } else {
                queue.p2_bg
            },
            needs_swap,
        );

        let score = profile.quality_score / cost.est_total_s.max(0.1);

        if cost.est_ttft_s <= patience_s {
            let better = match best_within_budget {
                None => true,
                Some((_, _, _, cur_score)) => score > cur_score,
            };
            if better {
                best_within_budget = Some((profile, cost, needs_swap, score));
            }
        }
        let better_fb = match best_fallback {
            None => true,
            Some((_, cur_cost, _, _)) => cost.est_total_s < cur_cost.est_total_s,
        };
        if better_fb {
            best_fallback = Some((profile, cost, needs_swap, score));
        }
    }

    if let Some((profile, cost, needs_swap, _)) = best_within_budget.or(best_fallback) {
        let (action, swap_avoided) = if !needs_swap {
            match profile.device_plane {
                DevicePlane::CpuFast
                | DevicePlane::CpuEmbed
                | DevicePlane::CpuRerank
                | DevicePlane::Rock5bNpu => (SpecialistAction::InvokeCpu, true),
                DevicePlane::SyclCard1 => (SpecialistAction::InvokeCard1, true),
                DevicePlane::SyclMain => (SpecialistAction::StayOnLoaded, true),
            }
        } else if queue.p0_user > 0 || queue.swap_in_progress {
            // Defer swap while a P0 user turn is waiting or another swap is active.
            (SpecialistAction::DeferSwap, true)
        } else if req.runtime.batch_job_items >= min_batch {
            (SpecialistAction::HarnessSwapBatch, false)
        } else {
            (SpecialistAction::HarnessSwap, false)
        };

        return PlacementDecision {
            device_plane: profile.device_plane,
            target_machine_id: Some(profile.machine_id.clone()),
            target_profile_id: Some(profile.profile_id.clone()),
            specialist_action: action,
            swap_avoided,
            est_ttft_s: cost.est_ttft_s,
            est_total_s: cost.est_total_s,
        };
    }

    // Explicit fail-closed no-route result when no verified eligible machine/profile exists.
    PlacementDecision {
        device_plane: DevicePlane::SyclMain,
        target_machine_id: None,
        target_profile_id: None,
        specialist_action: SpecialistAction::NoEligibleTarget,
        swap_avoided: true,
        est_ttft_s: 0.0,
        est_total_s: 0.0,
    }
}
