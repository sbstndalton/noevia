//! Deterministic code-driven usage, measured-strength, and burn-rate autorouter
//! with private-search-first small-model tool picking (H39).
//!
//! Pure library module (zero external I/O, zero new dependencies, zero hard-coded
//! model names, zero randomness, zero LLM judgement). Every output struct derives
//! `Serialize` + `Deserialize` for direct display on screen.
//!
//! Hard invariants:
//! 1. **Privacy / Diary wall FIRST (fail closed):** if `diary_tainted`,
//!    `requires_privacy_local_only`, or `!allow_cloud`, ALL cloud candidates are
//!    eliminated and public web tools are stripped. If no local model exists,
//!    routing fails closed (`chosen_model_id = None`).
//! 2. **Hard quota ceiling (`<= 97.0%`) & burn-rate pacing:** any cloud provider
//!    with `used_pct >= hard_stop_pct` (clamped to `<= 97.0%`) is strictly blocked
//!    (`quota_hard_stop`). Providers burning faster than the even pace to reset
//!    (preserving `keep_reserve_pct`, default `3.0%`) are downgraded proportionally
//!    to `actual_burn_rate / ideal_even_pace_rate`. Never spends reset credits or
//!    paid extras.
//! 3. **Measured strength ranking:** weighted deterministic score combining
//!    measured task strength, safe remaining headroom, and pacing factor, with
//!    lexicographical `model_id` tie-breaking.
//! 4. **Private-search-first small-model tool picker:** local models `<= 14B`
//!    (or any model with `requires_private_search_first = true`) enforce
//!    `search_first_enforced = true` and `private_search_required = true`, place
//!    private local search tools first, and trim `selected_tools` to `<= 6`
//!    task-relevant tools.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// Hard usage ceiling across all cloud providers (never spend reset credits or paid extras).
pub const DEFAULT_HARD_STOP_PCT: f64 = 97.0;

/// Default reserve percentage retained before reset (`100.0 - 97.0 = 3.0%`).
pub const DEFAULT_KEEP_RESERVE_PCT: f64 = 3.0;

/// Parameter threshold (billions) at or below which local models enforce private-search-first.
pub const DEFAULT_SMALL_MODEL_MAX_PARAMS_B: f32 = 14.0;

/// Maximum number of tools handed to a small local model in a single turn.
pub const DEFAULT_SMALL_MODEL_TOOL_CAP: usize = 6;

/// Default deterministic weight for measured task strength.
pub const DEFAULT_STRENGTH_WEIGHT: f64 = 0.55;

/// Default deterministic weight for remaining safe quota headroom.
pub const DEFAULT_HEADROOM_WEIGHT: f64 = 0.25;

/// Default deterministic weight for burn-rate pacing safety.
pub const DEFAULT_PACING_WEIGHT: f64 = 0.20;

/// Default private local search tool injected when a small model lacks one.
pub const DEFAULT_LOCAL_SEARCH_TOOL: &str = "local_search";

/// Recognized private local search tools ordered by preference.
const PRIVATE_SEARCH_TOOLS: &[&str] = &[
    "local_search",
    "kiwix_search",
    "private_search",
    "rag_search",
    "offline_docs",
];

/// Public web tools stripped whenever a turn is privacy-locked / local-only
/// or routed to a small model with private-search-first enforced.
const PUBLIC_WEB_TOOL_TOKENS: &[&str] = &[
    "web_search",
    "websearch",
    "web_fetch",
    "webfetch",
    "brave_search",
    "google_search",
    "bing_search",
    "ddg_search",
    "duckduckgo",
    "searxng",
    "tavily",
    "exa_search",
    "perplexity",
    "internet_search",
    "browser_open",
    "open_url",
    "web_browse",
    "http_fetch",
    "curl_fetch",
    "url_fetch",
    "fetch_url",
];

fn default_hard_stop_pct() -> f64 {
    DEFAULT_HARD_STOP_PCT
}

fn round6(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let rounded = (value * 1_000_000.0).round() / 1_000_000.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

/// Task category used for measured model-strength lookup and tool shortlisting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Code,
    Review,
    Security,
    Chat,
    Research,
    Writing,
    ToolPick,
    Orchestrate,
}

/// Quota window snapshot for one provider (e.g. `5h` or `7d`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderWindowUsage {
    pub provider: String,
    pub window_name: String,
    pub used_pct: f64,
    pub resets_at_epoch_s: i64,
    pub observed_at_epoch_s: i64,
    pub burn_pct_per_hour: f64,
    #[serde(default = "default_hard_stop_pct")]
    pub hard_stop_pct: f64,
}

impl ProviderWindowUsage {
    /// Construct a usage window with the standing `97.0%` hard-stop default.
    #[must_use]
    pub fn new(
        provider: impl Into<String>,
        window_name: impl Into<String>,
        used_pct: f64,
        resets_at_epoch_s: i64,
        observed_at_epoch_s: i64,
        burn_pct_per_hour: f64,
    ) -> Self {
        Self {
            provider: provider.into(),
            window_name: window_name.into(),
            used_pct,
            resets_at_epoch_s,
            observed_at_epoch_s,
            burn_pct_per_hour,
            hard_stop_pct: DEFAULT_HARD_STOP_PCT,
        }
    }

    /// Effective hard stop, clamped so no caller can exceed `97.0%`.
    #[must_use]
    pub fn effective_hard_stop_pct(&self) -> f64 {
        if self.hard_stop_pct.is_finite() {
            self.hard_stop_pct.clamp(0.0, DEFAULT_HARD_STOP_PCT)
        } else {
            DEFAULT_HARD_STOP_PCT
        }
    }
}

/// Static + measured capability profile for a single candidate model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelProfile {
    pub model_id: String,
    pub provider: String,
    pub is_local: bool,
    pub param_billions: f32,
    pub strengths: BTreeMap<TaskKind, f64>,
    pub supports_tools: bool,
    pub requires_private_search_first: bool,
}

/// Inputs describing one routing decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingRequest {
    pub task_kind: TaskKind,
    pub requires_privacy_local_only: bool,
    pub diary_tainted: bool,
    pub allow_cloud: bool,
    pub now_epoch_s: i64,
    pub candidate_tools: Vec<String>,
}

/// Configuration for deterministic usage routing (default `enabled = false`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutingConfig {
    /// Feature gate flag for caller integration (default `false`, OFF-by-default).
    pub enabled: bool,
    /// Minimum quota percentage reserved before reset (default `3.0%`).
    pub keep_reserve_pct: f64,
    /// Max parameter count (billions) for automatic small-model private-search-first.
    pub small_model_max_params_b: f32,
    /// Max tool count passed to a small local model (capped at `<= 6`).
    pub small_model_tool_cap: usize,
    /// Weight applied to measured task strength (`0.0..=1.0`).
    pub strength_weight: f64,
    /// Weight applied to remaining safe quota headroom.
    pub headroom_weight: f64,
    /// Weight applied to burn-rate pacing safety.
    pub pacing_weight: f64,
}

impl Default for RoutingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            keep_reserve_pct: DEFAULT_KEEP_RESERVE_PCT,
            small_model_max_params_b: DEFAULT_SMALL_MODEL_MAX_PARAMS_B,
            small_model_tool_cap: DEFAULT_SMALL_MODEL_TOOL_CAP,
            strength_weight: DEFAULT_STRENGTH_WEIGHT,
            headroom_weight: DEFAULT_HEADROOM_WEIGHT,
            pacing_weight: DEFAULT_PACING_WEIGHT,
        }
    }
}

/// Human- and UI-readable pacing status for a candidate or final decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PacingStatus {
    LocalUnlimited,
    OnPace,
    Warm,
    Hot,
    ReserveBreach,
    HardStopped,
    UnknownQuota,
}

/// Structured reason code explaining the routing outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageReasonCode {
    SelectedLocalPrivacyWall,
    SelectedLocalFallbackQuota,
    SelectedBestStrengthAndPace,
    SelectedBestStrengthLocal,
    SelectedOnlyEligible,
    FailClosedNoLocalCandidate,
    FailClosedAllCandidatesBlocked,
}

/// Per-candidate deterministic score breakdown ready for UI rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateScore {
    pub model_id: String,
    pub provider: String,
    pub is_local: bool,
    pub eligible: bool,
    pub rejected_reason: Option<String>,
    pub pacing_status: PacingStatus,
    pub strength_score: f64,
    pub remaining_pct: f64,
    pub headroom_factor: f64,
    pub burn_pct_per_hour: f64,
    pub ideal_pace_pct_per_hour: f64,
    pub pace_ratio: f64,
    pub pacing_factor: f64,
    pub projected_used_at_reset_pct: f64,
    pub total_score: f64,
}

/// Result of deterministic tool selection for a chosen model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSelection {
    pub selected_tools: Vec<String>,
    pub search_first_enforced: bool,
    pub private_search_required: bool,
}

/// Final structured routing decision ready to display directly on screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutingDecision {
    pub chosen_model_id: Option<String>,
    pub provider: Option<String>,
    pub is_local: bool,
    pub reason_code: UsageReasonCode,
    pub explanation: String,
    pub score_breakdown: Vec<CandidateScore>,
    pub pacing_status: PacingStatus,
    pub selected_tools: Vec<String>,
    pub search_first_enforced: bool,
    pub private_search_required: bool,
}

/// Hard privacy / diary wall check — evaluated strictly before any quota or strength logic.
fn is_privacy_local_only(req: &RoutingRequest) -> bool {
    req.diary_tainted || req.requires_privacy_local_only || !req.allow_cloud
}

/// Hard quota ceiling check — never allows cloud traffic at or above `hard_stop_pct` (<= 97%).
fn is_quota_hard_stopped(used_pct: f64, hard_stop_pct: f64) -> bool {
    if !used_pct.is_finite() {
        return true;
    }
    let cap = if hard_stop_pct.is_finite() {
        hard_stop_pct.clamp(0.0, DEFAULT_HARD_STOP_PCT)
    } else {
        DEFAULT_HARD_STOP_PCT
    };
    used_pct >= cap
}

/// Small-model private-search-first predicate.
fn needs_private_search_first(model: &ModelProfile, max_params_b: f32) -> bool {
    if model.requires_private_search_first {
        return true;
    }
    model.is_local
        && model.param_billions.is_finite()
        && model.param_billions > 0.0
        && model.param_billions <= max_params_b
}

#[derive(Debug, Clone, Copy)]
struct QuotaEvaluation {
    hard_stopped: bool,
    pacing_status: PacingStatus,
    remaining_pct: f64,
    headroom_factor: f64,
    burn_pct_per_hour: f64,
    ideal_pace_pct_per_hour: f64,
    pace_ratio: f64,
    pacing_factor: f64,
    projected_used_at_reset_pct: f64,
}

fn eval_single_window(
    window: &ProviderWindowUsage,
    now_epoch_s: i64,
    keep_reserve_pct: f64,
) -> QuotaEvaluation {
    let cap = window.effective_hard_stop_pct();
    let reserve = if keep_reserve_pct.is_finite() {
        keep_reserve_pct.clamp(0.0, 50.0)
    } else {
        DEFAULT_KEEP_RESERVE_PCT
    };
    let effective_ceiling = (100.0 - reserve).clamp(0.0, cap);

    if is_quota_hard_stopped(window.used_pct, cap) || !window.burn_pct_per_hour.is_finite() {
        let clamped_used = if window.used_pct.is_finite() {
            window.used_pct.clamp(0.0, 100.0)
        } else {
            100.0
        };
        let burn = if window.burn_pct_per_hour.is_finite() {
            window.burn_pct_per_hour.max(0.0)
        } else {
            0.0
        };
        return QuotaEvaluation {
            hard_stopped: true,
            pacing_status: PacingStatus::HardStopped,
            remaining_pct: round6((100.0 - clamped_used).max(0.0)),
            headroom_factor: 0.0,
            burn_pct_per_hour: round6(burn),
            ideal_pace_pct_per_hour: 0.0,
            pace_ratio: 0.0,
            pacing_factor: 0.0,
            projected_used_at_reset_pct: round6(clamped_used),
        };
    }

    let used = window.used_pct.clamp(0.0, 100.0);
    let burn = window.burn_pct_per_hour.max(0.0);
    let remaining_pct = (100.0 - used).max(0.0);
    let remaining_safe = (effective_ceiling - used).max(0.0);
    let headroom_factor = if effective_ceiling > 0.0 {
        (remaining_safe / effective_ceiling).clamp(0.0, 1.0)
    } else {
        0.0
    };

    if window.resets_at_epoch_s <= now_epoch_s {
        // Window reset time has elapsed without a fresher reading: remain conservative.
        return QuotaEvaluation {
            hard_stopped: false,
            pacing_status: PacingStatus::UnknownQuota,
            remaining_pct: round6(remaining_pct),
            headroom_factor: round6(headroom_factor),
            burn_pct_per_hour: round6(burn),
            ideal_pace_pct_per_hour: 0.0,
            pace_ratio: 0.0,
            pacing_factor: 0.75,
            projected_used_at_reset_pct: round6(used),
        };
    }

    let seconds_left = window.resets_at_epoch_s.saturating_sub(now_epoch_s);
    let hours_left = (seconds_left as f64) / 3600.0;
    let projected_used = (used + burn * hours_left).min(1_000.0);
    let ideal_pace = remaining_safe / hours_left;

    if ideal_pace <= 0.0 {
        return QuotaEvaluation {
            hard_stopped: false,
            pacing_status: PacingStatus::ReserveBreach,
            remaining_pct: round6(remaining_pct),
            headroom_factor: 0.0,
            burn_pct_per_hour: round6(burn),
            ideal_pace_pct_per_hour: 0.0,
            pace_ratio: 100.0,
            pacing_factor: 0.02,
            projected_used_at_reset_pct: round6(projected_used),
        };
    }

    let pace_ratio = (burn / ideal_pace).min(100.0);
    let (pacing_status, pacing_factor) = if pace_ratio <= 1.0 {
        (PacingStatus::OnPace, 1.0)
    } else if projected_used > 100.0 {
        let penalized = (1.0 / (pace_ratio * 3.0)).clamp(0.02, 0.20);
        (PacingStatus::ReserveBreach, penalized)
    } else if pace_ratio <= 1.5 {
        let penalized = (1.0 / pace_ratio).clamp(0.50, 0.99);
        (PacingStatus::Warm, penalized)
    } else {
        let penalized = (1.0 / (pace_ratio * pace_ratio)).clamp(0.05, 0.67);
        (PacingStatus::Hot, penalized)
    };

    QuotaEvaluation {
        hard_stopped: false,
        pacing_status,
        remaining_pct: round6(remaining_pct),
        headroom_factor: round6(headroom_factor),
        burn_pct_per_hour: round6(burn),
        ideal_pace_pct_per_hour: round6(ideal_pace),
        pace_ratio: round6(pace_ratio),
        pacing_factor: round6(pacing_factor),
        projected_used_at_reset_pct: round6(projected_used),
    }
}

fn eval_provider_quota(
    provider: &str,
    usages: &[ProviderWindowUsage],
    now_epoch_s: i64,
    keep_reserve_pct: f64,
) -> QuotaEvaluation {
    let mut worst: Option<QuotaEvaluation> = None;
    for usage in usages {
        if !usage.provider.eq_ignore_ascii_case(provider) {
            continue;
        }
        let cur = eval_single_window(usage, now_epoch_s, keep_reserve_pct);
        worst = Some(match worst {
            None => cur,
            Some(prev) => {
                let cur_worse = if cur.hard_stopped != prev.hard_stopped {
                    cur.hard_stopped
                } else {
                    match cur.pacing_factor.total_cmp(&prev.pacing_factor) {
                        Ordering::Less => true,
                        Ordering::Greater => false,
                        Ordering::Equal => cur.headroom_factor < prev.headroom_factor,
                    }
                };
                if cur_worse {
                    cur
                } else {
                    prev
                }
            }
        });
    }

    worst.unwrap_or(QuotaEvaluation {
        hard_stopped: false,
        pacing_status: PacingStatus::UnknownQuota,
        remaining_pct: 100.0,
        headroom_factor: 0.50,
        burn_pct_per_hour: 0.0,
        ideal_pace_pct_per_hour: 0.0,
        pace_ratio: 0.0,
        pacing_factor: 0.50,
        projected_used_at_reset_pct: 0.0,
    })
}

fn is_private_search_tool(tool: &str) -> bool {
    let lower = tool.to_ascii_lowercase();
    PRIVATE_SEARCH_TOOLS.iter().any(|name| lower == *name)
}

fn is_public_web_tool(tool: &str) -> bool {
    let lower = tool.to_ascii_lowercase();
    PUBLIC_WEB_TOOL_TOKENS
        .iter()
        .any(|tok| lower.contains(tok))
}

fn tool_relevance_for_task(tool: &str, task_kind: TaskKind) -> u8 {
    let lower = tool.to_ascii_lowercase();
    if is_private_search_tool(&lower) {
        return 100;
    }
    let keywords: &[&str] = match task_kind {
        TaskKind::Code => &["file", "read", "edit", "write", "grep", "search", "git", "test", "shell", "code", "lsp"],
        TaskKind::Review => &["diff", "git", "read", "file", "grep", "search", "review", "lint", "test"],
        TaskKind::Security => &["scan", "audit", "diff", "read", "grep", "search", "sec", "vuln", "policy"],
        TaskKind::Chat => &["memory", "note", "search", "kb", "wiki", "calendar", "read"],
        TaskKind::Research => &["doc", "wiki", "kb", "read", "fetch", "index", "note", "search"],
        TaskKind::Writing => &["note", "doc", "read", "write", "file", "draft", "search", "edit"],
        TaskKind::ToolPick => &["tool", "registry", "schema", "list", "search", "index", "describe"],
        TaskKind::Orchestrate => &["task", "status", "queue", "route", "plan", "list", "search", "log"],
    };
    let mut score: u8 = 1;
    for (idx, kw) in keywords.iter().enumerate() {
        if lower.contains(kw) {
            let bonus = u8::try_from(keywords.len().saturating_sub(idx)).unwrap_or(1);
            score = score.saturating_add(bonus.saturating_mul(2));
        }
    }
    score
}

fn filter_tools_for_privacy(candidate_tools: &[String], privacy_local_only: bool) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for tool in candidate_tools {
        let trimmed = tool.trim();
        if trimmed.is_empty() {
            continue;
        }
        if privacy_local_only && is_public_web_tool(trimmed) {
            continue;
        }
        if seen.insert(trimmed.to_owned()) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

/// Select a focused tool shortlist for a model, enforcing private-search-first
/// and capping tool count (`<= 6`) for small local models (`<= 14B` or flagged).
#[must_use]
pub fn select_tools_for_small_model(
    model: &ModelProfile,
    task_kind: TaskKind,
    candidate_tools: &[String],
    max_tools: usize,
) -> ToolSelection {
    select_tools_with_threshold(
        model,
        task_kind,
        candidate_tools,
        max_tools,
        DEFAULT_SMALL_MODEL_MAX_PARAMS_B,
    )
}

fn select_tools_with_threshold(
    model: &ModelProfile,
    task_kind: TaskKind,
    candidate_tools: &[String],
    max_tools: usize,
    max_params_b: f32,
) -> ToolSelection {
    let enforce_search = needs_private_search_first(model, max_params_b);
    let mut seen = BTreeSet::new();
    let mut deduped = Vec::new();
    for tool in candidate_tools {
        let trimmed = tool.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
            deduped.push(trimmed.to_owned());
        }
    }

    if !model.supports_tools {
        return ToolSelection {
            selected_tools: Vec::new(),
            search_first_enforced: enforce_search,
            private_search_required: enforce_search,
        };
    }

    if !enforce_search {
        return ToolSelection {
            selected_tools: deduped,
            search_first_enforced: false,
            private_search_required: false,
        };
    }

    let cap = max_tools.min(DEFAULT_SMALL_MODEL_TOOL_CAP);
    if cap == 0 {
        return ToolSelection {
            selected_tools: Vec::new(),
            search_first_enforced: true,
            private_search_required: true,
        };
    }

    // Collect private search tools first in canonical priority order.
    let mut private_tools: Vec<String> = Vec::new();
    for preferred in PRIVATE_SEARCH_TOOLS {
        if let Some(found) = deduped
            .iter()
            .find(|t| t.eq_ignore_ascii_case(preferred))
        {
            private_tools.push(found.clone());
        }
    }
    if private_tools.is_empty() {
        private_tools.push(DEFAULT_LOCAL_SEARCH_TOOL.to_owned());
    }

    // Rank remaining tools deterministically by task relevance, then lexicographical name.
    // Whenever private-search-first is enforced, strip all public web/egress tools before scoring.
    let mut others: Vec<(u8, String)> = deduped
        .into_iter()
        .filter(|t| !is_private_search_tool(t) && !is_public_web_tool(t))
        .map(|t| (tool_relevance_for_task(&t, task_kind), t))
        .collect();
    others.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let mut selected = Vec::with_capacity(cap);
    let mut added = BTreeSet::new();
    for tool in private_tools {
        if selected.len() >= cap {
            break;
        }
        if added.insert(tool.clone()) {
            selected.push(tool);
        }
    }
    for (_score, tool) in others {
        if selected.len() >= cap {
            break;
        }
        if added.insert(tool.clone()) {
            selected.push(tool);
        }
    }

    ToolSelection {
        selected_tools: selected,
        search_first_enforced: true,
        private_search_required: true,
    }
}

/// Deterministic code-driven routing using default thresholds (`97%` hard stop, `3%` reserve, `<= 14B` search-first, `<= 6` tools).
#[must_use]
pub fn route_deterministic(
    req: &RoutingRequest,
    candidates: &[ModelProfile],
    usages: &[ProviderWindowUsage],
) -> RoutingDecision {
    route_deterministic_with_config(req, candidates, usages, &RoutingConfig::default())
}

/// Deterministic code-driven routing with caller-supplied weights and caps.
#[must_use]
pub fn route_deterministic_with_config(
    req: &RoutingRequest,
    candidates: &[ModelProfile],
    usages: &[ProviderWindowUsage],
    cfg: &RoutingConfig,
) -> RoutingDecision {
    let privacy_local_only = is_privacy_local_only(req);
    let tool_pool = filter_tools_for_privacy(&req.candidate_tools, privacy_local_only);

    let w_strength = if cfg.strength_weight.is_finite() {
        cfg.strength_weight.max(0.0)
    } else {
        DEFAULT_STRENGTH_WEIGHT
    };
    let w_headroom = if cfg.headroom_weight.is_finite() {
        cfg.headroom_weight.max(0.0)
    } else {
        DEFAULT_HEADROOM_WEIGHT
    };
    let w_pacing = if cfg.pacing_weight.is_finite() {
        cfg.pacing_weight.max(0.0)
    } else {
        DEFAULT_PACING_WEIGHT
    };

    let mut cloud_hard_stopped_count: usize = 0;
    let mut indexed: Vec<(usize, CandidateScore)> = Vec::with_capacity(candidates.len());

    for (idx, model) in candidates.iter().enumerate() {
        let strength = model
            .strengths
            .get(&req.task_kind)
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);

        if privacy_local_only && !model.is_local {
            indexed.push((
                idx,
                CandidateScore {
                    model_id: model.model_id.clone(),
                    provider: model.provider.clone(),
                    is_local: false,
                    eligible: false,
                    rejected_reason: Some("privacy_local_only".to_owned()),
                    pacing_status: PacingStatus::UnknownQuota,
                    strength_score: round6(strength),
                    remaining_pct: 0.0,
                    headroom_factor: 0.0,
                    burn_pct_per_hour: 0.0,
                    ideal_pace_pct_per_hour: 0.0,
                    pace_ratio: 0.0,
                    pacing_factor: 0.0,
                    projected_used_at_reset_pct: 0.0,
                    total_score: 0.0,
                },
            ));
            continue;
        }

        if model.is_local {
            let total_score = round6(w_strength * strength + w_headroom + w_pacing);
            indexed.push((
                idx,
                CandidateScore {
                    model_id: model.model_id.clone(),
                    provider: model.provider.clone(),
                    is_local: true,
                    eligible: true,
                    rejected_reason: None,
                    pacing_status: PacingStatus::LocalUnlimited,
                    strength_score: round6(strength),
                    remaining_pct: 100.0,
                    headroom_factor: 1.0,
                    burn_pct_per_hour: 0.0,
                    ideal_pace_pct_per_hour: 0.0,
                    pace_ratio: 0.0,
                    pacing_factor: 1.0,
                    projected_used_at_reset_pct: 0.0,
                    total_score,
                },
            ));
            continue;
        }

        let quota = eval_provider_quota(&model.provider, usages, req.now_epoch_s, cfg.keep_reserve_pct);
        if quota.hard_stopped {
            cloud_hard_stopped_count = cloud_hard_stopped_count.saturating_add(1);
            indexed.push((
                idx,
                CandidateScore {
                    model_id: model.model_id.clone(),
                    provider: model.provider.clone(),
                    is_local: false,
                    eligible: false,
                    rejected_reason: Some("quota_hard_stop".to_owned()),
                    pacing_status: PacingStatus::HardStopped,
                    strength_score: round6(strength),
                    remaining_pct: quota.remaining_pct,
                    headroom_factor: 0.0,
                    burn_pct_per_hour: quota.burn_pct_per_hour,
                    ideal_pace_pct_per_hour: 0.0,
                    pace_ratio: 0.0,
                    pacing_factor: 0.0,
                    projected_used_at_reset_pct: quota.projected_used_at_reset_pct,
                    total_score: 0.0,
                },
            ));
            continue;
        }

        let total_score = round6(
            w_strength * strength
                + w_headroom * quota.headroom_factor
                + w_pacing * quota.pacing_factor,
        );
        indexed.push((
            idx,
            CandidateScore {
                model_id: model.model_id.clone(),
                provider: model.provider.clone(),
                is_local: false,
                eligible: true,
                rejected_reason: None,
                pacing_status: quota.pacing_status,
                strength_score: round6(strength),
                remaining_pct: quota.remaining_pct,
                headroom_factor: quota.headroom_factor,
                burn_pct_per_hour: quota.burn_pct_per_hour,
                ideal_pace_pct_per_hour: quota.ideal_pace_pct_per_hour,
                pace_ratio: quota.pace_ratio,
                pacing_factor: quota.pacing_factor,
                projected_used_at_reset_pct: quota.projected_used_at_reset_pct,
                total_score,
            },
        ));
    }

    // Deterministic order: eligible first, highest total_score, lexicographical model_id tie-break,
    // then original candidate index so duplicate model_ids resolve deterministically.
    indexed.sort_by(|a, b| {
        b.1.eligible
            .cmp(&a.1.eligible)
            .then_with(|| b.1.total_score.total_cmp(&a.1.total_score))
            .then_with(|| a.1.model_id.cmp(&b.1.model_id))
            .then_with(|| a.0.cmp(&b.0))
    });

    let eligible_count = indexed.iter().filter(|(_, c)| c.eligible).count();
    let winner_idx = indexed
        .first()
        .filter(|(_, c)| c.eligible)
        .map(|(idx, _)| *idx);
    let breakdown: Vec<CandidateScore> = indexed.into_iter().map(|(_, c)| c).collect();
    let (Some(winner_idx), Some(winner_score)) =
        (winner_idx, breakdown.first().filter(|c| c.eligible))
    else {
        let (reason_code, explanation) = if privacy_local_only {
            (
                UsageReasonCode::FailClosedNoLocalCandidate,
                "Privacy/local-only wall eliminated all cloud models and no local candidate is available; failed closed.".to_owned(),
            )
        } else {
            (
                UsageReasonCode::FailClosedAllCandidatesBlocked,
                "No eligible model candidates remain after quota hard-stop enforcement; failed closed.".to_owned(),
            )
        };
        return RoutingDecision {
            chosen_model_id: None,
            provider: None,
            is_local: privacy_local_only,
            reason_code,
            explanation,
            score_breakdown: breakdown,
            pacing_status: if cloud_hard_stopped_count > 0 {
                PacingStatus::HardStopped
            } else {
                PacingStatus::UnknownQuota
            },
            selected_tools: Vec::new(),
            search_first_enforced: privacy_local_only,
            private_search_required: privacy_local_only,
        };
    };

    let Some(winner_model) = candidates.get(winner_idx) else {
        return RoutingDecision {
            chosen_model_id: None,
            provider: None,
            is_local: privacy_local_only,
            reason_code: UsageReasonCode::FailClosedAllCandidatesBlocked,
            explanation: "Internal candidate lookup mismatch; failed closed.".to_owned(),
            score_breakdown: breakdown,
            pacing_status: PacingStatus::UnknownQuota,
            selected_tools: Vec::new(),
            search_first_enforced: privacy_local_only,
            private_search_required: privacy_local_only,
        };
    };

    let tool_sel = select_tools_with_threshold(
        winner_model,
        req.task_kind,
        &tool_pool,
        cfg.small_model_tool_cap.min(DEFAULT_SMALL_MODEL_TOOL_CAP),
        cfg.small_model_max_params_b,
    );

    let (reason_code, explanation) = if privacy_local_only {
        (
            UsageReasonCode::SelectedLocalPrivacyWall,
            format!(
                "Privacy/local-only wall active; selected local model '{}' (score {:.4}).",
                winner_score.model_id, winner_score.total_score
            ),
        )
    } else if winner_score.is_local && cloud_hard_stopped_count > 0 {
        (
            UsageReasonCode::SelectedLocalFallbackQuota,
            format!(
                "Cloud quota hard-stop blocked {} candidate(s); fell back to local model '{}' (score {:.4}).",
                cloud_hard_stopped_count, winner_score.model_id, winner_score.total_score
            ),
        )
    } else if eligible_count == 1 {
        (
            UsageReasonCode::SelectedOnlyEligible,
            format!(
                "Only eligible candidate '{}' selected (score {:.4}).",
                winner_score.model_id, winner_score.total_score
            ),
        )
    } else if winner_score.is_local {
        (
            UsageReasonCode::SelectedBestStrengthLocal,
            format!(
                "Local model '{}' led deterministic score ({:.4}) with unlimited quota.",
                winner_score.model_id, winner_score.total_score
            ),
        )
    } else {
        (
            UsageReasonCode::SelectedBestStrengthAndPace,
            format!(
                "Selected '{}' on '{}' (score {:.4}, remaining {:.1}%, pace_ratio {:.2}x).",
                winner_score.model_id,
                winner_score.provider,
                winner_score.total_score,
                winner_score.remaining_pct,
                winner_score.pace_ratio
            ),
        )
    };

    let chosen_model_id = winner_score.model_id.clone();
    let provider = winner_score.provider.clone();
    let is_local = winner_score.is_local;
    let pacing_status = winner_score.pacing_status;

    RoutingDecision {
        chosen_model_id: Some(chosen_model_id),
        provider: Some(provider),
        is_local,
        reason_code,
        explanation,
        score_breakdown: breakdown,
        pacing_status,
        selected_tools: tool_sel.selected_tools,
        search_first_enforced: tool_sel.search_first_enforced,
        private_search_required: tool_sel.private_search_required,
    }
}

/// Convert a Gregorian calendar date to days since Unix epoch (`1970-01-01`).
/// Standard civil-date integer formula (no external crate required).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let m = i64::from(month);
    let d = i64::from(day);
    let y = if m <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400; // [0, 399]
    let mp = if m > 2 { m - 3 } else { m + 9 }; // [0, 11]
    let doy = (153 * mp + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146_097 + doe - 719_468
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn parse_ascii_u32(input: &str) -> Option<u32> {
    if input.is_empty() || !input.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    input.parse::<u32>().ok()
}

/// Parse an RFC-3339 / ISO-8601 UTC (or numeric offset) timestamp into Unix epoch seconds.
/// Accepts optional fractional seconds (e.g. `2026-12-08T14:18:11.633000Z`).
#[must_use]
pub fn parse_rfc3339_epoch_s(ts: &str) -> Option<i64> {
    let s = ts.trim();
    let (date_part, rest) = s.split_once('T')?;
    let mut date_it = date_part.split('-');
    let year_s = date_it.next()?;
    let month_s = date_it.next()?;
    let day_s = date_it.next()?;
    if date_it.next().is_some() || year_s.len() != 4 || month_s.len() != 2 || day_s.len() != 2 {
        return None;
    }
    let year = i64::from(parse_ascii_u32(year_s)?);
    let month = parse_ascii_u32(month_s)?;
    let day = parse_ascii_u32(day_s)?;
    let dim = days_in_month(year, month);
    if dim == 0 || day == 0 || day > dim {
        return None;
    }

    let (time_and_frac, offset_s): (&str, i64) = if let Some(stripped) = rest.strip_suffix('Z') {
        (stripped, 0)
    } else if let Some(stripped) = rest.strip_suffix('z') {
        (stripped, 0)
    } else if let Some((t_part, off_part)) = rest.rsplit_once('+') {
        let (hh_s, mm_s) = off_part.split_once(':')?;
        let hh = i64::from(parse_ascii_u32(hh_s)?);
        let mm = i64::from(parse_ascii_u32(mm_s)?);
        if hh > 23 || mm > 59 {
            return None;
        }
        (t_part, hh * 3600 + mm * 60)
    } else if let Some((t_part, off_part)) = rest.rsplit_once('-') {
        let (hh_s, mm_s) = off_part.split_once(':')?;
        let hh = i64::from(parse_ascii_u32(hh_s)?);
        let mm = i64::from(parse_ascii_u32(mm_s)?);
        if hh > 23 || mm > 59 {
            return None;
        }
        (t_part, -(hh * 3600 + mm * 60))
    } else {
        return None;
    };

    let time_part = match time_and_frac.split_once('.') {
        Some((t, frac)) => {
            if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            t
        }
        None => time_and_frac,
    };

    let mut time_it = time_part.split(':');
    let hour_s = time_it.next()?;
    let min_s = time_it.next()?;
    let sec_s = time_it.next()?;
    if time_it.next().is_some() || hour_s.len() != 2 || min_s.len() != 2 || sec_s.len() != 2 {
        return None;
    }
    let hour = i64::from(parse_ascii_u32(hour_s)?);
    let min = i64::from(parse_ascii_u32(min_s)?);
    let sec = i64::from(parse_ascii_u32(sec_s)?);
    if hour > 23 || min > 59 || sec > 60 {
        return None;
    }

    let days = days_from_civil(year, month, day);
    let local_s = days
        .checked_mul(86_400)?
        .checked_add(hour * 3600 + min * 60 + sec)?;
    local_s.checked_sub(offset_s)
}

#[derive(Debug, Clone)]
struct ParsedReading {
    provider: String,
    window_name: String,
    used_pct: f64,
    resets_at_epoch_s: i64,
    observed_at_epoch_s: i64,
}

fn parse_single_reading_line(line: &str) -> Option<ParsedReading> {
    let obj: Value = serde_json::from_str(line).ok()?;
    if obj.get("kind").and_then(Value::as_str) != Some("reading") {
        return None;
    }
    // Strictly require scope == null (ignore scoped sub-limits).
    if !obj.get("scope").is_some_and(Value::is_null) {
        return None;
    }
    if obj.get("status").and_then(Value::as_str) != Some("ok") {
        return None;
    }
    let provider = obj.get("provider").and_then(Value::as_str)?.trim();
    let window_name = obj.get("window").and_then(Value::as_str)?.trim();
    if provider.is_empty() || window_name.is_empty() {
        return None;
    }
    let used_pct = obj.get("used_pct").and_then(Value::as_f64)?;
    if !used_pct.is_finite() || !(0.0..=100.0).contains(&used_pct) {
        return None;
    }
    let observed_at_str = obj.get("observed_at").and_then(Value::as_str)?;
    let observed_at_epoch_s = parse_rfc3339_epoch_s(observed_at_str)?;

    let resets_at_epoch_s = match obj.get("resets_at") {
        Some(Value::String(s)) => parse_rfc3339_epoch_s(s)?,
        Some(Value::Null) | None => {
            let mins = obj
                .get("window_minutes")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if mins > 0 {
                observed_at_epoch_s.saturating_add(mins.saturating_mul(60))
            } else {
                0
            }
        }
        Some(_) => return None,
    };

    Some(ParsedReading {
        provider: provider.to_owned(),
        window_name: window_name.to_owned(),
        used_pct,
        resets_at_epoch_s,
        observed_at_epoch_s,
    })
}

/// Parse `usage-mac.jsonl` lines keeping only `kind == "reading"`, `scope == null`,
/// and `status == "ok"`. Computes burn rate (`pct/hr`) from consecutive readings for
/// each `(provider, window)` pair and cleanly resets burn rate to `0.0` whenever
/// `resets_at` changes across a window rollover.
#[must_use]
pub fn parse_usage_jsonl_scope_null(jsonl: &str) -> Vec<ProviderWindowUsage> {
    let mut grouped: BTreeMap<(String, String), Vec<ParsedReading>> = BTreeMap::new();
    for line in jsonl.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(reading) = parse_single_reading_line(trimmed) {
            grouped
                .entry((reading.provider.clone(), reading.window_name.clone()))
                .or_default()
                .push(reading);
        }
    }

    let mut out = Vec::with_capacity(grouped.len());
    for ((provider, window_name), mut readings) in grouped {
        readings.sort_by_key(|r| (r.observed_at_epoch_s, r.resets_at_epoch_s));
        let Some(latest) = readings.last() else {
            continue;
        };

        let mut burn_pct_per_hour = 0.0;
        let mut prev_opt: Option<&ParsedReading> = None;
        for curr in &readings {
            if let Some(prev) = prev_opt {
                if curr.resets_at_epoch_s != prev.resets_at_epoch_s {
                    // Cleanly reset burn rate across window rollover.
                    burn_pct_per_hour = 0.0;
                } else {
                    let dt_s = curr.observed_at_epoch_s.saturating_sub(prev.observed_at_epoch_s);
                    if dt_s > 0 {
                        let delta_pct = (curr.used_pct - prev.used_pct).max(0.0);
                        burn_pct_per_hour = delta_pct / ((dt_s as f64) / 3600.0);
                    }
                }
            }
            prev_opt = Some(curr);
        }

        out.push(ProviderWindowUsage {
            provider,
            window_name,
            used_pct: round6(latest.used_pct),
            resets_at_epoch_s: latest.resets_at_epoch_s,
            observed_at_epoch_s: latest.observed_at_epoch_s,
            burn_pct_per_hour: round6(burn_pct_per_hour),
            hard_stop_pct: DEFAULT_HARD_STOP_PCT,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_model(
        id: &str,
        provider: &str,
        is_local: bool,
        param_b: f32,
        task_strengths: &[(TaskKind, f64)],
        supports_tools: bool,
        requires_private_search_first: bool,
    ) -> ModelProfile {
        let mut strengths = BTreeMap::new();
        for (k, v) in task_strengths {
            strengths.insert(*k, *v);
        }
        ModelProfile {
            model_id: id.to_owned(),
            provider: provider.to_owned(),
            is_local,
            param_billions: param_b,
            strengths,
            supports_tools,
            requires_private_search_first,
        }
    }

    fn mk_req(task_kind: TaskKind, now_epoch_s: i64) -> RoutingRequest {
        RoutingRequest {
            task_kind,
            requires_privacy_local_only: false,
            diary_tainted: false,
            allow_cloud: true,
            now_epoch_s,
            candidate_tools: Vec::new(),
        }
    }

    fn score_of<'a>(decision: &'a RoutingDecision, id: &str) -> Option<&'a CandidateScore> {
        decision.score_breakdown.iter().find(|s| s.model_id == id)
    }

    #[test]
    fn hard_stop_at_97pct_blocks_cloud_provider() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-a", "prov_a", false, 0.0, &[(TaskKind::Code, 0.99)], true, false),
            mk_model("cloud-b", "prov_b", false, 0.0, &[(TaskKind::Code, 0.80)], true, false),
        ];
        let usages = vec![
            ProviderWindowUsage::new("prov_a", "7d", 97.0, now + 86_400, now, 1.0),
            ProviderWindowUsage::new("prov_b", "7d", 25.0, now + 86_400, now, 0.5),
        ];
        let dec = route_deterministic(&mk_req(TaskKind::Code, now), &models, &usages);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("cloud-b"));
        assert_eq!(dec.provider.as_deref(), Some("prov_b"));
        let blocked = score_of(&dec, "cloud-a");
        assert!(blocked.is_some_and(|s| !s.eligible
            && s.rejected_reason.as_deref() == Some("quota_hard_stop")
            && s.pacing_status == PacingStatus::HardStopped));
    }

    #[test]
    fn hard_stop_above_97pct_falls_back_to_local() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-a", "prov_a", false, 0.0, &[(TaskKind::Chat, 0.98)], true, false),
            mk_model("local-9b", "local", true, 9.0, &[(TaskKind::Chat, 0.72)], true, false),
        ];
        let usages = vec![ProviderWindowUsage::new(
            "prov_a",
            "7d",
            98.4,
            now + 10_000,
            now,
            2.0,
        )];
        let dec = route_deterministic(&mk_req(TaskKind::Chat, now), &models, &usages);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("local-9b"));
        assert!(dec.is_local);
        assert_eq!(dec.reason_code, UsageReasonCode::SelectedLocalFallbackQuota);
        assert_eq!(dec.pacing_status, PacingStatus::LocalUnlimited);
    }

    #[test]
    fn hard_stop_custom_stricter_limit_enforced_and_cannot_exceed_97() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-strict", "prov_s", false, 0.0, &[(TaskKind::Code, 0.95)], true, false),
            mk_model("cloud-loose", "prov_l", false, 0.0, &[(TaskKind::Code, 0.95)], true, false),
            mk_model("cloud-ok", "prov_ok", false, 0.0, &[(TaskKind::Code, 0.70)], true, false),
        ];
        let mut strict_u = ProviderWindowUsage::new("prov_s", "5h", 80.0, now + 18_000, now, 0.2);
        strict_u.hard_stop_pct = 80.0;
        let mut loose_u = ProviderWindowUsage::new("prov_l", "5h", 97.1, now + 18_000, now, 0.2);
        loose_u.hard_stop_pct = 99.9; // Must still clamp to 97.0%.
        let ok_u = ProviderWindowUsage::new("prov_ok", "5h", 10.0, now + 18_000, now, 0.2);
        let dec = route_deterministic(&mk_req(TaskKind::Code, now), &models, &[strict_u, loose_u, ok_u]);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("cloud-ok"));
        assert!(score_of(&dec, "cloud-strict").is_some_and(|s| !s.eligible));
        assert!(score_of(&dec, "cloud-loose").is_some_and(|s| !s.eligible));
    }

    #[test]
    fn hard_stop_on_any_window_blocks_provider() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-a", "prov_a", false, 0.0, &[(TaskKind::Review, 0.95)], true, false),
            mk_model("cloud-b", "prov_b", false, 0.0, &[(TaskKind::Review, 0.75)], true, false),
        ];
        let usages = vec![
            ProviderWindowUsage::new("prov_a", "5h", 12.0, now + 18_000, now, 0.1),
            ProviderWindowUsage::new("prov_a", "7d", 97.2, now + 86_400, now, 0.1),
            ProviderWindowUsage::new("prov_b", "7d", 20.0, now + 86_400, now, 0.1),
        ];
        let dec = route_deterministic(&mk_req(TaskKind::Review, now), &models, &usages);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("cloud-b"));
        assert!(score_of(&dec, "cloud-a").is_some_and(|s| !s.eligible));
    }

    #[test]
    fn high_burn_rate_downgrades_hot_provider_for_evenly_paced_provider() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-hot", "prov_hot", false, 0.0, &[(TaskKind::Code, 0.90)], true, false),
            mk_model("cloud-even", "prov_even", false, 0.0, &[(TaskKind::Code, 0.80)], true, false),
        ];
        let usages = vec![
            ProviderWindowUsage::new("prov_hot", "5h", 40.0, now + 36_000, now, 10.0),
            ProviderWindowUsage::new("prov_even", "5h", 40.0, now + 36_000, now, 2.0),
        ];
        let dec = route_deterministic(&mk_req(TaskKind::Code, now), &models, &usages);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("cloud-even"));
        assert_eq!(dec.pacing_status, PacingStatus::OnPace);
        let hot = score_of(&dec, "cloud-hot");
        assert!(hot.is_some_and(|s| s.pacing_status == PacingStatus::ReserveBreach
            && s.pace_ratio > 1.5
            && s.pacing_factor < 0.25));
    }

    #[test]
    fn high_burn_rate_warm_penalty_is_proportional() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-warm", "prov_w", false, 0.0, &[(TaskKind::Research, 0.85)], true, false),
        ];
        // 50% used, 47% safe headroom left, 10h left -> ideal pace = 4.7%/hr.
        // Burn 5.0%/hr -> pace_ratio = ~1.0638, projected = 100.0% (Warm, not ReserveBreach).
        let usages = vec![ProviderWindowUsage::new(
            "prov_w",
            "7d",
            50.0,
            now + 36_000,
            now,
            5.0,
        )];
        let dec = route_deterministic(&mk_req(TaskKind::Research, now), &models, &usages);
        let w = score_of(&dec, "cloud-warm");
        assert!(w.is_some_and(|s| s.pacing_status == PacingStatus::Warm
            && s.pacing_factor > 0.90
            && s.pacing_factor < 1.0));
    }

    #[test]
    fn diary_tainted_eliminates_all_cloud_and_picks_local() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-top", "prov_top", false, 0.0, &[(TaskKind::Writing, 1.0)], true, false),
            mk_model("local-small", "local", true, 9.0, &[(TaskKind::Writing, 0.5)], true, false),
        ];
        let usages = vec![ProviderWindowUsage::new("prov_top", "7d", 0.0, now + 86_400, now, 0.0)];
        let mut req = mk_req(TaskKind::Writing, now);
        req.diary_tainted = true;
        let dec = route_deterministic(&req, &models, &usages);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("local-small"));
        assert!(dec.is_local);
        assert_eq!(dec.reason_code, UsageReasonCode::SelectedLocalPrivacyWall);
        let cloud = score_of(&dec, "cloud-top");
        assert!(cloud.is_some_and(|s| !s.eligible
            && s.rejected_reason.as_deref() == Some("privacy_local_only")));
    }

    #[test]
    fn diary_tainted_fails_closed_when_no_local_exists() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-top", "prov_top", false, 0.0, &[(TaskKind::Writing, 1.0)], true, false),
        ];
        let usages = vec![ProviderWindowUsage::new("prov_top", "7d", 0.0, now + 86_400, now, 0.0)];
        let mut req = mk_req(TaskKind::Writing, now);
        req.diary_tainted = true;
        let dec = route_deterministic(&req, &models, &usages);
        assert_eq!(dec.chosen_model_id, None);
        assert_eq!(dec.provider, None);
        assert!(dec.is_local);
        assert_eq!(dec.reason_code, UsageReasonCode::FailClosedNoLocalCandidate);
        assert!(dec.search_first_enforced);
        assert!(dec.private_search_required);
    }

    #[test]
    fn requires_privacy_local_only_eliminates_all_cloud_even_when_allow_cloud_true() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-a", "prov_a", false, 0.0, &[(TaskKind::Security, 0.99)], true, false),
            mk_model("local-sec", "local", true, 32.0, &[(TaskKind::Security, 0.7)], true, false),
        ];
        let mut req = mk_req(TaskKind::Security, now);
        req.requires_privacy_local_only = true;
        req.allow_cloud = true;
        let dec = route_deterministic(&req, &models, &[]);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("local-sec"));
        assert!(score_of(&dec, "cloud-a").is_some_and(|s| !s.eligible
            && s.rejected_reason.as_deref() == Some("privacy_local_only")));
    }

    #[test]
    fn allow_cloud_false_eliminates_all_cloud_and_fails_closed_without_local() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-a", "prov_a", false, 0.0, &[(TaskKind::Code, 0.95)], true, false),
        ];
        let mut req = mk_req(TaskKind::Code, now);
        req.allow_cloud = false;
        let dec = route_deterministic(&req, &models, &[]);
        assert_eq!(dec.chosen_model_id, None);
        assert_eq!(dec.reason_code, UsageReasonCode::FailClosedNoLocalCandidate);
    }

    #[test]
    fn privacy_local_only_strips_public_web_tools_from_selection() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("local-9b", "local", true, 9.0, &[(TaskKind::Research, 0.8)], true, false),
        ];
        let mut req = mk_req(TaskKind::Research, now);
        req.diary_tainted = true;
        req.candidate_tools = vec![
            "web_search".to_owned(),
            "google_search".to_owned(),
            "brave_search".to_owned(),
            "kiwix_search".to_owned(),
            "read_note".to_owned(),
        ];
        let dec = route_deterministic(&req, &models, &[]);
        assert!(dec.selected_tools.iter().all(|t| !is_public_web_tool(t)));
        assert_eq!(dec.selected_tools.first().map(String::as_str), Some("kiwix_search"));
    }

    #[test]
    fn measured_strength_wins_when_two_providers_healthy_and_paced() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-strong", "prov_a", false, 0.0, &[(TaskKind::Security, 0.95)], true, false),
            mk_model("cloud-weak", "prov_b", false, 0.0, &[(TaskKind::Security, 0.65)], true, false),
        ];
        let usages = vec![
            ProviderWindowUsage::new("prov_a", "7d", 20.0, now + 86_400, now, 0.2),
            ProviderWindowUsage::new("prov_b", "7d", 18.0, now + 86_400, now, 0.2),
        ];
        let dec = route_deterministic(&mk_req(TaskKind::Security, now), &models, &usages);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("cloud-strong"));
        assert_eq!(dec.reason_code, UsageReasonCode::SelectedBestStrengthAndPace);
    }

    #[test]
    fn local_model_has_unlimited_quota_and_zero_burn_penalty() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("local-32b", "local", true, 32.0, &[(TaskKind::Code, 0.85)], true, false),
        ];
        // Even if a bogus usage entry exists matching provider "local", local is infinite.
        let usages = vec![ProviderWindowUsage::new("local", "7d", 99.9, now + 1_000, now, 50.0)];
        let dec = route_deterministic(&mk_req(TaskKind::Code, now), &models, &usages);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("local-32b"));
        let s = score_of(&dec, "local-32b");
        assert!(s.is_some_and(|c| c.pacing_status == PacingStatus::LocalUnlimited
            && c.remaining_pct == 100.0
            && c.pacing_factor == 1.0
            && c.burn_pct_per_hour == 0.0));
    }

    #[test]
    fn unknown_cloud_quota_receives_cautious_factor_not_unlimited() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-unmetered", "prov_u", false, 0.0, &[(TaskKind::Code, 0.85)], true, false),
            mk_model("cloud-known", "prov_k", false, 0.0, &[(TaskKind::Code, 0.85)], true, false),
        ];
        let usages = vec![ProviderWindowUsage::new("prov_k", "7d", 10.0, now + 86_400, now, 0.1)];
        let dec = route_deterministic(&mk_req(TaskKind::Code, now), &models, &usages);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("cloud-known"));
        assert!(score_of(&dec, "cloud-unmetered")
            .is_some_and(|c| c.pacing_status == PacingStatus::UnknownQuota && c.pacing_factor < 1.0));
    }

    #[test]
    fn expired_window_reading_stays_conservative() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-stale", "prov_st", false, 0.0, &[(TaskKind::Chat, 0.85)], true, false),
        ];
        let usages = vec![ProviderWindowUsage::new("prov_st", "5h", 40.0, now - 60, now - 3_600, 1.0)];
        let dec = route_deterministic(&mk_req(TaskKind::Chat, now), &models, &usages);
        assert!(score_of(&dec, "cloud-stale")
            .is_some_and(|c| c.pacing_status == PacingStatus::UnknownQuota && c.pacing_factor == 0.75));
    }

    #[test]
    fn small_local_model_enforces_private_search_first_and_caps_tools() {
        let model = mk_model("local-9b", "local", true, 9.0, &[(TaskKind::Code, 0.8)], true, false);
        let tools: Vec<String> = [
            "read_file",
            "write_file",
            "edit_file",
            "git_diff",
            "grep_code",
            "run_test",
            "shell_exec",
            "kiwix_search",
            "local_search",
            "list_dir",
            "stat_file",
            "rename_file",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let sel = select_tools_for_small_model(&model, TaskKind::Code, &tools, 10);
        assert!(sel.search_first_enforced);
        assert!(sel.private_search_required);
        assert_eq!(sel.selected_tools.len(), 6);
        assert_eq!(sel.selected_tools.first().map(String::as_str), Some("local_search"));
        assert_eq!(sel.selected_tools.get(1).map(String::as_str), Some("kiwix_search"));
    }

    #[test]
    fn small_local_model_injects_local_search_when_missing_from_candidates() {
        let model = mk_model("local-8b", "local", true, 8.0, &[(TaskKind::Research, 0.7)], true, false);
        let tools = vec!["read_note".to_owned(), "list_notes".to_owned()];
        let sel = select_tools_for_small_model(&model, TaskKind::Research, &tools, 6);
        assert!(sel.search_first_enforced);
        assert!(sel.private_search_required);
        assert_eq!(sel.selected_tools.first().map(String::as_str), Some("local_search"));
        assert_eq!(sel.selected_tools.len(), 3);
    }

    #[test]
    fn small_local_model_14b_boundary_enforces_search_first_while_32b_does_not() {
        let m14 = mk_model("local-14b", "local", true, 14.0, &[(TaskKind::Chat, 0.8)], true, false);
        let m32 = mk_model("local-32b", "local", true, 32.0, &[(TaskKind::Chat, 0.9)], true, false);
        let tools: Vec<String> = (0..10).map(|i| format!("tool_{i}")).collect();
        let s14 = select_tools_for_small_model(&m14, TaskKind::Chat, &tools, 6);
        let s32 = select_tools_for_small_model(&m32, TaskKind::Chat, &tools, 6);
        assert!(s14.search_first_enforced && s14.private_search_required && s14.selected_tools.len() == 6);
        assert!(!s32.search_first_enforced && !s32.private_search_required && s32.selected_tools.len() == 10);
    }

    #[test]
    fn requires_private_search_first_flag_overrides_large_model_size() {
        let model = mk_model("cloud-flagged", "prov_a", false, 70.0, &[(TaskKind::Research, 0.9)], true, true);
        let tools = vec!["doc_read".to_owned(), "kiwix_search".to_owned()];
        let sel = select_tools_for_small_model(&model, TaskKind::Research, &tools, 6);
        assert!(sel.search_first_enforced);
        assert!(sel.private_search_required);
        assert_eq!(sel.selected_tools.first().map(String::as_str), Some("kiwix_search"));
    }

    #[test]
    fn model_without_tool_support_returns_empty_tools_but_keeps_search_flag() {
        let model = mk_model("local-4b", "local", true, 4.0, &[(TaskKind::ToolPick, 0.6)], false, false);
        let tools = vec!["local_search".to_owned(), "read_file".to_owned()];
        let sel = select_tools_for_small_model(&model, TaskKind::ToolPick, &tools, 6);
        assert!(sel.search_first_enforced);
        assert!(sel.private_search_required);
        assert!(sel.selected_tools.is_empty());
    }

    #[test]
    fn parse_usage_jsonl_ignores_non_null_scope_and_non_ok_status() {
        let jsonl = "\
{\"kind\":\"meta\",\"schema\":1}
{\"kind\":\"reading\",\"provider\":\"prov_a\",\"window\":\"7d\",\"scope\":\"scope:deadbeef\",\"used_pct\":99.0,\"resets_at\":\"2027-01-08T00:00:00Z\",\"observed_at\":\"2027-01-01T00:00:00Z\",\"status\":\"ok\"}
{\"kind\":\"reading\",\"provider\":\"prov_a\",\"window\":\"7d\",\"scope\":null,\"used_pct\":88.0,\"resets_at\":\"2027-01-08T00:00:00Z\",\"observed_at\":\"2027-01-01T00:00:00Z\",\"status\":\"stale\"}
{\"kind\":\"unavailable\",\"provider\":\"prov_a\",\"reason\":\"probeFailed\",\"observed_at\":\"2027-01-01T00:00:00Z\"}
{\"kind\":\"reading\",\"provider\":\"prov_a\",\"window\":\"7d\",\"scope\":null,\"used_pct\":22.5,\"resets_at\":\"2027-01-08T00:00:00Z\",\"observed_at\":\"2027-01-01T00:00:00Z\",\"status\":\"ok\"}
";
        let out = parse_usage_jsonl_scope_null(jsonl);
        assert_eq!(out.len(), 1);
        assert_eq!(out.first().map(|u| u.used_pct), Some(22.5));
        assert_eq!(out.first().map(|u| u.burn_pct_per_hour), Some(0.0));
    }

    #[test]
    fn parse_usage_jsonl_computes_burn_rate_from_consecutive_readings() {
        let jsonl = "\
{\"kind\":\"reading\",\"provider\":\"prov_b\",\"window\":\"5h\",\"scope\":null,\"used_pct\":10.0,\"resets_at\":\"2027-01-01T05:00:00Z\",\"observed_at\":\"2027-01-01T00:00:00Z\",\"status\":\"ok\"}
{\"kind\":\"reading\",\"provider\":\"prov_b\",\"window\":\"5h\",\"scope\":null,\"used_pct\":16.0,\"resets_at\":\"2027-01-01T05:00:00Z\",\"observed_at\":\"2027-01-01T02:00:00Z\",\"status\":\"ok\"}
";
        let out = parse_usage_jsonl_scope_null(jsonl);
        assert_eq!(out.len(), 1);
        assert_eq!(out.first().map(|u| u.used_pct), Some(16.0));
        assert_eq!(out.first().map(|u| u.burn_pct_per_hour), Some(3.0));
    }

    #[test]
    fn parse_usage_jsonl_resets_burn_rate_on_window_rollover() {
        let jsonl = "\
{\"kind\":\"reading\",\"provider\":\"prov_c\",\"window\":\"7d\",\"scope\":null,\"used_pct\":96.5,\"resets_at\":\"2027-01-01T03:21:41Z\",\"observed_at\":\"2027-01-01T02:21:41Z\",\"status\":\"ok\"}
{\"kind\":\"reading\",\"provider\":\"prov_c\",\"window\":\"7d\",\"scope\":null,\"used_pct\":97.5,\"resets_at\":\"2027-01-01T03:21:41Z\",\"observed_at\":\"2027-01-01T03:00:00Z\",\"status\":\"ok\"}
{\"kind\":\"reading\",\"provider\":\"prov_c\",\"window\":\"7d\",\"scope\":null,\"used_pct\":0.25,\"resets_at\":\"2027-01-08T03:21:41Z\",\"observed_at\":\"2027-01-01T03:30:00Z\",\"status\":\"ok\"}
";
        let out = parse_usage_jsonl_scope_null(jsonl);
        assert_eq!(out.len(), 1);
        assert_eq!(out.first().map(|u| u.used_pct), Some(0.25));
        assert_eq!(out.first().map(|u| u.burn_pct_per_hour), Some(0.0));
        assert_eq!(
            out.first().map(|u| u.resets_at_epoch_s),
            parse_rfc3339_epoch_s("2027-01-08T03:21:41Z")
        );
    }

    #[test]
    fn parse_usage_jsonl_handles_fractional_seconds_offsets_and_malformed_lines() {
        let jsonl = "\
not-json{{{
{\"kind\":\"reading\",\"provider\":\"prov_d\",\"window\":\"7d\",\"scope\":null,\"used_pct\":12.0,\"resets_at\":\"2027-01-08T00:00:00+00:00\",\"observed_at\":\"2027-01-01T01:00:00.633000Z\",\"status\":\"ok\"}
{\"kind\":\"reading\",\"provider\":\"prov_d\",\"window\":\"7d\",\"scope\":null,\"used_pct\":15.0,\"resets_at\":\"2027-01-08T00:00:00Z\",\"observed_at\":\"2027-01-01T03:00:00+01:00\",\"status\":\"ok\"}
{\"kind\":\"reading\",\"provider\":\"prov_d\",\"window\":\"7d\",\"scope\":null,\"used_pct\":150.0,\"resets_at\":\"2027-01-08T00:00:00Z\",\"observed_at\":\"2027-01-01T04:00:00Z\",\"status\":\"ok\"}
";
        // 03:00+01:00 == 02:00Z -> 1 hour after 01:00Z -> burn = 3.0%/hr.
        let out = parse_usage_jsonl_scope_null(jsonl);
        assert_eq!(out.len(), 1);
        assert_eq!(out.first().map(|u| u.used_pct), Some(15.0));
        assert_eq!(out.first().map(|u| u.burn_pct_per_hour), Some(3.0));
        assert_eq!(parse_rfc3339_epoch_s("2027-02-29T00:00:00Z"), None);
        assert!(parse_rfc3339_epoch_s("2028-02-29T00:00:00Z").is_some());
    }

    #[test]
    fn deterministic_reproducibility_byte_identical_json_output() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("model-b", "prov_b", false, 0.0, &[(TaskKind::Orchestrate, 0.88)], true, false),
            mk_model("model-a", "prov_a", false, 0.0, &[(TaskKind::Orchestrate, 0.88)], true, false),
            mk_model("local-9b", "local", true, 9.0, &[(TaskKind::Orchestrate, 0.60)], true, false),
        ];
        let usages = vec![
            ProviderWindowUsage::new("prov_a", "7d", 30.0, now + 86_400, now, 0.5),
            ProviderWindowUsage::new("prov_b", "7d", 30.0, now + 86_400, now, 0.5),
        ];
        let mut req = mk_req(TaskKind::Orchestrate, now);
        req.candidate_tools = vec!["task_list".to_owned(), "local_search".to_owned()];

        let d1 = route_deterministic(&req, &models, &usages);
        let d2 = route_deterministic(&req, &models, &usages);
        let j1 = serde_json::to_string(&d1);
        let j2 = serde_json::to_string(&d2);
        assert!(j1.is_ok() && j2.is_ok());
        assert_eq!(j1.ok(), j2.ok());
        assert_eq!(d1.chosen_model_id.as_deref(), Some("model-a"));
    }

    #[test]
    fn all_candidates_blocked_fails_closed_cleanly() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-a", "prov_a", false, 0.0, &[(TaskKind::Code, 0.9)], true, false),
        ];
        let usages = vec![ProviderWindowUsage::new("prov_a", "7d", 97.5, now + 3_600, now, 1.0)];
        let dec = route_deterministic(&mk_req(TaskKind::Code, now), &models, &usages);
        assert_eq!(dec.chosen_model_id, None);
        assert_eq!(dec.reason_code, UsageReasonCode::FailClosedAllCandidatesBlocked);
        assert_eq!(dec.pacing_status, PacingStatus::HardStopped);
    }

    #[test]
    fn tie_breaking_uses_lexicographical_model_id() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("z-model", "prov_z", false, 0.0, &[(TaskKind::Code, 0.85)], true, false),
            mk_model("a-model", "prov_a", false, 0.0, &[(TaskKind::Code, 0.85)], true, false),
        ];
        let usages = vec![
            ProviderWindowUsage::new("prov_z", "7d", 25.0, now + 86_400, now, 0.3),
            ProviderWindowUsage::new("prov_a", "7d", 25.0, now + 86_400, now, 0.3),
        ];
        let dec = route_deterministic(&mk_req(TaskKind::Code, now), &models, &usages);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("a-model"));
    }

    #[test]
    fn small_local_model_non_diary_quota_fallback_strips_public_web_tools() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-a", "prov_a", false, 0.0, &[(TaskKind::Research, 0.98)], true, false),
            mk_model("local-9b", "local", true, 9.0, &[(TaskKind::Research, 0.72)], true, false),
        ];
        let usages = vec![ProviderWindowUsage::new(
            "prov_a",
            "7d",
            98.0,
            now + 10_000,
            now,
            2.0,
        )];
        let mut req = mk_req(TaskKind::Research, now);
        req.diary_tainted = false;
        req.requires_privacy_local_only = false;
        req.allow_cloud = true;
        req.candidate_tools = vec![
            "web_search".to_owned(),
            "web_fetch".to_owned(),
            "google_search".to_owned(),
            "duckduckgo_search".to_owned(),
            "tavily_search".to_owned(),
            "perplexity".to_owned(),
            "url_fetch".to_owned(),
            "read_note".to_owned(),
            "list_notes".to_owned(),
            "draft_note".to_owned(),
            "index_notes".to_owned(),
            "doc_read".to_owned(),
        ];
        let dec = route_deterministic(&req, &models, &usages);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("local-9b"));
        assert_eq!(dec.reason_code, UsageReasonCode::SelectedLocalFallbackQuota);
        assert!(dec.search_first_enforced);
        assert!(dec.private_search_required);
        assert!(dec.selected_tools.len() <= DEFAULT_SMALL_MODEL_TOOL_CAP);
        assert_eq!(dec.selected_tools.first().map(String::as_str), Some("local_search"));
        assert!(dec.selected_tools.iter().all(|t| !is_public_web_tool(t)));
    }

    #[test]
    fn small_local_model_direct_call_strips_public_web_tools() {
        let model = mk_model("local-9b", "local", true, 9.0, &[(TaskKind::Code, 0.8)], true, false);
        let tools: Vec<String> = [
            "web_search",
            "web_fetch",
            "websearch",
            "webfetch",
            "google_search",
            "searxng_query",
            "exa_search",
            "internet_search",
            "fetch_url",
            "open_url",
            "web_browse",
            "read_file",
            "git_diff",
            "run_test",
            "grep_code",
            "edit_file",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let sel = select_tools_for_small_model(&model, TaskKind::Code, &tools, 6);
        assert!(sel.search_first_enforced);
        assert!(sel.private_search_required);
        assert!(sel.selected_tools.len() <= DEFAULT_SMALL_MODEL_TOOL_CAP);
        assert_eq!(sel.selected_tools.first().map(String::as_str), Some("local_search"));
        assert!(sel.selected_tools.iter().all(|t| !is_public_web_tool(t)));
    }

    #[test]
    fn duplicate_model_id_binds_winning_local_profile_not_rejected_cloud() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("shared-id", "prov_cloud", false, 0.0, &[(TaskKind::Code, 0.99)], true, false),
            mk_model("shared-id", "local", true, 9.0, &[(TaskKind::Code, 0.70)], true, false),
        ];
        let usages = vec![ProviderWindowUsage::new(
            "prov_cloud",
            "7d",
            98.5,
            now + 10_000,
            now,
            1.0,
        )];
        let mut req = mk_req(TaskKind::Code, now);
        req.candidate_tools = vec![
            "web_search".to_owned(),
            "read_file".to_owned(),
            "edit_file".to_owned(),
            "write_file".to_owned(),
            "git_diff".to_owned(),
            "grep_code".to_owned(),
            "run_test".to_owned(),
            "shell_exec".to_owned(),
        ];
        let dec = route_deterministic(&req, &models, &usages);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("shared-id"));
        assert_eq!(dec.provider.as_deref(), Some("local"));
        assert!(dec.is_local);
        assert!(dec.search_first_enforced);
        assert!(dec.private_search_required);
        assert!(dec.selected_tools.len() <= DEFAULT_SMALL_MODEL_TOOL_CAP);
        assert_eq!(dec.selected_tools.first().map(String::as_str), Some("local_search"));
        assert!(dec.selected_tools.iter().all(|t| !is_public_web_tool(t)));
    }

    #[test]
    fn provider_quota_matching_is_case_insensitive() {
        let now = 1_800_000_000;
        let models = vec![
            mk_model("cloud-a", "prov_a", false, 0.0, &[(TaskKind::Code, 0.99)], true, false),
            mk_model("cloud-b", "prov_b", false, 0.0, &[(TaskKind::Code, 0.75)], true, false),
        ];
        let usages = vec![
            ProviderWindowUsage::new("Prov_A", "7d", 97.5, now + 86_400, now, 1.0),
            ProviderWindowUsage::new("PROV_B", "7d", 20.0, now + 86_400, now, 0.5),
        ];
        let dec = route_deterministic(&mk_req(TaskKind::Code, now), &models, &usages);
        assert_eq!(dec.chosen_model_id.as_deref(), Some("cloud-b"));
        assert!(score_of(&dec, "cloud-a").is_some_and(|s| !s.eligible
            && s.rejected_reason.as_deref() == Some("quota_hard_stop")
            && s.pacing_status == PacingStatus::HardStopped));
    }
}
