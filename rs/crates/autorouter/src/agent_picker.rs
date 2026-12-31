//! Shadow Agent Picker (`autorouter::agent_picker`, default **OFF / shadow-only**).
//!
//! Rust implementation of the deterministic 4-factor agent picker mirroring
//! `hub/tools/pick-agent/pick_agent.py` and `hub/design/AGENT-PICKER-2026-12-31.md` Step 2
//! inside `rs/crates/autorouter` (no second router).
//!
//! Hard invariants:
//! 1. Zero hard-coded model names in Rust source: all agent profiles, model IDs, aliases,
//!    routing tables, scarce scopes, and path walls are loaded from JSON config
//!    (`config/agent-picker-policy.json` or [`AgentPickerPolicy::from_json_str`]).
//! 2. Hard walls strictly outrank scores and fail closed:
//!    - Never selects or changes Novie's own model (`refused_areas` + `novie_model_path_patterns`).
//!    - `private == true` OR matching `private_path_patterns` (including Diary sealed paths)
//!      OR per-task `all_at_home == true` -> local/home model only (zero cloud).
//!    - `role == "judge"` -> never selects `builder` (`no_self_judge`).
//!    - `area == "door_security"` + `role == "judge"` -> two distinct reviewers (or blind pair
//!      when the reserved security-signature provider is exhausted/unavailable/excluded).
//!    - `owner_pick` wins when valid, refused if it violates any hard wall.
//!    - `exclude` removes listed agents; unknown `builder` / `exclude` / `owner_pick` fail closed.
//!    - Missing/stale quota readings (>15 min) fail closed to local unless `allow_offline_policy`.
//! 3. Shadow-only contract: [`AgentPickerConfig::default`] has `enabled: false, shadow_only: true`.
//!    This module is not wired into live routing paths and never answers as Novie.
//! 4. Telemetry ([`AgentPickerTelemetryRow`], [`AgentPickerShadowMetrics`]) carries strictly
//!    counts, booleans, enums, and IDs — never raw chat, job, or file-path text.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// Policy schema version matching `pick_agent.py`.
pub const SCHEMA_VERSION: u32 = 1;

/// Embedded verbatim mirror of `hub/tools/pick-agent/policy.json`.
pub const DEFAULT_AGENT_PICKER_POLICY_JSON: &str =
    include_str!("../config/agent-picker-policy.json");

/// Expected SHA-256 digest of the verbatim embedded `agent-picker-policy.json`.
pub const DEFAULT_AGENT_PICKER_POLICY_SHA256: &str =
    "70a20bd19b337690afbfafc8679266652a5e0063527700a0376ccd94bb6c7841";

/// Default staleness TTL in minutes (matches `usage-burn.py` `STALE_MIN = 15`).
pub const DEFAULT_STALE_MINUTES: f64 = 15.0;

/// Weekly usage threshold above which a missing 5h window on the reserved council provider
/// fails closed for non-council seats.
pub const RESERVED_7D_HIGH_FAIL_CLOSED_PCT: f64 = 85.0;

/// Wall-clock budget threshold (minutes) that triggers latency-prioritized ranking.
pub const TIGHT_TIME_BUDGET_MIN: f64 = 10.0;

/// Future clock-skew allowance for quota observations (seconds).
const FUTURE_SKEW_SECONDS: f64 = 300.0;

/// Ordered thinking effort ladder for escalation bumping.
const THINKING_LADDER: [&str; 4] = ["low", "medium", "high", "xhigh"];

/// Shadow-only feature configuration for the Rust Agent Picker.
///
/// Defaults to `enabled: false, shadow_only: true`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPickerConfig {
    /// Master feature flag (default `false` — OFF).
    pub enabled: bool,
    /// Shadow-only flag (default `true` — never alters live routing or answers as Novie).
    pub shadow_only: bool,
}

impl Default for AgentPickerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            shadow_only: true,
        }
    }
}

/// Errors returned while loading or validating an [`AgentPickerPolicy`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentPickerError {
    Json(String),
    InvalidPolicy(String),
    InvalidPattern { pattern: String, message: String },
}

impl std::fmt::Display for AgentPickerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(msg) => write!(f, "invalid policy JSON: {msg}"),
            Self::InvalidPolicy(msg) => write!(f, "invalid policy structure: {msg}"),
            Self::InvalidPattern { pattern, message } => {
                write!(f, "invalid path pattern '{pattern}': {message}")
            }
        }
    }
}

impl std::error::Error for AgentPickerError {}

/// Threshold settings deserialized verbatim from `policy.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolicyThresholds {
    #[serde(default = "default_stale_minutes")]
    pub stale_minutes: f64,
    #[serde(default = "default_exhausted_pct")]
    pub exhausted_pct: f64,
    #[serde(default = "default_reserved_weekly_hard_stop_pct")]
    pub claude_weekly_hard_stop_pct: f64,
    #[serde(default = "default_near_reset_hours")]
    pub near_reset_hours: f64,
    #[serde(default = "default_near_reset_max_used_pct")]
    pub near_reset_max_used_pct: f64,
    #[serde(default = "default_reserve_pct")]
    pub astra_council_reserve_pct: f64,
    #[serde(default = "default_throttle_pct")]
    pub gemini_5h_throttle_pct: f64,
    #[serde(default = "default_few_results_min")]
    pub few_results_min: usize,
    #[serde(default = "default_escalate_failures")]
    pub escalate_consecutive_failures: usize,
    #[serde(default = "default_step_down_passes")]
    pub step_down_consecutive_passes: usize,
}

const fn default_stale_minutes() -> f64 {
    DEFAULT_STALE_MINUTES
}
const fn default_exhausted_pct() -> f64 {
    95.0
}
const fn default_reserved_weekly_hard_stop_pct() -> f64 {
    97.0
}
const fn default_near_reset_hours() -> f64 {
    24.0
}
const fn default_near_reset_max_used_pct() -> f64 {
    85.0
}
const fn default_reserve_pct() -> f64 {
    75.0
}
const fn default_throttle_pct() -> f64 {
    80.0
}
const fn default_few_results_min() -> usize {
    3
}
const fn default_escalate_failures() -> usize {
    2
}
const fn default_step_down_passes() -> usize {
    3
}

/// Council helper reservation policy block from `policy.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CouncilReservationPolicy {
    #[serde(default)]
    pub ui_council_helper: Option<String>,
    #[serde(default)]
    pub non_ui_council_helper: Option<String>,
}

/// One agent entry in `policy.json` (`agents.<id>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyAgent {
    pub provider: String,
    #[serde(default)]
    pub is_local: bool,
    #[serde(default)]
    pub scarce: bool,
    pub cost_rank: u32,
    pub strength_rank: u32,
    pub default_thinking: String,
    pub t3_provider: String,
    pub t3_model: String,
    #[serde(default)]
    pub latency_rank: Option<u32>,
}

/// One allowed scope entry for a scarce agent or council reserve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyScope {
    pub area: String,
    pub role: String,
    #[serde(default)]
    pub difficulties: Vec<String>,
}

/// Specialist promotion & soft council reserve rules when the reserved council provider is out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecialistFallbackRules {
    #[serde(default)]
    pub primary_build_areas: Vec<String>,
    #[serde(default)]
    pub primary_build_difficulties: Vec<String>,
    #[serde(default)]
    pub second_judge_areas: Vec<String>,
    #[serde(default)]
    pub second_judge_difficulties: Vec<String>,
    #[serde(default)]
    pub council_reserve_scopes: Vec<PolicyScope>,
}

/// 5h window pacing rules for the primary pool provider.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolThrottleRules {
    #[serde(default)]
    pub deprioritize_areas: Vec<String>,
    #[serde(default)]
    pub protected_roles: Vec<String>,
}

/// One cell candidate entry in `policy.json` (`table.<area>.<role>.<difficulty>[]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyCellEntry {
    pub agent: String,
    pub thinking: String,
}

#[derive(Debug, Clone, Deserialize)]
struct RawPolicy {
    pub schema_version: Option<u32>,
    pub thresholds: PolicyThresholds,
    #[serde(default)]
    pub claude_reservation_policy: CouncilReservationPolicy,
    pub valid_areas: Vec<String>,
    pub valid_roles: Vec<String>,
    pub valid_difficulties: Vec<String>,
    #[serde(default)]
    pub refused_areas: Vec<String>,
    #[serde(default)]
    pub novie_model_path_patterns: Option<Vec<String>>,
    #[serde(default)]
    pub private_path_patterns: Option<Vec<String>>,
    pub agents: BTreeMap<String, PolicyAgent>,
    #[serde(default)]
    pub agent_aliases: BTreeMap<String, String>,
    #[serde(default)]
    pub scarce_allowed_scopes: BTreeMap<String, Vec<PolicyScope>>,
    #[serde(default)]
    pub astra_claude_out_rules: SpecialistFallbackRules,
    #[serde(default)]
    pub gemini_5h_throttle_rules: PoolThrottleRules,
    #[serde(default)]
    pub provider_fallbacks: BTreeMap<String, Vec<String>>,
    pub table: BTreeMap<String, BTreeMap<String, BTreeMap<String, Vec<PolicyCellEntry>>>>,
}

/// Structurally derived role pointers computed from `policy.json` without hard-coding model names.
#[derive(Debug, Clone)]
struct DerivedRoles {
    local_provider: String,
    reserved_provider: Option<String>,
    specialist_agent: Option<String>,
    specialist_provider: Option<String>,
    primary_pool_provider: Option<String>,
    primary_pool_label: String,
    blind_pair_agent: Option<String>,
    latency_ranks: BTreeMap<String, u32>,
    cloud_providers: Vec<String>,
}

/// Compiled declarative policy for [`pick_agent`], loaded from JSON config.
#[derive(Debug, Clone)]
pub struct AgentPickerPolicy {
    pub schema_version: u32,
    pub thresholds: PolicyThresholds,
    pub valid_areas: BTreeSet<String>,
    pub valid_roles: BTreeSet<String>,
    pub valid_difficulties: BTreeSet<String>,
    pub refused_areas: BTreeSet<String>,
    pub agents: BTreeMap<String, PolicyAgent>,
    pub agent_aliases: BTreeMap<String, String>,
    pub scarce_allowed_scopes: BTreeMap<String, Vec<PolicyScope>>,
    pub specialist_rules: SpecialistFallbackRules,
    pub pool_throttle_rules: PoolThrottleRules,
    pub provider_fallbacks: BTreeMap<String, Vec<String>>,
    pub table: BTreeMap<String, BTreeMap<String, BTreeMap<String, Vec<PolicyCellEntry>>>>,
    novie_model_patterns: Vec<MiniRegex>,
    private_path_patterns: Vec<MiniRegex>,
    roles: DerivedRoles,
}

impl AgentPickerPolicy {
    /// Compute the lowercase hex SHA-256 digest of a raw policy JSON payload.
    #[must_use]
    pub fn sha256_hex(raw: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(raw.as_bytes());
        let digest = hasher.finalize();
        let mut out = String::with_capacity(64);
        for byte in digest {
            let _ = std::fmt::Write::write_fmt(&mut out, format_args!("{byte:02x}"));
        }
        out
    }

    /// Load the verbatim embedded `config/agent-picker-policy.json`.
    pub fn default_embedded() -> Result<Self, AgentPickerError> {
        Self::from_json_str(DEFAULT_AGENT_PICKER_POLICY_JSON)
    }

    /// Parse and compile an [`AgentPickerPolicy`] from a JSON string.
    pub fn from_json_str(raw: &str) -> Result<Self, AgentPickerError> {
        let parsed: RawPolicy =
            serde_json::from_str(raw).map_err(|e| AgentPickerError::Json(e.to_string()))?;

        match parsed.schema_version {
            Some(SCHEMA_VERSION) => {}
            Some(other) => {
                return Err(AgentPickerError::InvalidPolicy(format!(
                    "unsupported schema_version {other} (expected {SCHEMA_VERSION})"
                )));
            }
            None => {
                return Err(AgentPickerError::InvalidPolicy(format!(
                    "missing required schema_version (expected {SCHEMA_VERSION})"
                )));
            }
        }

        if parsed.agents.is_empty() || parsed.table.is_empty() {
            return Err(AgentPickerError::InvalidPolicy(
                "policy must define non-empty agents and table".to_owned(),
            ));
        }

        if parsed.valid_areas.is_empty()
            || parsed.valid_roles.is_empty()
            || parsed.valid_difficulties.is_empty()
        {
            return Err(AgentPickerError::InvalidPolicy(
                "policy must define non-empty valid_areas, valid_roles, and valid_difficulties"
                    .to_owned(),
            ));
        }

        let raw_novie_patterns = parsed
            .novie_model_path_patterns
            .as_deref()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                AgentPickerError::InvalidPolicy(
                    "policy must define non-empty novie_model_path_patterns".to_owned(),
                )
            })?;

        let raw_private_patterns = parsed
            .private_path_patterns
            .as_deref()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                AgentPickerError::InvalidPolicy(
                    "policy must define non-empty private_path_patterns".to_owned(),
                )
            })?;

        for (area, by_role) in &parsed.table {
            for (role, by_diff) in by_role {
                for (diff, entries) in by_diff {
                    let mut seen_agents: BTreeSet<&str> = BTreeSet::new();
                    for entry in entries {
                        if !parsed.agents.contains_key(&entry.agent) {
                            return Err(AgentPickerError::InvalidPolicy(format!(
                                "table cell {area}/{role}/{diff} references unknown agent '{}'",
                                entry.agent
                            )));
                        }
                        if !seen_agents.insert(entry.agent.as_str()) {
                            return Err(AgentPickerError::InvalidPolicy(format!(
                                "table cell {area}/{role}/{diff} contains duplicate candidate agent '{}'",
                                entry.agent
                            )));
                        }
                    }
                }
            }
        }

        let mut novie_model_patterns = Vec::with_capacity(raw_novie_patterns.len());
        for pat in raw_novie_patterns {
            novie_model_patterns.push(MiniRegex::compile(pat).map_err(|message| {
                AgentPickerError::InvalidPattern {
                    pattern: pat.clone(),
                    message,
                }
            })?);
        }

        let mut private_path_patterns = Vec::with_capacity(raw_private_patterns.len());
        for pat in raw_private_patterns {
            private_path_patterns.push(MiniRegex::compile(pat).map_err(|message| {
                AgentPickerError::InvalidPattern {
                    pattern: pat.clone(),
                    message,
                }
            })?);
        }

        let roles = derive_roles(&parsed);

        Ok(Self {
            schema_version: SCHEMA_VERSION,
            thresholds: parsed.thresholds,
            valid_areas: parsed.valid_areas.into_iter().collect(),
            valid_roles: parsed.valid_roles.into_iter().collect(),
            valid_difficulties: parsed.valid_difficulties.into_iter().collect(),
            refused_areas: parsed.refused_areas.into_iter().collect(),
            agents: parsed.agents,
            agent_aliases: parsed.agent_aliases,
            scarce_allowed_scopes: parsed.scarce_allowed_scopes,
            specialist_rules: parsed.astra_claude_out_rules,
            pool_throttle_rules: parsed.gemini_5h_throttle_rules,
            provider_fallbacks: parsed.provider_fallbacks,
            table: parsed.table,
            novie_model_patterns,
            private_path_patterns,
            roles,
        })
    }

    /// Normalize a raw agent identifier (strips `#instance` suffix and applies policy aliases).
    ///
    /// Instance-only inputs such as `"#1"` or `"#"` do NOT normalize to `None`; they are
    /// returned as unknown tokens so callers (`builder`, `exclude`, `owner_pick`) fail closed.
    #[must_use]
    pub fn normalize_agent(&self, raw: &str) -> Option<String> {
        let token = raw.trim().to_ascii_lowercase();
        if token.is_empty() {
            return None;
        }
        let base = token
            .split('#')
            .next()
            .map_or("", str::trim);
        if base.is_empty() {
            return Some(token);
        }
        if self.agents.contains_key(base) {
            return Some(base.to_owned());
        }
        if let Some(mapped) = self.agent_aliases.get(base) {
            return Some(mapped.clone());
        }
        Some(base.to_owned())
    }

    fn matches_novie_model_path(&self, files: &[String]) -> bool {
        matches_any_pattern(files, &self.novie_model_patterns)
    }

    fn matches_private_path(&self, files: &[String]) -> bool {
        matches_any_pattern(files, &self.private_path_patterns)
    }

    fn is_scarce_allowed(&self, agent: &str, area: &str, role: &str, difficulty: &str) -> bool {
        let Some(info) = self.agents.get(agent) else {
            return false;
        };
        if !info.scarce {
            return true;
        }
        let Some(scopes) = self.scarce_allowed_scopes.get(agent) else {
            return false;
        };
        scopes.iter().any(|sc| {
            sc.area == area
                && sc.role == role
                && sc.difficulties.iter().any(|d| d == difficulty)
        })
    }
}

fn derive_roles(raw: &RawPolicy) -> DerivedRoles {
    let mut local_agents: Vec<(&String, &PolicyAgent)> = raw
        .agents
        .iter()
        .filter(|(_, info)| info.is_local)
        .collect();
    local_agents.sort_by(|(a, ia), (b, ib)| ia.cost_rank.cmp(&ib.cost_rank).then_with(|| a.cmp(b)));
    let local_provider = local_agents
        .first()
        .map_or_else(|| "local".to_owned(), |(_, info)| info.provider.clone());

    let ui_helper = raw.claude_reservation_policy.ui_council_helper.as_deref();
    let non_ui_helper = raw
        .claude_reservation_policy
        .non_ui_council_helper
        .as_deref();

    let reserved_provider = ui_helper
        .and_then(|ag| raw.agents.get(ag))
        .or_else(|| non_ui_helper.and_then(|ag| raw.agents.get(ag)))
        .map(|info| info.provider.clone());

    let mut scarce_non_reserved: Vec<(&String, &PolicyAgent)> = raw
        .agents
        .iter()
        .filter(|(_, info)| {
            !info.is_local
                && info.scarce
                && reserved_provider
                    .as_deref()
                    .is_none_or(|rp| info.provider != rp)
        })
        .collect();
    scarce_non_reserved
        .sort_by(|(a, ia), (b, ib)| ia.cost_rank.cmp(&ib.cost_rank).then_with(|| a.cmp(b)));
    let specialist_agent = scarce_non_reserved.first().map(|(a, _)| (*a).clone());
    let specialist_provider = scarce_non_reserved
        .first()
        .map(|(_, info)| info.provider.clone());

    let mut non_scarce_cloud: Vec<(&String, &PolicyAgent)> = raw
        .agents
        .iter()
        .filter(|(_, info)| !info.is_local && !info.scarce)
        .collect();
    non_scarce_cloud
        .sort_by(|(a, ia), (b, ib)| ia.cost_rank.cmp(&ib.cost_rank).then_with(|| a.cmp(b)));

    let primary_pool_provider = non_scarce_cloud
        .first()
        .map(|(_, info)| info.provider.clone())
        .or_else(|| raw.provider_fallbacks.keys().next().cloned());

    let primary_pool_label = primary_pool_provider
        .as_ref()
        .and_then(|prov| raw.provider_fallbacks.get(prov))
        .and_then(|fbs| fbs.first())
        .and_then(|fb| fb.split('_').next())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| primary_pool_provider.clone())
        .unwrap_or_else(|| "pool".to_owned());

    let blind_pair_agent = raw
        .agents
        .iter()
        .filter(|(_, info)| !info.is_local && !info.scarce)
        .max_by(|(a, ia), (b, ib)| {
            ia.strength_rank
                .cmp(&ib.strength_rank)
                .then_with(|| ia.cost_rank.cmp(&ib.cost_rank))
                .then_with(|| b.cmp(a))
        })
        .map(|(a, _)| a.clone());

    let min_non_scarce_cloud_cost = non_scarce_cloud
        .first()
        .map(|(_, info)| info.cost_rank);

    let mut latency_ranks = BTreeMap::new();
    for (ag, info) in &raw.agents {
        let rank = if let Some(explicit) = info.latency_rank {
            explicit
        } else if info.is_local {
            1
        } else if !info.scarce {
            if Some(info.cost_rank) == min_non_scarce_cloud_cost {
                0
            } else {
                3
            }
        } else if non_ui_helper == Some(ag.as_str()) {
            2
        } else if ui_helper == Some(ag.as_str()) {
            4
        } else {
            5
        };
        latency_ranks.insert(ag.clone(), rank);
    }

    let cloud_providers: Vec<String> = raw
        .agents
        .values()
        .filter(|info| !info.is_local)
        .map(|info| info.provider.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    DerivedRoles {
        local_provider,
        reserved_provider,
        specialist_agent,
        specialist_provider,
        primary_pool_provider,
        primary_pool_label,
        blind_pair_agent,
        latency_ranks,
        cloud_providers,
    }
}

/// One quota reading or unavailable record matching the `usage-mac.jsonl` schema.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaReadingRecord {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub window: Option<String>,
    #[serde(default)]
    pub window_minutes: Option<i64>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub used_pct: Option<f64>,
    #[serde(default)]
    pub resets_at: Option<String>,
    #[serde(default)]
    pub observed_at: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Source of quota readings supplied to [`pick_agent`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum QuotaInput {
    /// Quota readings omitted (fail-closed for cloud unless `allow_offline_policy`).
    #[default]
    Omitted,
    /// Quota source file absent (fail-closed for cloud unless `allow_offline_policy`).
    MissingFile,
    /// Structured quota records (reported usage + available allowance until reset).
    Readings(Vec<QuotaReadingRecord>),
    /// Raw JSONL text in `usage-mac.jsonl` format.
    Jsonl(String),
}

/// Historical performance counters for one agent in a target `(area, role)`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPerfStats {
    pub total: usize,
    pub first_passes: usize,
    pub failures: usize,
    pub send_backs: usize,
    pub consecutive_failures: usize,
    pub consecutive_first_passes: usize,
}

impl AgentPerfStats {
    #[must_use]
    pub fn first_pass_rate(&self) -> f64 {
        if self.total == 0 {
            return 0.0;
        }
        #[allow(clippy::cast_precision_loss)]
        {
            (self.first_passes as f64) / (self.total as f64)
        }
    }
}

/// Aggregated ledger stats for the requested `(area, role)`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerStats {
    pub per_agent: BTreeMap<String, AgentPerfStats>,
    pub area_completed_count: usize,
}

/// Source of historical ledger outcomes supplied to [`pick_agent`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LedgerInput {
    #[default]
    Empty,
    Stats(LedgerStats),
    Markdown(Vec<String>),
}

/// Input parameters for the 4-factor deterministic Agent Picker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentPickRequest {
    pub area: String,
    pub difficulty: String,
    pub role: String,
    #[serde(default)]
    pub private: bool,
    /// Per-task `"All at home"` override (`HOW-NOEVIA-WORKS-2026-12-31.md`) -> zero cloud.
    #[serde(default)]
    pub all_at_home: bool,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub builder: Option<String>,
    #[serde(default)]
    pub owner_pick: Option<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub quota_readings: QuotaInput,
    #[serde(default)]
    pub allow_offline_policy: bool,
    #[serde(default)]
    pub ledger_stats: LedgerInput,
    #[serde(default)]
    pub time_budget_min: Option<f64>,
    pub now_unix_s: i64,
}

impl Default for AgentPickRequest {
    fn default() -> Self {
        Self {
            area: "server".to_owned(),
            difficulty: "one_file".to_owned(),
            role: "build".to_owned(),
            private: false,
            all_at_home: false,
            files: Vec::new(),
            builder: None,
            owner_pick: None,
            exclude: Vec::new(),
            quota_readings: QuotaInput::Omitted,
            allow_offline_policy: false,
            ledger_stats: LedgerInput::Empty,
            time_budget_min: None,
            now_unix_s: 0,
        }
    }
}

/// Deterministic decision returned by [`pick_agent`] (always `shadow_only: true` in Step 2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentPickDecision {
    pub schema_version: u32,
    pub refused: bool,
    pub wall_violation: Option<String>,
    pub agent: Option<String>,
    pub chosen: Option<String>,
    pub thinking: Option<String>,
    pub provider: Option<String>,
    pub t3_provider: Option<String>,
    pub t3_model: Option<String>,
    pub reason: String,
    pub second: Option<String>,
    pub third: Option<String>,
    pub pair: Option<Vec<String>>,
    pub blind_pair_required: bool,
    pub walls_applied: Vec<String>,
    pub quota_mode: String,
    pub quota_status: String,
    pub provider_quota_status: BTreeMap<String, String>,
    pub time_budget_min: Option<f64>,
    pub time_factor_applied: bool,
    pub area: String,
    pub role: String,
    pub difficulty: String,
    pub private: bool,
    pub all_at_home: bool,
    pub shadow_only: bool,
}

/// Strictly counts/enums/IDs telemetry row (zero raw chat, job, or file-path text).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPickerTelemetryRow {
    pub timestamp_unix_s: i64,
    pub area: String,
    pub role: String,
    pub difficulty: String,
    pub private: bool,
    pub all_at_home: bool,
    pub chosen: Option<String>,
    pub thinking: Option<String>,
    pub second: Option<String>,
    pub third: Option<String>,
    pub pair: Option<Vec<String>>,
    pub blind_pair_required: bool,
    pub refused: bool,
    pub wall_violation: Option<String>,
    pub quota_mode: String,
    pub quota_status: String,
    pub time_factor_applied: bool,
    pub shadow_only: bool,
}

impl AgentPickDecision {
    /// Project this decision into a strictly counts/enums/IDs telemetry row (zero raw text).
    #[must_use]
    pub fn to_telemetry_row(&self, timestamp_unix_s: i64) -> AgentPickerTelemetryRow {
        AgentPickerTelemetryRow {
            timestamp_unix_s,
            area: self.area.clone(),
            role: self.role.clone(),
            difficulty: self.difficulty.clone(),
            private: self.private,
            all_at_home: self.all_at_home,
            chosen: self.chosen.clone(),
            thinking: self.thinking.clone(),
            second: self.second.clone(),
            third: self.third.clone(),
            pair: self.pair.clone(),
            blind_pair_required: self.blind_pair_required,
            refused: self.refused,
            wall_violation: self.wall_violation.clone(),
            quota_mode: self.quota_mode.clone(),
            quota_status: self.quota_status.clone(),
            time_factor_applied: self.time_factor_applied,
            shadow_only: self.shadow_only,
        }
    }
}

/// Aggregate counts-only shadow metrics for Agent Picker evaluation (zero raw text).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPickerShadowMetrics {
    pub picks_total: u64,
    pub refused_total: u64,
    pub local_only_wall_total: u64,
    pub blind_pair_total: u64,
    pub time_factor_applied_total: u64,
    pub chosen_counts: BTreeMap<String, u64>,
    pub wall_counts: BTreeMap<String, u64>,
}

impl AgentPickerShadowMetrics {
    pub fn record(&mut self, decision: &AgentPickDecision) {
        self.picks_total = self.picks_total.saturating_add(1);
        if decision.refused {
            self.refused_total = self.refused_total.saturating_add(1);
        }
        if decision.private || decision.all_at_home {
            self.local_only_wall_total = self.local_only_wall_total.saturating_add(1);
        }
        if decision.blind_pair_required {
            self.blind_pair_total = self.blind_pair_total.saturating_add(1);
        }
        if decision.time_factor_applied {
            self.time_factor_applied_total = self.time_factor_applied_total.saturating_add(1);
        }
        if let Some(chosen) = &decision.chosen {
            *self.chosen_counts.entry(chosen.clone()).or_insert(0) += 1;
        }
        for wall in &decision.walls_applied {
            *self.wall_counts.entry(wall.clone()).or_insert(0) += 1;
        }
    }
}

/// Shadow-only Agent Picker service wrapper.
#[derive(Debug, Clone)]
pub struct AgentPicker {
    pub config: AgentPickerConfig,
    pub policy: AgentPickerPolicy,
}

impl AgentPicker {
    #[must_use]
    pub const fn new(config: AgentPickerConfig, policy: AgentPickerPolicy) -> Self {
        Self { config, policy }
    }

    /// Construct with default OFF / shadow-only config and embedded policy JSON.
    pub fn default_shadow() -> Result<Self, AgentPickerError> {
        Ok(Self::new(
            AgentPickerConfig::default(),
            AgentPickerPolicy::default_embedded()?,
        ))
    }

    /// Evaluate a shadow pick. Returns `None` when `config.enabled` is `false`.
    /// When enabled, always emits `shadow_only: true` and records counts-only metrics.
    pub fn evaluate_shadow(
        &self,
        req: &AgentPickRequest,
        metrics: Option<&mut AgentPickerShadowMetrics>,
    ) -> Option<AgentPickDecision> {
        if !self.config.enabled {
            return None;
        }
        let mut decision = pick_agent(req, &self.policy);
        decision.shadow_only = true;
        if let Some(m) = metrics {
            m.record(&decision);
        }
        Some(decision)
    }
}

#[derive(Debug, Clone)]
struct QuotaWindow {
    window: String,
    window_minutes: i64,
    used_pct: f64,
    observed_at_s: f64,
    resets_at_s: Option<f64>,
    status: String,
}

#[derive(Debug, Clone)]
struct ProviderQuota {
    available: bool,
    reason: String,
    max_used_pct: Option<f64>,
    window_5h_used_pct: Option<f64>,
    window_7d_used_pct: Option<f64>,
    near_reset: bool,
    reset_in_hours: Option<f64>,
    quota_status: String,
}

struct RefusalParams<'a> {
    area: &'a str,
    role: &'a str,
    difficulty: &'a str,
    private: bool,
    all_at_home: bool,
    wall_violation: &'a str,
    reason: String,
    walls_applied: Vec<String>,
    quota_mode: &'a str,
    quota_status: &'a str,
    provider_quota_status: BTreeMap<String, String>,
    time_budget_min: Option<f64>,
}

fn refusal_result(p: RefusalParams<'_>) -> AgentPickDecision {
    AgentPickDecision {
        schema_version: SCHEMA_VERSION,
        refused: true,
        wall_violation: Some(p.wall_violation.to_owned()),
        agent: None,
        chosen: None,
        thinking: None,
        provider: None,
        t3_provider: None,
        t3_model: None,
        reason: p.reason,
        second: None,
        third: None,
        pair: None,
        blind_pair_required: false,
        walls_applied: p.walls_applied,
        quota_mode: p.quota_mode.to_owned(),
        quota_status: p.quota_status.to_owned(),
        provider_quota_status: p.provider_quota_status,
        time_budget_min: p.time_budget_min,
        time_factor_applied: false,
        area: p.area.to_owned(),
        role: p.role.to_owned(),
        difficulty: p.difficulty.to_owned(),
        private: p.private,
        all_at_home: p.all_at_home,
        shadow_only: true,
    }
}

/// Run the 4-factor deterministic Agent Picker against `policy` (always `shadow_only: true`).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn pick_agent(req: &AgentPickRequest, policy: &AgentPickerPolicy) -> AgentPickDecision {
    let area_norm = req.area.trim().to_ascii_lowercase();
    let role_norm = req.role.trim().to_ascii_lowercase();
    let diff_norm = req.difficulty.trim().to_ascii_lowercase();
    let mut walls_applied: Vec<String> = Vec::new();

    // Sanitize enum fields BEFORE constructing any refusal decision or telemetry row so
    // unvalidated caller text can never leak into `area`, `role`, `difficulty`, or `reason`.
    let safe_area = if policy.valid_areas.contains(&area_norm)
        || policy.refused_areas.contains(&area_norm)
    {
        area_norm.as_str()
    } else {
        "<invalid>"
    };
    let safe_role = if policy.valid_roles.contains(&role_norm) {
        role_norm.as_str()
    } else {
        "<invalid>"
    };
    let safe_diff = if policy.valid_difficulties.contains(&diff_norm) {
        diff_norm.as_str()
    } else {
        "<invalid>"
    };

    // --- HARD WALL 0: Never select or change Novie's own model ---
    if policy.refused_areas.contains(&area_norm) {
        walls_applied.push("novie_model_wall".to_owned());
        return refusal_result(RefusalParams {
            area: safe_area,
            role: safe_role,
            difficulty: safe_diff,
            private: req.private,
            all_at_home: req.all_at_home,
            wall_violation: "novie_model_wall",
            reason: "refused: pick-agent never selects or changes Novie's own model".to_owned(),
            walls_applied,
            quota_mode: "not_evaluated",
            quota_status: "not_evaluated",
            provider_quota_status: BTreeMap::new(),
            time_budget_min: None,
        });
    }
    if policy.matches_novie_model_path(&req.files) {
        walls_applied.push("novie_model_wall".to_owned());
        return refusal_result(RefusalParams {
            area: safe_area,
            role: safe_role,
            difficulty: safe_diff,
            private: req.private,
            all_at_home: req.all_at_home,
            wall_violation: "novie_model_wall",
            reason:
                "refused: files touch Novie's own model config (never changed by pick-agent)"
                    .to_owned(),
            walls_applied,
            quota_mode: "not_evaluated",
            quota_status: "not_evaluated",
            provider_quota_status: BTreeMap::new(),
            time_budget_min: None,
        });
    }

    // Validate enums after Novie-model refusal check (never echo raw unvalidated text)
    if !policy.valid_areas.contains(&area_norm) {
        return refusal_result(RefusalParams {
            area: "<invalid>",
            role: safe_role,
            difficulty: safe_diff,
            private: req.private,
            all_at_home: req.all_at_home,
            wall_violation: "invalid_area",
            reason: "refused: unknown area".to_owned(),
            walls_applied,
            quota_mode: "not_evaluated",
            quota_status: "not_evaluated",
            provider_quota_status: BTreeMap::new(),
            time_budget_min: None,
        });
    }
    if !policy.valid_roles.contains(&role_norm) {
        return refusal_result(RefusalParams {
            area: &area_norm,
            role: "<invalid>",
            difficulty: safe_diff,
            private: req.private,
            all_at_home: req.all_at_home,
            wall_violation: "invalid_role",
            reason: "refused: unknown role".to_owned(),
            walls_applied,
            quota_mode: "not_evaluated",
            quota_status: "not_evaluated",
            provider_quota_status: BTreeMap::new(),
            time_budget_min: None,
        });
    }
    if !policy.valid_difficulties.contains(&diff_norm) {
        return refusal_result(RefusalParams {
            area: &area_norm,
            role: &role_norm,
            difficulty: "<invalid>",
            private: req.private,
            all_at_home: req.all_at_home,
            wall_violation: "invalid_difficulty",
            reason: "refused: unknown difficulty".to_owned(),
            walls_applied,
            quota_mode: "not_evaluated",
            quota_status: "not_evaluated",
            provider_quota_status: BTreeMap::new(),
            time_budget_min: None,
        });
    }

    // --- HARD WALL 1: Privacy (--private / private paths) & per-task All-at-home override ---
    let path_private = policy.matches_private_path(&req.files);
    let is_private = req.private || path_private;
    if is_private {
        walls_applied.push("private_home_only".to_owned());
    }
    if req.all_at_home {
        walls_applied.push("all_at_home_only".to_owned());
    }
    let local_only_wall = is_private || req.all_at_home;

    // Normalize and validate builder, exclude, owner_pick (fail-closed on unknown names)
    let builder_norm = req
        .builder
        .as_deref()
        .and_then(|b| policy.normalize_agent(b));
    if let Some(ref b) = builder_norm {
        if !policy.agents.contains_key(b) {
            return refusal_result(RefusalParams {
                area: &area_norm,
                role: &role_norm,
                difficulty: &diff_norm,
                private: is_private,
                all_at_home: req.all_at_home,
                wall_violation: "invalid_builder",
                reason:
                    "refused: unknown --builder agent (fail-closed to protect no_self_judge wall)"
                        .to_owned(),
                walls_applied,
                quota_mode: "not_evaluated",
                quota_status: "not_evaluated",
                provider_quota_status: BTreeMap::new(),
                time_budget_min: None,
            });
        }
    }
    if role_norm == "judge" && builder_norm.is_some() {
        walls_applied.push("no_self_judge".to_owned());
    }

    let mut excluded_set: BTreeSet<String> = BTreeSet::new();
    for raw_ex in &req.exclude {
        if let Some(norm_ex) = policy.normalize_agent(raw_ex) {
            if !policy.agents.contains_key(&norm_ex) {
                return refusal_result(RefusalParams {
                    area: &area_norm,
                    role: &role_norm,
                    difficulty: &diff_norm,
                    private: is_private,
                    all_at_home: req.all_at_home,
                    wall_violation: "invalid_exclude",
                    reason:
                        "refused: unknown agent in --exclude (fail-closed to protect exclusion wall)"
                            .to_owned(),
                    walls_applied,
                    quota_mode: "not_evaluated",
                    quota_status: "not_evaluated",
                    provider_quota_status: BTreeMap::new(),
                    time_budget_min: None,
                });
            }
            excluded_set.insert(norm_ex);
        }
    }
    if !excluded_set.is_empty() {
        walls_applied.push("excluded_agents".to_owned());
    }

    let mut owner_norm: Option<String> = None;
    if let Some(raw_owner) = req.owner_pick.as_deref() {
        if !raw_owner.trim().is_empty() {
            let norm = policy.normalize_agent(raw_owner);
            match norm {
                Some(ag) if policy.agents.contains_key(&ag) => {
                    owner_norm = Some(ag);
                }
                _ => {
                    return refusal_result(RefusalParams {
                        area: &area_norm,
                        role: &role_norm,
                        difficulty: &diff_norm,
                        private: is_private,
                        all_at_home: req.all_at_home,
                        wall_violation: "invalid_owner_pick",
                        reason: "refused: unknown --owner-pick agent".to_owned(),
                        walls_applied,
                        quota_mode: "not_evaluated",
                        quota_status: "not_evaluated",
                        provider_quota_status: BTreeMap::new(),
                        time_budget_min: None,
                    });
                }
            }
        }
    }

    let dual_review = area_norm == "door_security" && role_norm == "judge";
    if dual_review {
        walls_applied.push("door_security_dual_review".to_owned());
    }

    // Check owner_pick against hard walls BEFORE quota/scores
    if let Some(ref owner) = owner_norm {
        let is_local_owner = policy.agents.get(owner).is_some_and(|a| a.is_local);
        if is_private && !is_local_owner {
            return refusal_result(RefusalParams {
                area: &area_norm,
                role: &role_norm,
                difficulty: &diff_norm,
                private: is_private,
                all_at_home: req.all_at_home,
                wall_violation: "private_wall",
                reason: format!(
                    "refused: owner-pick '{owner}' is cloud, blocked by private home-only wall"
                ),
                walls_applied,
                quota_mode: "not_evaluated",
                quota_status: "not_evaluated",
                provider_quota_status: BTreeMap::new(),
                time_budget_min: None,
            });
        }
        if req.all_at_home && !is_local_owner {
            return refusal_result(RefusalParams {
                area: &area_norm,
                role: &role_norm,
                difficulty: &diff_norm,
                private: is_private,
                all_at_home: req.all_at_home,
                wall_violation: "all_at_home_wall",
                reason: format!(
                    "refused: owner-pick '{owner}' is cloud, blocked by all-at-home local-only wall"
                ),
                walls_applied,
                quota_mode: "not_evaluated",
                quota_status: "not_evaluated",
                provider_quota_status: BTreeMap::new(),
                time_budget_min: None,
            });
        }
        if role_norm == "judge" && builder_norm.as_deref() == Some(owner.as_str()) {
            return refusal_result(RefusalParams {
                area: &area_norm,
                role: &role_norm,
                difficulty: &diff_norm,
                private: is_private,
                all_at_home: req.all_at_home,
                wall_violation: "self_judge_wall",
                reason: format!(
                    "refused: owner-pick '{owner}' matches builder (self-judge forbidden)"
                ),
                walls_applied,
                quota_mode: "not_evaluated",
                quota_status: "not_evaluated",
                provider_quota_status: BTreeMap::new(),
                time_budget_min: None,
            });
        }
        if excluded_set.contains(owner) {
            return refusal_result(RefusalParams {
                area: &area_norm,
                role: &role_norm,
                difficulty: &diff_norm,
                private: is_private,
                all_at_home: req.all_at_home,
                wall_violation: "excluded_wall",
                reason: format!("refused: owner-pick '{owner}' is also in --exclude"),
                walls_applied,
                quota_mode: "not_evaluated",
                quota_status: "not_evaluated",
                provider_quota_status: BTreeMap::new(),
                time_budget_min: None,
            });
        }
    }

    let time_budget_min = match req.time_budget_min {
        Some(t) => {
            if !t.is_finite() || t <= 0.0 {
                return refusal_result(RefusalParams {
                    area: &area_norm,
                    role: &role_norm,
                    difficulty: &diff_norm,
                    private: req.private,
                    all_at_home: req.all_at_home,
                    wall_violation: "invalid_time_budget",
                    reason: "refused: --time-budget-min must be a finite positive number"
                        .to_owned(),
                    walls_applied,
                    quota_mode: "not_evaluated",
                    quota_status: "not_evaluated",
                    provider_quota_status: BTreeMap::new(),
                    time_budget_min: None,
                });
            }
            Some(t)
        }
        None => None,
    };

    // --- STEP 2: Availability & Quota ---
    let (quotas, quota_mode) = evaluate_quotas(
        &req.quota_readings,
        req.now_unix_s,
        policy,
        req.allow_offline_policy,
    );
    let provider_quota_status: BTreeMap<String, String> = quotas
        .iter()
        .map(|(prov, pq)| (prov.clone(), pq.quota_status.clone()))
        .collect();

    let reserved_prov = policy.roles.reserved_provider.as_deref();
    let reserved_pq = reserved_prov.and_then(|p| quotas.get(p));
    let reserved_5h_missing_high_7d = reserved_pq.is_some_and(|pq| {
        pq.available
            && pq.window_5h_used_pct.is_none()
            && pq.quota_status == "unknown"
            && pq
                .window_7d_used_pct
                .is_some_and(|w7d| w7d >= RESERVED_7D_HIGH_FAIL_CLOSED_PCT)
    });
    let reserved_5h_fail_closed = reserved_5h_missing_high_7d && role_norm != "plan";
    if reserved_5h_fail_closed {
        if let Some(rp) = reserved_prov {
            walls_applied.push(format!("{rp}_5h_unknown_fail_closed"));
        }
    }
    let tight_time_budget = time_budget_min.is_some_and(|t| t <= TIGHT_TIME_BUDGET_MIN);

    // --- STEP 3: Historical Performance from Ledger(s) ---
    let ledger_stats = match &req.ledger_stats {
        LedgerInput::Empty => LedgerStats::default(),
        LedgerInput::Stats(stats) => stats.clone(),
        LedgerInput::Markdown(docs) => {
            let refs: Vec<&str> = docs.iter().map(String::as_str).collect();
            parse_ledgers_markdown(&refs, &area_norm, &role_norm, policy)
        }
    };
    let perf_map = &ledger_stats.per_agent;
    let area_completed_count = ledger_stats.area_completed_count;

    let cell_entries: &[PolicyCellEntry] = policy
        .table
        .get(&area_norm)
        .and_then(|by_role| by_role.get(&role_norm))
        .and_then(|by_diff| by_diff.get(&diff_norm))
        .map_or(&[], Vec::as_slice);

    let mut thinking_by_agent: BTreeMap<String, String> = policy
        .agents
        .iter()
        .map(|(a, info)| (a.clone(), info.default_thinking.clone()))
        .collect();
    let mut policy_rank: BTreeMap<String, i32> = BTreeMap::new();
    for (idx, entry) in cell_entries.iter().enumerate() {
        thinking_by_agent.insert(entry.agent.clone(), entry.thinking.clone());
        let rank_i32 = i32::try_from(idx).unwrap_or(i32::MAX);
        policy_rank.entry(entry.agent.clone()).or_insert(rank_i32);
    }

    let passes_hard_walls = |ag: &str| -> bool {
        let Some(info) = policy.agents.get(ag) else {
            return false;
        };
        if local_only_wall && !info.is_local {
            return false;
        }
        if role_norm == "judge" && builder_norm.as_deref() == Some(ag) {
            return false;
        }
        if excluded_set.contains(ag) {
            return false;
        }
        true
    };

    let is_available_for_job = |ag: &str| -> bool {
        if !passes_hard_walls(ag) {
            return false;
        }
        let Some(info) = policy.agents.get(ag) else {
            return false;
        };
        if !policy.is_scarce_allowed(ag, &area_norm, &role_norm, &diff_norm) {
            return false;
        }
        if reserved_5h_fail_closed && reserved_prov == Some(info.provider.as_str()) {
            return false;
        }
        quotas.get(&info.provider).is_some_and(|pq| pq.available)
    };

    let few_min = policy.thresholds.few_results_min;
    let esc_fails = policy.thresholds.escalate_consecutive_failures;
    let step_passes = policy.thresholds.step_down_consecutive_passes;
    let specialist_reserve_pct = policy.thresholds.astra_council_reserve_pct;
    let pool_5h_throttle_pct = policy.thresholds.gemini_5h_throttle_pct;

    // Reserved council provider out check (unavailable, 5h fail-closed, or all its agents excluded)
    let all_reserved_excluded = reserved_prov.is_some_and(|rp| {
        let mut count = 0usize;
        let mut excluded = 0usize;
        for (ag, info) in &policy.agents {
            if info.provider == rp {
                count += 1;
                if excluded_set.contains(ag) {
                    excluded += 1;
                }
            }
        }
        count > 0 && count == excluded
    });
    let reserved_out =
        reserved_pq.is_none_or(|pq| !pq.available) || reserved_5h_fail_closed || all_reserved_excluded;

    let specialist_ag = policy.roles.specialist_agent.as_deref();
    let specialist_pq = policy
        .roles
        .specialist_provider
        .as_deref()
        .and_then(|p| quotas.get(p));
    let specialist_under_reserve = specialist_pq.is_some_and(|pq| {
        pq.available && pq.max_used_pct.is_none_or(|u| u <= specialist_reserve_pct)
    });

    let specialist_primary_ui_build = reserved_out
        && specialist_under_reserve
        && role_norm == "build"
        && policy
            .specialist_rules
            .primary_build_areas
            .iter()
            .any(|a| a == &area_norm)
        && policy
            .specialist_rules
            .primary_build_difficulties
            .iter()
            .any(|d| d == &diff_norm)
        && specialist_ag.is_some_and(passes_hard_walls);

    let specialist_second_hard_judge = reserved_out
        && specialist_under_reserve
        && role_norm == "judge"
        && !dual_review
        && policy
            .specialist_rules
            .second_judge_areas
            .iter()
            .any(|a| a == &area_norm)
        && policy
            .specialist_rules
            .second_judge_difficulties
            .iter()
            .any(|d| d == &diff_norm)
        && specialist_ag.is_some_and(passes_hard_walls);

    let specialist_in_council_scope = policy
        .specialist_rules
        .council_reserve_scopes
        .iter()
        .any(|sc| {
            sc.area == area_norm
                && sc.role == role_norm
                && sc.difficulties.iter().any(|d| d == &diff_norm)
        });

    let mut eligible: Vec<String> = Vec::new();
    for entry in cell_entries {
        let ag = &entry.agent;
        if !is_available_for_job(ag) {
            continue;
        }
        if specialist_ag == Some(ag.as_str())
            && !specialist_under_reserve
            && !specialist_in_council_scope
        {
            continue;
        }
        if !eligible.iter().any(|existing| existing == ag) {
            eligible.push(ag.clone());
        }
    }

    if let Some(sp) = specialist_ag {
        if specialist_primary_ui_build {
            let mut next = Vec::with_capacity(eligible.len() + 1);
            next.push(sp.to_owned());
            for ag in eligible {
                if ag != sp {
                    next.push(ag);
                }
            }
            eligible = next;
            policy_rank.insert(sp.to_owned(), -1);
            thinking_by_agent.insert(sp.to_owned(), "high".to_owned());
        } else if specialist_second_hard_judge && !eligible.iter().any(|a| a == sp) {
            let insert_pos = usize::from(!eligible.is_empty());
            eligible.insert(insert_pos, sp.to_owned());
            policy_rank.insert(sp.to_owned(), 1);
            thinking_by_agent.insert(sp.to_owned(), "high".to_owned());
        }
    }

    // Primary pool 5h > 80% pacing (deprioritize reading builds first; NEVER plan/judge)
    let pool_prov = policy.roles.primary_pool_provider.as_deref();
    let pool_pq = pool_prov.and_then(|p| quotas.get(p));
    let pool_5h_tight = pool_pq.is_some_and(|pq| {
        pq.available
            && pq
                .window_5h_used_pct
                .is_some_and(|u| u > pool_5h_throttle_pct)
    });
    let deprioritize_areas: &[String] = if policy.pool_throttle_rules.deprioritize_areas.is_empty()
    {
        &[]
    } else {
        &policy.pool_throttle_rules.deprioritize_areas
    };
    let in_deprioritized_area = if deprioritize_areas.is_empty() {
        area_norm == "reading"
    } else {
        deprioritize_areas.iter().any(|a| a == &area_norm)
    };
    let in_protected_role = if policy.pool_throttle_rules.protected_roles.is_empty() {
        role_norm == "plan" || role_norm == "judge"
    } else {
        policy
            .pool_throttle_rules
            .protected_roles
            .iter()
            .any(|r| r == &role_norm)
    };
    let pool_5h_deprioritize = pool_5h_tight && in_deprioritized_area && !in_protected_role;

    let build_success = |chosen: String,
                         thinking: String,
                         second: Option<String>,
                         third: Option<String>,
                         reason: String,
                         pair: Option<Vec<String>>,
                         blind_pair_required: bool,
                         time_factor_applied: bool,
                         walls: Vec<String>|
     -> AgentPickDecision {
        let base_agent = policy
            .normalize_agent(&chosen)
            .unwrap_or_else(|| chosen.clone());
        let info = policy.agents.get(&base_agent);
        let provider = info.map(|i| i.provider.clone());
        let t3_provider = info.map(|i| i.t3_provider.clone());
        let t3_model = info.map(|i| i.t3_model.clone());
        let chosen_q_status = provider
            .as_deref()
            .and_then(|p| quotas.get(p))
            .map_or_else(|| "unknown".to_owned(), |pq| pq.quota_status.clone());
        AgentPickDecision {
            schema_version: SCHEMA_VERSION,
            refused: false,
            wall_violation: None,
            agent: Some(chosen.clone()),
            chosen: Some(chosen),
            thinking: Some(thinking),
            provider,
            t3_provider,
            t3_model,
            reason,
            second,
            third,
            pair,
            blind_pair_required,
            walls_applied: walls,
            quota_mode: quota_mode.clone(),
            quota_status: chosen_q_status,
            provider_quota_status: provider_quota_status.clone(),
            time_budget_min,
            time_factor_applied,
            area: area_norm.clone(),
            role: role_norm.clone(),
            difficulty: diff_norm.clone(),
            private: is_private,
            all_at_home: req.all_at_home,
            shadow_only: true,
        }
    };

    // --- OWNER PICK OVERRIDE (always wins inside hard walls & cloud quota fail-closed) ---
    if let Some(owner) = owner_norm {
        walls_applied.push("owner_pick".to_owned());
        let owner_info = policy.agents.get(&owner);
        let owner_is_local = owner_info.is_some_and(|i| i.is_local);
        let owner_thinking = thinking_by_agent.get(&owner).cloned().unwrap_or_else(|| {
            owner_info.map_or_else(|| "high".to_owned(), |i| i.default_thinking.clone())
        });
        let owner_pq = owner_info.and_then(|i| quotas.get(&i.provider));

        // Cloud owner_pick quota wall (Coordinator ruling 2026-12-31 04:09 AM ET):
        // Fail closed whenever cloud quota is missing/stale/unavailable (unless
        // `allow_offline_policy` allows offline fallback) or >=95% exhausted (always refused).
        if !owner_is_local {
            let owner_reserved_5h_blocked = reserved_5h_fail_closed
                && owner_info.is_some_and(|i| reserved_prov == Some(i.provider.as_str()))
                && !req.allow_offline_policy;
            match owner_pq {
                Some(pq) if !pq.available => {
                    walls_applied.push("owner_pick_quota_wall".to_owned());
                    let (wall_violation, reason) = match pq.quota_status.as_str() {
                        "exhausted" => (
                            "owner_pick_quota_exhausted",
                            format!(
                                "refused: owner-pick '{owner}' blocked by exhausted cloud quota ({})",
                                pq.reason
                            ),
                        ),
                        "stale" => (
                            "owner_pick_quota_stale",
                            format!(
                                "refused: owner-pick '{owner}' blocked by stale cloud quota ({}; set allow_offline_policy to override)",
                                pq.reason
                            ),
                        ),
                        _ => (
                            "owner_pick_quota_unavailable",
                            format!(
                                "refused: owner-pick '{owner}' blocked by missing/unavailable cloud quota ({})",
                                pq.reason
                            ),
                        ),
                    };
                    return refusal_result(RefusalParams {
                        area: &area_norm,
                        role: &role_norm,
                        difficulty: &diff_norm,
                        private: is_private,
                        all_at_home: req.all_at_home,
                        wall_violation,
                        reason,
                        walls_applied,
                        quota_mode: &quota_mode,
                        quota_status: pq.quota_status.as_str(),
                        provider_quota_status,
                        time_budget_min,
                    });
                }
                Some(pq)
                    if pq
                        .max_used_pct
                        .is_some_and(|used| used >= policy.thresholds.exhausted_pct) =>
                {
                    walls_applied.push("owner_pick_quota_wall".to_owned());
                    return refusal_result(RefusalParams {
                        area: &area_norm,
                        role: &role_norm,
                        difficulty: &diff_norm,
                        private: is_private,
                        all_at_home: req.all_at_home,
                        wall_violation: "owner_pick_quota_exhausted",
                        reason: format!(
                            "refused: owner-pick '{owner}' blocked by exhausted cloud quota ({})",
                            pq.reason
                        ),
                        walls_applied,
                        quota_mode: &quota_mode,
                        quota_status: "exhausted",
                        provider_quota_status,
                        time_budget_min,
                    });
                }
                None => {
                    walls_applied.push("owner_pick_quota_wall".to_owned());
                    return refusal_result(RefusalParams {
                        area: &area_norm,
                        role: &role_norm,
                        difficulty: &diff_norm,
                        private: is_private,
                        all_at_home: req.all_at_home,
                        wall_violation: "owner_pick_quota_unavailable",
                        reason: format!(
                            "refused: owner-pick '{owner}' blocked by unknown cloud provider quota"
                        ),
                        walls_applied,
                        quota_mode: &quota_mode,
                        quota_status: "unknown",
                        provider_quota_status,
                        time_budget_min,
                    });
                }
                Some(pq) if owner_reserved_5h_blocked => {
                    walls_applied.push("owner_pick_quota_wall".to_owned());
                    return refusal_result(RefusalParams {
                        area: &area_norm,
                        role: &role_norm,
                        difficulty: &diff_norm,
                        private: is_private,
                        all_at_home: req.all_at_home,
                        wall_violation: "owner_pick_quota_unavailable",
                        reason: format!(
                            "refused: owner-pick '{owner}' blocked by unknown reserved-provider 5h quota ({})",
                            pq.reason
                        ),
                        walls_applied,
                        quota_mode: &quota_mode,
                        quota_status: pq.quota_status.as_str(),
                        provider_quota_status,
                        time_budget_min,
                    });
                }
                Some(_) => {}
            }
        }

        let mut others: Vec<String> = eligible
            .iter()
            .filter(|a| a.as_str() != owner.as_str())
            .cloned()
            .collect();
        if others.is_empty() {
            let mut fallback_agents: Vec<(&String, &PolicyAgent)> =
                policy.agents.iter().collect();
            fallback_agents
                .sort_by(|(a, ia), (b, ib)| ia.cost_rank.cmp(&ib.cost_rank).then_with(|| a.cmp(b)));
            for (ag, _) in fallback_agents {
                if ag != &owner && is_available_for_job(ag) {
                    others.push(ag.clone());
                }
            }
        }

        if dual_review {
            if let Some(partner) = others.iter().find(|a| a.as_str() != owner.as_str()).cloned() {
                let third = others
                    .iter()
                    .find(|a| a.as_str() != owner.as_str() && a.as_str() != partner.as_str())
                    .cloned();
                let reason = format!(
                    "owner-pick override: {owner}; paired with distinct reviewer {partner}"
                );
                // Defensive pair invariant + universal door_security blind-pair wall.
                if owner != partner {
                    return build_success(
                        owner.clone(),
                        owner_thinking,
                        Some(partner.clone()),
                        third,
                        reason,
                        Some(vec![owner, partner]),
                        true,
                        false,
                        walls_applied,
                    );
                }
            }
            if policy.roles.blind_pair_agent.as_deref() == Some(owner.as_str())
                && passes_hard_walls(&owner)
            {
                let p1 = format!("{owner}#1");
                let p2 = format!("{owner}#2");
                let titled = title_case(&owner);
                let reason = format!(
                    "owner-pick override: {owner}; two separate blind {titled} instances required"
                );
                if p1 != p2 {
                    return build_success(
                        p1.clone(),
                        owner_thinking,
                        Some(p2.clone()),
                        None,
                        reason,
                        Some(vec![p1, p2]),
                        true,
                        false,
                        walls_applied,
                    );
                }
            }
            return refusal_result(RefusalParams {
                area: &area_norm,
                role: &role_norm,
                difficulty: &diff_norm,
                private: is_private,
                all_at_home: req.all_at_home,
                wall_violation: "door_security_insufficient_reviewers",
                reason: "refused: door_security judge requires two distinct non-builder reviewers"
                    .to_owned(),
                walls_applied,
                quota_mode: &quota_mode,
                quota_status: "not_evaluated",
                provider_quota_status: BTreeMap::new(),
                time_budget_min: None,
            });
        }

        let second = others.first().cloned();
        let third = others.get(1).cloned();
        let reason = format!("owner-pick override: {owner}");
        return build_success(
            owner,
            owner_thinking,
            second,
            third,
            reason,
            None,
            false,
            false,
            walls_applied,
        );
    }

    // --- SPECIAL HARD WALL: door_security + judge requires TWO distinct blind reviewers ---
    if dual_review {
        if local_only_wall {
            let local_reviewers: BTreeSet<&str> = eligible
                .iter()
                .filter(|a| policy.agents.get(a.as_str()).is_some_and(|i| i.is_local))
                .map(String::as_str)
                .collect();
            if local_reviewers.len() < 2 {
                let reason = if is_private {
                    "refused: private door_security judge requires two distinct local reviewers"
                } else {
                    "refused: all-at-home door_security judge requires two distinct local reviewers"
                };
                return refusal_result(RefusalParams {
                    area: &area_norm,
                    role: &role_norm,
                    difficulty: &diff_norm,
                    private: is_private,
                    all_at_home: req.all_at_home,
                    wall_violation: "door_security_insufficient_reviewers",
                    reason: reason.to_owned(),
                    walls_applied,
                    quota_mode: &quota_mode,
                    quota_status: "not_evaluated",
                    provider_quota_status: BTreeMap::new(),
                    time_budget_min: None,
                });
            }
        }

        let reserved_agents_available = eligible.iter().any(|a| {
            policy
                .agents
                .get(a.as_str())
                .is_some_and(|i| reserved_prov == Some(i.provider.as_str()))
        });
        if !reserved_agents_available {
            if let Some(blind_ag) = policy.roles.blind_pair_agent.as_deref() {
                if eligible.iter().any(|a| a == blind_ag) {
                    let fallback_third = eligible.iter().find(|a| a.as_str() != blind_ag).cloned();
                    let reserved_why = if reserved_5h_fail_closed {
                        reserved_pq.map_or("excluded", |pq| pq.reason.as_str())
                    } else if let Some(pq) = reserved_pq {
                        if !pq.available {
                            pq.reason.as_str()
                        } else {
                            "excluded"
                        }
                    } else {
                        "excluded"
                    };
                    let reason_prefix = if area_completed_count < few_min {
                        "baseline policy table (few results); "
                    } else {
                        ""
                    };
                    let p1 = format!("{blind_ag}#1");
                    let p2 = format!("{blind_ag}#2");
                    let titled = title_case(blind_ag);
                    let rp_name = reserved_prov.unwrap_or("reserved");
                    let thinking = thinking_by_agent
                        .get(blind_ag)
                        .cloned()
                        .unwrap_or_else(|| "high".to_owned());
                    let reason = format!(
                        "{reason_prefix}door_security dual blind {titled} pair ({rp_name} {reserved_why})"
                    );
                    if p1 != p2 {
                        return build_success(
                            p1.clone(),
                            thinking,
                            Some(p2.clone()),
                            fallback_third,
                            reason,
                            Some(vec![p1, p2]),
                            true,
                            false,
                            walls_applied,
                        );
                    }
                }
            }
        }

        if let Some(first) = eligible.first().cloned() {
            if let Some(second) = eligible
                .iter()
                .skip(1)
                .find(|a| a.as_str() != first.as_str())
                .cloned()
            {
                let third = eligible
                    .iter()
                    .find(|a| a.as_str() != first.as_str() && a.as_str() != second.as_str())
                    .cloned();
                let reason_prefix = if area_completed_count < few_min {
                    "baseline policy table (few results); "
                } else {
                    ""
                };
                let thinking = thinking_by_agent
                    .get(&first)
                    .cloned()
                    .unwrap_or_else(|| "high".to_owned());
                let reason = format!(
                    "{reason_prefix}door_security dual distinct reviewers ({first} + {second})"
                );
                // Defensive pair invariant + universal door_security blind-pair wall
                // (Coordinator ruling 2026-12-31 04:09 AM ET).
                if first != second {
                    return build_success(
                        first.clone(),
                        thinking,
                        Some(second.clone()),
                        third,
                        reason,
                        Some(vec![first, second]),
                        true,
                        false,
                        walls_applied,
                    );
                }
            }
        }

        return refusal_result(RefusalParams {
            area: &area_norm,
            role: &role_norm,
            difficulty: &diff_norm,
            private: is_private,
            all_at_home: req.all_at_home,
            wall_violation: "door_security_insufficient_reviewers",
            reason: "refused: fewer than two distinct eligible reviewers for door_security judge"
                .to_owned(),
            walls_applied,
            quota_mode: &quota_mode,
            quota_status: "not_evaluated",
            provider_quota_status: BTreeMap::new(),
            time_budget_min: None,
        });
    }

    // --- NO ELIGIBLE CANDIDATES -> FAIL CLOSED ---
    let Some(baseline_top) = eligible.first().cloned() else {
        return refusal_result(RefusalParams {
            area: &area_norm,
            role: &role_norm,
            difficulty: &diff_norm,
            private: is_private,
            all_at_home: req.all_at_home,
            wall_violation: "no_eligible_agent",
            reason: "refused: no eligible agent passed hard walls and quota availability"
                .to_owned(),
            walls_applied,
            quota_mode: &quota_mode,
            quota_status: "not_evaluated",
            provider_quota_status: BTreeMap::new(),
            time_budget_min: None,
        });
    };

    // --- PRIVATE OR ALL-AT-HOME JOB: ONLY LOCAL REMAINS ---
    if local_only_wall {
        let chosen = baseline_top;
        let second = eligible.get(1).cloned();
        let third = eligible.get(2).cloned();
        let thinking = thinking_by_agent
            .get(&chosen)
            .cloned()
            .unwrap_or_else(|| "medium".to_owned());
        let reason = if is_private {
            "private wall active: home/local model only (cloud forbidden)".to_owned()
        } else {
            "all-at-home wall active: home/local model only (cloud forbidden)".to_owned()
        };
        return build_success(
            chosen,
            thinking,
            second,
            third,
            reason,
            None,
            false,
            false,
            walls_applied,
        );
    }

    // --- STEP 3 & 4: PACING, ESCALATION, STEP-DOWN, NORMAL RANKING ---
    if pool_5h_deprioritize {
        let mut non_pool: Vec<String> = eligible
            .iter()
            .filter(|a| {
                policy
                    .agents
                    .get(a.as_str())
                    .is_some_and(|i| pool_prov != Some(i.provider.as_str()))
            })
            .cloned()
            .collect();
        let pool_only: Vec<String> = eligible
            .iter()
            .filter(|a| {
                policy
                    .agents
                    .get(a.as_str())
                    .is_some_and(|i| pool_prov == Some(i.provider.as_str()))
            })
            .cloned()
            .collect();

        if !non_pool.is_empty() {
            non_pool.sort_by(|a, b| {
                let ia = policy.agents.get(a);
                let ib = policy.agents.get(b);
                let ka = (
                    u8::from(ia.is_some_and(|i| i.is_local)),
                    policy_rank.get(a).copied().unwrap_or(99),
                    ia.map_or(u32::MAX, |i| i.cost_rank),
                    a.as_str(),
                );
                let kb = (
                    u8::from(ib.is_some_and(|i| i.is_local)),
                    policy_rank.get(b).copied().unwrap_or(99),
                    ib.map_or(u32::MAX, |i| i.cost_rank),
                    b.as_str(),
                );
                ka.cmp(&kb)
            });
            let mut ranked = non_pool;
            ranked.extend(pool_only);
            if let Some(chosen) = ranked.first().cloned() {
                let chosen_thinking = thinking_by_agent.get(&chosen).cloned().unwrap_or_else(|| {
                    policy
                        .agents
                        .get(&chosen)
                        .map_or_else(|| "medium".to_owned(), |i| i.default_thinking.clone())
                });
                let reason_prefix = if area_completed_count < few_min {
                    "baseline policy table (few results); "
                } else {
                    ""
                };
                let used_5h = pool_pq.and_then(|pq| pq.window_5h_used_pct).unwrap_or(0.0);
                let reason = format!(
                    "{reason_prefix}{} 5h pacing ({used_5h:.1}% > {pool_5h_throttle_pct:.0}%): deprioritized {area_norm} {role_norm} to {chosen}",
                    policy.roles.primary_pool_label
                );
                return build_success(
                    chosen,
                    chosen_thinking,
                    ranked.get(1).cloned(),
                    ranked.get(2).cloned(),
                    reason,
                    None,
                    false,
                    false,
                    walls_applied,
                );
            }
        }
    }

    let baseline_perf = perf_map.get(&baseline_top);
    let mut chosen_thinking = thinking_by_agent
        .get(&baseline_top)
        .cloned()
        .unwrap_or_else(|| "high".to_owned());

    let cloud_eligible: Vec<String> = eligible
        .iter()
        .filter(|a| policy.agents.get(a.as_str()).is_some_and(|i| !i.is_local))
        .cloned()
        .collect();

    // Rule A: 2 consecutive failures of same kind -> ESCALATE to next stronger model
    if let Some(bp) = baseline_perf {
        if bp.consecutive_failures >= esc_fails {
            let base_strength = policy
                .agents
                .get(&baseline_top)
                .map_or(0, |i| i.strength_rank);
            let mut stronger: Vec<String> = cloud_eligible
                .iter()
                .filter(|a| {
                    let s = policy.agents.get(a.as_str()).map_or(0, |i| i.strength_rank);
                    let f = perf_map.get(a.as_str()).map_or(0, |p| p.consecutive_failures);
                    s > base_strength && f < esc_fails
                })
                .cloned()
                .collect();
            stronger.sort_by(|a, b| {
                let ia = policy.agents.get(a);
                let ib = policy.agents.get(b);
                let ka = (
                    ia.map_or(u32::MAX, |i| i.strength_rank),
                    ia.map_or(u32::MAX, |i| i.cost_rank),
                    a.as_str(),
                );
                let kb = (
                    ib.map_or(u32::MAX, |i| i.strength_rank),
                    ib.map_or(u32::MAX, |i| i.cost_rank),
                    b.as_str(),
                );
                ka.cmp(&kb)
            });

            if stronger.is_empty() {
                let mut all_agents: Vec<(&String, &PolicyAgent)> = policy.agents.iter().collect();
                all_agents.sort_by(|(a, ia), (b, ib)| {
                    ia.strength_rank
                        .cmp(&ib.strength_rank)
                        .then_with(|| ia.cost_rank.cmp(&ib.cost_rank))
                        .then_with(|| a.cmp(b))
                });
                for (ag, info) in all_agents {
                    if info.is_local || info.strength_rank <= base_strength {
                        continue;
                    }
                    if area_norm == "engine" && reserved_prov == Some(info.provider.as_str()) {
                        continue;
                    }
                    if specialist_ag == Some(ag.as_str()) {
                        let ok = (specialist_primary_ui_build || specialist_second_hard_judge)
                            || (policy.is_scarce_allowed(ag, &area_norm, &role_norm, &diff_norm)
                                && (specialist_under_reserve || specialist_in_council_scope));
                        if !ok {
                            continue;
                        }
                    } else if !policy.is_scarce_allowed(ag, &area_norm, &role_norm, &diff_norm) {
                        continue;
                    }
                    if !passes_hard_walls(ag)
                        || !quotas.get(&info.provider).is_some_and(|pq| pq.available)
                    {
                        continue;
                    }
                    if reserved_5h_fail_closed && reserved_prov == Some(info.provider.as_str()) {
                        continue;
                    }
                    if perf_map
                        .get(ag)
                        .is_some_and(|p| p.consecutive_failures >= esc_fails)
                    {
                        continue;
                    }
                    stronger.push(ag.clone());
                }
            }

            if let Some(chosen) = stronger.first().cloned() {
                let thinking = thinking_by_agent.get(&chosen).cloned().unwrap_or_else(|| {
                    policy
                        .agents
                        .get(&chosen)
                        .map_or_else(|| "high".to_owned(), |i| i.default_thinking.clone())
                });
                let mut ranked = Vec::with_capacity(eligible.len() + 1);
                ranked.push(chosen.clone());
                for a in &eligible {
                    if a != &chosen {
                        ranked.push(a.clone());
                    }
                }
                let reason = format!(
                    "escalated from {baseline_top} to {chosen} after {} consecutive failures in {area_norm}/{role_norm}",
                    bp.consecutive_failures
                );
                return build_success(
                    chosen,
                    thinking,
                    ranked.get(1).cloned(),
                    ranked.get(2).cloned(),
                    reason,
                    None,
                    false,
                    false,
                    walls_applied,
                );
            }

            chosen_thinking = bump_thinking(&chosen_thinking);
            let reason = format!(
                "escalated thinking on {baseline_top} to {chosen_thinking} after {} consecutive failures (no stronger model eligible)",
                bp.consecutive_failures
            );
            return build_success(
                baseline_top,
                chosen_thinking,
                eligible.get(1).cloned(),
                eligible.get(2).cloned(),
                reason,
                None,
                false,
                false,
                walls_applied,
            );
        }

        // Rule B: 3 consecutive first-try passes -> STEP DOWN to faster/cheaper cloud model
        if bp.consecutive_first_passes >= step_passes {
            let base_cost = policy
                .agents
                .get(&baseline_top)
                .map_or(0, |i| i.cost_rank);
            let mut cheaper_cloud: Vec<String> = cloud_eligible
                .iter()
                .filter(|a| {
                    let c = policy.agents.get(a.as_str()).map_or(u32::MAX, |i| i.cost_rank);
                    let f = perf_map.get(a.as_str()).map_or(0, |p| p.consecutive_failures);
                    c < base_cost && f < esc_fails
                })
                .cloned()
                .collect();
            cheaper_cloud.sort_by(|a, b| {
                let ca = policy.agents.get(a).map_or(0, |i| i.cost_rank);
                let cb = policy.agents.get(b).map_or(0, |i| i.cost_rank);
                cb.cmp(&ca).then_with(|| a.cmp(b))
            });

            if cheaper_cloud.is_empty() {
                let mut all_agents: Vec<(&String, &PolicyAgent)> = policy.agents.iter().collect();
                all_agents.sort_by(|(a, ia), (b, ib)| {
                    ib.cost_rank.cmp(&ia.cost_rank).then_with(|| a.cmp(b))
                });
                for (ag, info) in all_agents {
                    if info.is_local || info.scarce || info.cost_rank >= base_cost {
                        continue;
                    }
                    if area_norm == "engine" && reserved_prov == Some(info.provider.as_str()) {
                        continue;
                    }
                    if !passes_hard_walls(ag)
                        || !quotas.get(&info.provider).is_some_and(|pq| pq.available)
                    {
                        continue;
                    }
                    if reserved_5h_fail_closed && reserved_prov == Some(info.provider.as_str()) {
                        continue;
                    }
                    if perf_map
                        .get(ag)
                        .is_some_and(|p| p.consecutive_failures >= esc_fails)
                    {
                        continue;
                    }
                    cheaper_cloud.push(ag.clone());
                }
            }

            if let Some(chosen) = cheaper_cloud.first().cloned() {
                let thinking = thinking_by_agent.get(&chosen).cloned().unwrap_or_else(|| {
                    policy
                        .agents
                        .get(&chosen)
                        .map_or_else(|| "medium".to_owned(), |i| i.default_thinking.clone())
                });
                let mut ranked = Vec::with_capacity(eligible.len() + 1);
                ranked.push(chosen.clone());
                for a in &eligible {
                    if a != &chosen {
                        ranked.push(a.clone());
                    }
                }
                let reason = format!(
                    "stepped down from {baseline_top} to {chosen} after {} consecutive first-try passes in {area_norm}/{role_norm}",
                    bp.consecutive_first_passes
                );
                return build_success(
                    chosen,
                    thinking,
                    ranked.get(1).cloned(),
                    ranked.get(2).cloned(),
                    reason,
                    None,
                    false,
                    false,
                    walls_applied,
                );
            }
        }
    }

    // Rule C: Normal 4-factor deterministic ranking
    let few_results = area_completed_count < few_min;
    let mut reason_parts: Vec<String> = Vec::new();
    if few_results {
        reason_parts.push("baseline policy table (few results)".to_owned());
    }

    let first_eligible = baseline_top;
    let mut ranked = eligible;
    ranked.sort_by(|a, b| {
        compare_candidates(
            a,
            b,
            policy,
            &quotas,
            perf_map,
            &policy_rank,
            &first_eligible,
            specialist_primary_ui_build,
            few_results,
            few_min,
            esc_fails,
            tight_time_budget,
        )
    });

    if let Some(sp) = specialist_ag {
        if specialist_second_hard_judge
            && ranked.iter().any(|a| a == sp)
            && ranked.first().map(String::as_str) != Some(sp)
        {
            if let Some(top) = ranked.first().cloned() {
                let mut next = Vec::with_capacity(ranked.len());
                next.push(top);
                next.push(sp.to_owned());
                for ag in ranked.into_iter().skip(1) {
                    if ag != sp {
                        next.push(ag);
                    }
                }
                ranked = next;
            }
        }
    }

    let chosen = ranked.first().cloned().unwrap_or_default();
    let chosen_info = policy.agents.get(&chosen);
    let chosen_pq = chosen_info.and_then(|i| quotas.get(&i.provider));
    let final_thinking = thinking_by_agent.get(&chosen).cloned().unwrap_or_else(|| {
        chosen_info.map_or_else(|| "high".to_owned(), |i| i.default_thinking.clone())
    });

    let chosen_is_local = chosen_info.is_some_and(|i| i.is_local);
    let chosen_is_scarce = chosen_info.is_some_and(|i| i.scarce);

    if tight_time_budget && !chosen_is_local {
        if let Some(tb) = time_budget_min {
            reason_parts.push(format!(
                "tight time budget ({}m): latency-ranked",
                format_py_general(tb)
            ));
        }
    }
    if reserved_5h_missing_high_7d
        && role_norm == "plan"
        && chosen_info.is_some_and(|i| reserved_prov == Some(i.provider.as_str()))
    {
        let w7d = reserved_pq
            .and_then(|pq| pq.window_7d_used_pct)
            .unwrap_or(0.0);
        let rp_name = reserved_prov.unwrap_or("reserved");
        reason_parts.push(format!(
            "{rp_name} 5h unknown (7d={w7d:.1}%>=85%): council seat allowed below 95%"
        ));
    }
    if !chosen_is_local && !chosen_is_scarce {
        if let Some(pq) = chosen_pq {
            if pq.near_reset {
                let hrs = pq.reset_in_hours.map_or_else(
                    || "None".to_owned(),
                    format_py_float,
                );
                reason_parts.push(format!("near-reset allowance ({hrs}h)"));
            }
        }
    }
    let rp_name = reserved_prov.unwrap_or("reserved");
    if specialist_primary_ui_build && specialist_ag == Some(chosen.as_str()) {
        reason_parts.push(format!(
            "{rp_name} out: {chosen} primary for hard {area_norm} {role_norm} (under {specialist_reserve_pct:.0}% council reserve)"
        ));
    } else if specialist_second_hard_judge
        && (ranked.get(1).map(String::as_str) == specialist_ag
            || specialist_ag == Some(chosen.as_str()))
    {
        if let Some(sp) = specialist_ag {
            reason_parts.push(format!(
                "{rp_name} out: {sp} enabled as second reader/judge on hard work"
            ));
        }
    }
    if chosen_is_local {
        reason_parts.push(format!("cloud unavailable ({quota_mode}); local fallback"));
    } else {
        reason_parts.push(format!("{chosen} selected for {area_norm}/{role_norm}/{diff_norm}"));
    }

    build_success(
        chosen,
        final_thinking,
        ranked.get(1).cloned(),
        ranked.get(2).cloned(),
        reason_parts.join("; "),
        None,
        false,
        tight_time_budget,
        walls_applied,
    )
}

#[allow(clippy::too_many_arguments)]
fn compare_candidates(
    a: &str,
    b: &str,
    policy: &AgentPickerPolicy,
    quotas: &BTreeMap<String, ProviderQuota>,
    perf_map: &BTreeMap<String, AgentPerfStats>,
    policy_rank: &BTreeMap<String, i32>,
    first_eligible: &str,
    specialist_primary_ui_build: bool,
    few_results: bool,
    few_min: usize,
    esc_fails: usize,
    tight_time_budget: bool,
) -> Ordering {
    let key = |ag: &str| {
        let info = policy.agents.get(ag);
        let is_local = info.is_some_and(|i| i.is_local);
        let scarce = info.is_some_and(|i| i.scarce);
        let cost_rank = info.map_or(u32::MAX, |i| i.cost_rank);
        let pq = info.and_then(|i| quotas.get(&i.provider));
        let p = perf_map.get(ag);

        let is_local_flag = u8::from(is_local);
        let fail_penalty = u8::from(p.is_some_and(|st| st.consecutive_failures >= esc_fails));
        let specialist_primary = u8::from(
            !((specialist_primary_ui_build
                && policy.roles.specialist_agent.as_deref() == Some(ag))
                || (ag == first_eligible && scarce)),
        );
        let near_reset_pref =
            u8::from(!(!is_local && !scarce && pq.is_some_and(|q| q.near_reset)));
        let hist_penalty = u8::from(
            !few_results && p.is_some_and(|st| st.total >= few_min && st.first_pass_rate() < 0.50),
        );
        let latency_pref = if tight_time_budget {
            policy.roles.latency_ranks.get(ag).copied().unwrap_or(99)
        } else {
            0
        };
        let p_rank = policy_rank.get(ag).copied().unwrap_or(99);
        let hist_tie = if !few_results {
            p.filter(|st| st.total >= few_min)
                .map_or(0.0, |st| -py_round(st.first_pass_rate(), 4))
        } else {
            0.0
        };
        (
            is_local_flag,
            fail_penalty,
            specialist_primary,
            hist_penalty,
            latency_pref,
            near_reset_pref,
            p_rank,
            hist_tie,
            cost_rank,
        )
    };

    let ka = key(a);
    let kb = key(b);
    ka.0.cmp(&kb.0)
        .then_with(|| ka.1.cmp(&kb.1))
        .then_with(|| ka.2.cmp(&kb.2))
        .then_with(|| ka.3.cmp(&kb.3))
        .then_with(|| ka.4.cmp(&kb.4))
        .then_with(|| ka.5.cmp(&kb.5))
        .then_with(|| ka.6.cmp(&kb.6))
        .then_with(|| ka.7.total_cmp(&kb.7))
        .then_with(|| ka.8.cmp(&kb.8))
        .then_with(|| a.cmp(b))
}

fn evaluate_quotas(
    source: &QuotaInput,
    now_unix_s: i64,
    policy: &AgentPickerPolicy,
    allow_offline_policy: bool,
) -> (BTreeMap<String, ProviderQuota>, String) {
    let stale_min = policy.thresholds.stale_minutes.min(DEFAULT_STALE_MINUTES);
    let exhausted_pct = policy.thresholds.exhausted_pct;
    let near_reset_hours = policy.thresholds.near_reset_hours;
    let near_reset_max_used = policy.thresholds.near_reset_max_used_pct;
    let local_prov = &policy.roles.local_provider;

    let mut result: BTreeMap<String, ProviderQuota> = BTreeMap::new();
    result.insert(
        local_prov.clone(),
        ProviderQuota {
            available: true,
            reason: "local_always_available".to_owned(),
            max_used_pct: Some(0.0),
            window_5h_used_pct: Some(0.0),
            window_7d_used_pct: Some(0.0),
            near_reset: false,
            reset_in_hours: None,
            quota_status: "local".to_owned(),
        },
    );

    let fail_all_cloud = |mut res: BTreeMap<String, ProviderQuota>,
                          reason: &str,
                          mode: &str|
     -> (BTreeMap<String, ProviderQuota>, String) {
        for prov in &policy.roles.cloud_providers {
            res.insert(
                prov.clone(),
                ProviderQuota {
                    available: allow_offline_policy,
                    reason: if allow_offline_policy {
                        "offline_policy_allowed".to_owned()
                    } else {
                        reason.to_owned()
                    },
                    max_used_pct: None,
                    window_5h_used_pct: None,
                    window_7d_used_pct: None,
                    near_reset: false,
                    reset_in_hours: None,
                    quota_status: if allow_offline_policy {
                        "offline_policy".to_owned()
                    } else {
                        "unknown".to_owned()
                    },
                },
            );
        }
        let final_mode = if allow_offline_policy {
            "offline_policy".to_owned()
        } else {
            mode.to_owned()
        };
        (res, final_mode)
    };

    let records: Vec<QuotaReadingRecord> = match source {
        QuotaInput::Omitted => {
            return fail_all_cloud(
                result,
                "quota_path_omitted_fail_closed",
                "fail_closed_no_quota",
            );
        }
        QuotaInput::MissingFile => {
            return fail_all_cloud(
                result,
                "quota_file_missing_fail_closed",
                "fail_closed_missing_quota",
            );
        }
        QuotaInput::Readings(recs) => recs.clone(),
        QuotaInput::Jsonl(raw) => parse_quota_jsonl_records(raw),
    };

    let mut latest_readings: BTreeMap<(String, String), QuotaWindow> = BTreeMap::new();
    let mut latest_unavail: BTreeMap<String, (f64, String)> = BTreeMap::new();
    let mut valid_records: usize = 0;

    for rec in records {
        if rec.kind.as_deref() == Some("meta") {
            valid_records += 1;
            continue;
        }
        let Some(raw_prov) = rec.provider.as_deref() else {
            continue;
        };
        let provider = raw_prov.trim().to_ascii_lowercase();
        if provider.is_empty() {
            continue;
        }
        let Some(observed_s) = rec.observed_at.as_deref().and_then(parse_iso_unix_s) else {
            continue;
        };

        let kind = rec.kind.as_deref();
        if !matches!(kind, None | Some("reading" | "unavailable")) {
            continue;
        }
        if rec.scope.is_some() {
            continue;
        }

        let status_lower = rec
            .status
            .as_deref()
            .unwrap_or("ok")
            .to_ascii_lowercase();
        if kind == Some("unavailable")
            || matches!(status_lower.as_str(), "error" | "unavailable" | "failed")
        {
            valid_records += 1;
            let reason_str = rec
                .reason
                .as_deref()
                .filter(|s| !s.is_empty())
                .or(rec.status.as_deref().filter(|s| !s.is_empty()))
                .unwrap_or("unavailable")
                .to_owned();
            let replace = latest_unavail
                .get(&provider)
                .is_none_or(|(prev_obs, _)| observed_s >= *prev_obs);
            if replace {
                latest_unavail.insert(provider, (observed_s, reason_str));
            }
            continue;
        }

        let Some(raw_window) = rec.window.as_deref() else {
            continue;
        };
        let window = raw_window.trim().to_owned();
        if window.is_empty() {
            continue;
        }
        let Some(used_f) = rec.used_pct else {
            continue;
        };
        if !used_f.is_finite() || used_f < 0.0 {
            continue;
        }
        let win_mins = match rec.window_minutes {
            Some(m) if m > 0 => m,
            _ if window == "5h" => 300,
            _ if window == "7d" => 10_080,
            _ => 1_440,
        };
        let resets_at_s = rec.resets_at.as_deref().and_then(parse_iso_unix_s);
        valid_records += 1;

        let key = (provider, window.clone());
        let replace = latest_readings
            .get(&key)
            .is_none_or(|prev| observed_s >= prev.observed_at_s);
        if replace {
            latest_readings.insert(
                key,
                QuotaWindow {
                    window,
                    window_minutes: win_mins,
                    used_pct: used_f,
                    observed_at_s: observed_s,
                    resets_at_s,
                    status: status_lower,
                },
            );
        }
    }

    if valid_records == 0 {
        return fail_all_cloud(result, "quota_empty_fail_closed", "fail_closed_empty");
    }

    #[allow(clippy::cast_precision_loss)]
    let now_s = now_unix_s as f64;
    let stale_delta_s = stale_min * 60.0;

    for prov in &policy.roles.cloud_providers {
        let prov_norm = prov.trim().to_ascii_lowercase();
        let mut prov_windows: Vec<&QuotaWindow> = latest_readings
            .iter()
            .filter(|((p, _), _)| p == prov || p == &prov_norm)
            .map(|(_, qw)| qw)
            .collect();
        let had_direct_primary_windows = !prov_windows.is_empty();
        let fbs = policy
            .provider_fallbacks
            .get(prov)
            .or_else(|| policy.provider_fallbacks.get(&prov_norm));
        if !had_direct_primary_windows {
            if let Some(fbs) = fbs {
                for fb in fbs {
                    let fb_norm = fb.trim().to_ascii_lowercase();
                    let fb_wins: Vec<&QuotaWindow> = latest_readings
                        .iter()
                        .filter(|((p, _), _)| p == fb || p == &fb_norm)
                        .map(|(_, qw)| qw)
                        .collect();
                    if !fb_wins.is_empty() {
                        prov_windows = fb_wins;
                        break;
                    }
                }
            }
        }

        let lookup_unavail = |key: &str| -> Option<&(f64, String)> {
            latest_unavail
                .get(key)
                .or_else(|| latest_unavail.get(&key.trim().to_ascii_lowercase()))
        };

        let unavail_entry = if had_direct_primary_windows {
            lookup_unavail(prov)
        } else {
            let mut best: Option<(bool, &(f64, String))> =
                lookup_unavail(prov).map(|entry| (true, entry));
            if let Some(fbs) = fbs {
                for fb in fbs {
                    if let Some(entry) = lookup_unavail(fb) {
                        let replace = match best {
                            None => true,
                            Some((best_is_primary, (best_obs, best_reason))) => {
                                match entry.0.total_cmp(best_obs) {
                                    Ordering::Greater => true,
                                    Ordering::Less => false,
                                    Ordering::Equal => {
                                        !best_is_primary && entry.1.as_str() < best_reason.as_str()
                                    }
                                }
                            }
                        };
                        if replace {
                            best = Some((false, entry));
                        }
                    }
                }
            }
            best.map(|(_, entry)| entry)
        };

        if prov_windows.is_empty() {
            if let Some((_, r)) = unavail_entry {
                // Explicit provider-unavailable record with no reading windows stays
                // refused even when `allow_offline_policy` is true.
                result.insert(
                    prov.clone(),
                    ProviderQuota {
                        available: false,
                        reason: format!("provider_unavailable:{r}"),
                        max_used_pct: None,
                        window_5h_used_pct: None,
                        window_7d_used_pct: None,
                        near_reset: false,
                        reset_in_hours: None,
                        quota_status: "unavailable".to_owned(),
                    },
                );
            } else {
                // Genuinely missing quota readings for this provider: offline fallback
                // is permitted only when `allow_offline_policy` is explicitly set.
                result.insert(
                    prov.clone(),
                    ProviderQuota {
                        available: allow_offline_policy,
                        reason: if allow_offline_policy {
                            "offline_policy_allowed".to_owned()
                        } else {
                            "no_quota_readings_fail_closed".to_owned()
                        },
                        max_used_pct: None,
                        window_5h_used_pct: None,
                        window_7d_used_pct: None,
                        near_reset: false,
                        reset_in_hours: None,
                        quota_status: if allow_offline_policy {
                            "offline_policy".to_owned()
                        } else {
                            "unavailable".to_owned()
                        },
                    },
                );
            }
            continue;
        }

        let newest_obs = prov_windows
            .iter()
            .map(|w| w.observed_at_s)
            .fold(f64::NEG_INFINITY, f64::max);
        let oldest_obs = prov_windows
            .iter()
            .map(|w| w.observed_at_s)
            .fold(f64::INFINITY, f64::min);

        let win_5h_used = prov_windows
            .iter()
            .filter(|w| w.window == "5h" || w.window_minutes == 300)
            .map(|w| w.used_pct)
            .reduce(f64::max)
            .map(|v| py_round(v, 4));
        let win_7d_used = prov_windows
            .iter()
            .filter(|w| w.window == "7d" || w.window_minutes == 10_080)
            .map(|w| w.used_pct)
            .reduce(f64::max)
            .map(|v| py_round(v, 4));

        if let Some((u_obs, u_reason)) = unavail_entry {
            if *u_obs >= newest_obs {
                result.insert(
                    prov.clone(),
                    ProviderQuota {
                        available: false,
                        reason: format!("provider_error:{u_reason}"),
                        max_used_pct: None,
                        window_5h_used_pct: None,
                        window_7d_used_pct: None,
                        near_reset: false,
                        reset_in_hours: None,
                        quota_status: "unavailable".to_owned(),
                    },
                );
                continue;
            }
        }

        let max_used = prov_windows
            .iter()
            .map(|w| w.used_pct)
            .fold(0.0_f64, f64::max);

        // Evaluate exhaustion (>= exhausted_pct) on any present window reading BEFORE
        // stale-offline fallback so stale >=95% readings always refuse even with
        // `allow_offline_policy == true`.
        if max_used >= exhausted_pct {
            result.insert(
                prov.clone(),
                ProviderQuota {
                    available: false,
                    reason: format!("quota_exhausted:{max_used:.1}%"),
                    max_used_pct: Some(max_used),
                    window_5h_used_pct: win_5h_used,
                    window_7d_used_pct: win_7d_used,
                    near_reset: false,
                    reset_in_hours: None,
                    quota_status: "exhausted".to_owned(),
                },
            );
            continue;
        }

        if let Some(bad) = prov_windows.iter().find(|w| w.status != "ok") {
            result.insert(
                prov.clone(),
                ProviderQuota {
                    available: false,
                    reason: format!("bad_window_status:{}", bad.status),
                    max_used_pct: Some(max_used),
                    window_5h_used_pct: win_5h_used,
                    window_7d_used_pct: win_7d_used,
                    near_reset: false,
                    reset_in_hours: None,
                    quota_status: "unavailable".to_owned(),
                },
            );
            continue;
        }

        if (now_s - oldest_obs) > stale_delta_s || (newest_obs - now_s) > FUTURE_SKEW_SECONDS {
            let age_min = py_round((now_s - oldest_obs) / 60.0, 1);
            result.insert(
                prov.clone(),
                ProviderQuota {
                    available: allow_offline_policy,
                    reason: if allow_offline_policy {
                        "offline_policy_allowed".to_owned()
                    } else {
                        format!("stale_reading:{}m", format_py_float(age_min))
                    },
                    max_used_pct: Some(max_used),
                    window_5h_used_pct: win_5h_used,
                    window_7d_used_pct: win_7d_used,
                    near_reset: false,
                    reset_in_hours: None,
                    quota_status: if allow_offline_policy {
                        "offline_policy".to_owned()
                    } else {
                        "stale".to_owned()
                    },
                },
            );
            continue;
        }

        let longest_win = prov_windows
            .iter()
            .copied()
            .max_by(|a, b| {
                a.window_minutes
                    .cmp(&b.window_minutes)
                    .then_with(|| a.window.cmp(&b.window))
            });
        let mut near_reset = false;
        let mut reset_in_hours: Option<f64> = None;
        if let Some(lw) = longest_win {
            if let Some(resets_s) = lw.resets_at_s {
                let delta_h = (resets_s - now_s) / 3600.0;
                reset_in_hours = Some(py_round(delta_h, 2));
                if delta_h > 0.0
                    && delta_h <= near_reset_hours
                    && lw.used_pct < near_reset_max_used
                {
                    near_reset = true;
                }
            }
        }

        let mut q_status = "ok".to_owned();
        let mut q_reason = "ok".to_owned();
        if policy.roles.reserved_provider.as_deref() == Some(prov.as_str())
            && win_5h_used.is_none()
        {
            q_status = "unknown".to_owned();
            if let Some(w7d) = win_7d_used {
                if w7d >= RESERVED_7D_HIGH_FAIL_CLOSED_PCT {
                    q_reason = format!("{prov}_5h_missing_7d_high:{w7d:.1}%");
                } else {
                    q_reason = format!("{prov}_5h_missing_unknown");
                }
            } else {
                q_reason = format!("{prov}_5h_missing_unknown");
            }
        }

        result.insert(
            prov.clone(),
            ProviderQuota {
                available: true,
                reason: q_reason,
                max_used_pct: Some(py_round(max_used, 4)),
                window_5h_used_pct: win_5h_used,
                window_7d_used_pct: win_7d_used,
                near_reset,
                reset_in_hours,
                quota_status: q_status,
            },
        );
    }

    let mode = if allow_offline_policy {
        "jsonl+offline_fallback".to_owned()
    } else {
        "jsonl".to_owned()
    };
    (result, mode)
}

fn parse_quota_jsonl_records(raw: &str) -> Vec<QuotaReadingRecord> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let Some(obj) = val.as_object() else {
            continue;
        };
        // Reject bool values in numeric fields just like Python's isinstance(x, bool) guard.
        let used_pct = obj.get("used_pct").and_then(|v| {
            if v.is_boolean() {
                None
            } else {
                v.as_f64()
            }
        });
        let window_minutes = obj.get("window_minutes").and_then(|v| {
            if v.is_boolean() {
                None
            } else {
                v.as_i64()
            }
        });
        let scope = obj.get("scope").and_then(|v| {
            if v.is_null() {
                None
            } else {
                Some(v.as_str().map_or_else(|| v.to_string(), str::to_owned))
            }
        });
        let str_field = |k: &str| {
            obj.get(k)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        };
        out.push(QuotaReadingRecord {
            kind: str_field("kind"),
            provider: str_field("provider"),
            window: str_field("window"),
            window_minutes,
            scope,
            used_pct,
            resets_at: str_field("resets_at"),
            observed_at: str_field("observed_at"),
            status: str_field("status"),
            reason: str_field("reason"),
        });
    }
    out
}

/// Parse one or more markdown ledger tables (`BE-LEDGER.md` / `UI-LEDGER.md`) into [`LedgerStats`].
#[must_use]
pub fn parse_ledgers_markdown(
    docs: &[&str],
    target_area: &str,
    target_role: &str,
    policy: &AgentPickerPolicy,
) -> LedgerStats {
    let mut history: BTreeMap<String, Vec<(bool, usize)>> = BTreeMap::new();
    let mut total_matching_rows: usize = 0;

    for doc in docs {
        let mut header_cols: Option<Vec<String>> = None;
        for line in doc.lines() {
            let stripped = line.trim();
            if !stripped.starts_with('|') || !stripped.ends_with('|') {
                header_cols = None;
                continue;
            }
            let inner = stripped
                .strip_prefix('|')
                .and_then(|s| s.strip_suffix('|'))
                .unwrap_or("");
            let cells: Vec<String> = inner.split('|').map(|c| c.trim().to_owned()).collect();
            if is_markdown_separator_row(&cells) {
                continue;
            }
            let lower_cells: Vec<String> = cells.iter().map(|c| c.to_ascii_lowercase()).collect();
            let has_builder = lower_cells
                .iter()
                .any(|c| matches!(c.as_str(), "builder" | "builder_model"));
            let has_outcome = lower_cells.iter().any(|c| {
                matches!(
                    c.as_str(),
                    "1st pass" | "first pass" | "passed_first_time" | "send-backs" | "send_backs"
                )
            });
            if has_builder && has_outcome {
                header_cols = Some(lower_cells);
                continue;
            }
            let Some(ref headers) = header_cols else {
                continue;
            };
            if cells.len() < headers.len() {
                continue;
            }

            let mut row: BTreeMap<&str, &str> = BTreeMap::new();
            for (h, c) in headers.iter().zip(cells.iter()) {
                row.insert(h.as_str(), c.as_str());
            }

            let row_role = row.get("role").map_or("", |s| s.trim()).to_ascii_lowercase();
            if !row_role.is_empty() {
                if row_role != target_role {
                    continue;
                }
            } else if target_role != "build" {
                continue;
            }

            let raw_area = row.get("area").map_or("", |s| s.trim()).to_ascii_lowercase();
            let row_area = if !raw_area.is_empty() {
                raw_area
            } else {
                infer_area_from_row(
                    row.get("lane").copied().unwrap_or(""),
                    row.get("item").copied().unwrap_or(""),
                )
                .to_owned()
            };
            if row_area != target_area {
                continue;
            }

            let state = row
                .get("state")
                .map_or("", |s| s.trim())
                .to_ascii_uppercase();
            let first_pass_raw = row
                .get("1st pass")
                .filter(|s| !s.is_empty())
                .or_else(|| row.get("first pass").filter(|s| !s.is_empty()))
                .or_else(|| row.get("passed_first_time").filter(|s| !s.is_empty()))
                .copied()
                .unwrap_or("");
            let send_backs_raw = row
                .get("send-backs")
                .filter(|s| !s.is_empty())
                .or_else(|| row.get("send_backs").filter(|s| !s.is_empty()))
                .copied()
                .unwrap_or("0");

            let send_backs = parse_int_cell(send_backs_raw);
            let parsed_fp = match parse_first_pass_cell(first_pass_raw) {
                Some(fp) => {
                    if send_backs > 0 {
                        false
                    } else {
                        fp
                    }
                }
                None => {
                    if matches!(state.as_str(), "" | "QUEUED" | "IN_PROGRESS" | "PENDING") {
                        continue;
                    }
                    if send_backs > 0
                        || matches!(
                            state.as_str(),
                            "FAILED" | "DROPPED" | "PARKED" | "SENT_BACK"
                        )
                    {
                        false
                    } else if matches!(
                        state.as_str(),
                        "MERGED" | "DONE" | "HELD" | "PASS" | "PASSED"
                    ) {
                        true
                    } else {
                        continue;
                    }
                }
            };

            let raw_agent_field = if target_role == "judge" {
                row.get("judge")
                    .filter(|s| !s.is_empty())
                    .or_else(|| row.get("judge_model").filter(|s| !s.is_empty()))
                    .copied()
                    .unwrap_or("")
            } else {
                row.get("builder")
                    .filter(|s| !s.is_empty())
                    .or_else(|| row.get("builder_model").filter(|s| !s.is_empty()))
                    .copied()
                    .unwrap_or("")
            };

            let mut seen_in_row: BTreeSet<String> = BTreeSet::new();
            let mut matched_any = false;
            for tok in raw_agent_field.split(['+', ',', '/']) {
                let t = tok.trim();
                if t.is_empty() {
                    continue;
                }
                if let Some(norm_a) = policy.normalize_agent(t) {
                    if policy.agents.contains_key(&norm_a) && seen_in_row.insert(norm_a.clone()) {
                        history
                            .entry(norm_a)
                            .or_default()
                            .push((parsed_fp, send_backs));
                        matched_any = true;
                    }
                }
            }
            if matched_any {
                total_matching_rows += 1;
            }
        }
    }

    let mut per_agent = BTreeMap::new();
    for (agent, entries) in history {
        let total = entries.len();
        let first_passes = entries.iter().filter(|(ok, _)| *ok).count();
        let failures = total.saturating_sub(first_passes);
        let send_backs: usize = entries.iter().map(|(_, sb)| *sb).sum();

        let mut consecutive_failures = 0usize;
        for (ok, _) in entries.iter().rev() {
            if !ok {
                consecutive_failures += 1;
            } else {
                break;
            }
        }

        let mut consecutive_first_passes = 0usize;
        for (ok, sb) in entries.iter().rev() {
            if *ok && *sb == 0 {
                consecutive_first_passes += 1;
            } else {
                break;
            }
        }

        per_agent.insert(
            agent,
            AgentPerfStats {
                total,
                first_passes,
                failures,
                send_backs,
                consecutive_failures,
                consecutive_first_passes,
            },
        );
    }

    LedgerStats {
        per_agent,
        area_completed_count: total_matching_rows,
    }
}

fn is_markdown_separator_row(cells: &[String]) -> bool {
    let mut saw_non_empty = false;
    for c in cells {
        let compact: String = c.chars().filter(|ch| *ch != ' ').collect();
        if compact.is_empty() {
            continue;
        }
        saw_non_empty = true;
        let inner = compact
            .strip_prefix(':')
            .unwrap_or(&compact);
        let inner = inner.strip_suffix(':').unwrap_or(inner);
        if inner.len() < 2 || !inner.chars().all(|ch| ch == '-') {
            return false;
        }
    }
    saw_non_empty
}

fn infer_area_from_row(lane: &str, item: &str) -> &'static str {
    let lane_u = lane.trim().to_ascii_uppercase();
    let item_l = item.trim().to_ascii_lowercase();
    if lane_u == "E" {
        return "engine";
    }
    if lane_u == "UI" || lane_u == "U" {
        if ["look", "animation", "taste", "baseline", "visual"]
            .iter()
            .any(|k| item_l.contains(k))
        {
            return "ui_look";
        }
        return "ui_code";
    }
    let item_no_sec_approval = strip_sec_approved(&item_l);
    if [
        "sign-in",
        "signin",
        "front door",
        "door_security",
        "door ",
        "security",
        "auth sweep",
        "box-state",
    ]
    .iter()
    .any(|k| item_no_sec_approval.contains(k))
    {
        return "door_security";
    }
    if ["release ", "pb22", "pb23", "rapid release", "pin->serving"]
        .iter()
        .any(|k| item_l.contains(k))
    {
        return "release";
    }
    if item_l.contains("diary") {
        return "diary_code";
    }
    if ["flaky", "pytest", "test ", "tests", "sky-lights.test"]
        .iter()
        .any(|k| item_l.contains(k))
    {
        return "tests";
    }
    if ["read", "survey", "gap list", "swarm"]
        .iter()
        .any(|k| item_l.contains(k))
    {
        return "reading";
    }
    "server"
}

fn strip_sec_approved(s: &str) -> String {
    let mut out = s.to_owned();
    for phrase in [
        "security-approved",
        "security approved",
        "sec-approved",
        "sec approved",
    ] {
        out = remove_word_bounded(&out, phrase);
    }
    out
}

fn remove_word_bounded(haystack: &str, needle: &str) -> String {
    let mut result = String::with_capacity(haystack.len());
    let mut rest = haystack;
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    while let Some(pos) = rest.find(needle) {
        let before_ok = if pos == 0 {
            result.as_bytes().last().is_none_or(|b| !is_word(*b))
        } else {
            rest.as_bytes()
                .get(pos.saturating_sub(1))
                .is_none_or(|b| !is_word(*b))
        };
        let end = pos + needle.len();
        let after_ok = rest.as_bytes().get(end).is_none_or(|b| !is_word(*b));
        if before_ok && after_ok {
            if let Some(prefix) = rest.get(..pos) {
                result.push_str(prefix);
            }
            rest = rest.get(end..).unwrap_or("");
        } else {
            let step = pos + 1;
            if let Some(prefix) = rest.get(..step) {
                result.push_str(prefix);
            }
            rest = rest.get(step..).unwrap_or("");
        }
    }
    result.push_str(rest);
    result
}

fn parse_first_pass_cell(raw: &str) -> Option<bool> {
    let tok = raw.trim().to_lowercase();
    match tok.as_str() {
        "yes" | "y" | "true" | "1" | "pass" | "passed" | "ok" | "✓" => Some(true),
        "no" | "n" | "false" | "0" | "fail" | "failed" | "send-back" | "sent-back" | "✗" => {
            Some(false)
        }
        _ => None,
    }
}

fn parse_int_cell(raw: &str) -> usize {
    let mut digits = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else if !digits.is_empty() {
            break;
        }
    }
    digits.parse::<usize>().unwrap_or(0)
}

fn bump_thinking(level: &str) -> String {
    let idx = THINKING_LADDER.iter().position(|l| *l == level);
    match idx {
        Some(i) => THINKING_LADDER
            .get((i + 1).min(THINKING_LADDER.len() - 1))
            .copied()
            .unwrap_or("xhigh")
            .to_owned(),
        None => "high".to_owned(),
    }
}

fn title_case(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => {
            let mut out = first.to_uppercase().to_string();
            out.push_str(chars.as_str());
            out
        }
    }
}

/// IEEE 754 exact decimal banker's rounding (round-half-to-even), matching Python
/// `round(val, decimals)` verbatim without intermediate `val * 10^d` double-rounding.
fn py_round(val: f64, decimals: u32) -> f64 {
    if !val.is_finite() || val.abs() >= 4_503_599_627_370_496.0 {
        return val;
    }
    let prec = usize::try_from(decimals).unwrap_or(0);
    format!("{val:.prec$}").parse::<f64>().unwrap_or(val)
}

fn format_py_float(val: f64) -> String {
    if val.fract() == 0.0 {
        format!("{val:.1}")
    } else {
        format!("{val}")
    }
}

fn format_py_general(val: f64) -> String {
    if val.fract() == 0.0 {
        format!("{val:.0}")
    } else {
        format!("{val}")
    }
}

fn collapse_slashes_lower(path_str: &str) -> String {
    let trimmed = path_str.trim();
    let mut out = String::with_capacity(trimmed.len());
    let mut prev_slash = false;
    for ch in trimmed.chars() {
        let mapped = if ch == '\\' { '/' } else { ch };
        if mapped == '/' {
            if !prev_slash {
                out.push('/');
                prev_slash = true;
            }
        } else {
            for lc in mapped.to_lowercase() {
                out.push(lc);
            }
            prev_slash = false;
        }
    }
    out
}

/// Normalize POSIX dot-segments (`.` and `..`), backslashes, duplicate slashes, and
/// Unicode case before matching path-based security/privacy walls.
fn normalize_path(path_str: &str) -> String {
    let collapsed = collapse_slashes_lower(path_str);
    if collapsed.is_empty() {
        return collapsed;
    }
    let is_abs = collapsed.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in collapsed.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(&last) = parts.last() {
                    if last != ".." {
                        parts.pop();
                    } else if !is_abs {
                        parts.push("..");
                    }
                } else if !is_abs {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        if is_abs {
            "/".to_owned()
        } else {
            ".".to_owned()
        }
    } else if is_abs {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    }
}

fn matches_any_pattern(paths: &[String], patterns: &[MiniRegex]) -> bool {
    for p in paths {
        let norm = normalize_path(p);
        if patterns.iter().any(|rx| rx.is_match(&norm)) {
            return true;
        }
        // Fail closed on raw slash-collapsed form too (guards against symlink traversal
        // like `var/lib/noevia-diary/../other`).
        let raw = collapse_slashes_lower(p);
        if raw != norm && patterns.iter().any(|rx| rx.is_match(&raw)) {
            return true;
        }
    }
    false
}

/// Parse an ISO-8601 UTC/offset timestamp into Unix seconds (`f64`).
#[must_use]
pub fn parse_iso_unix_s(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.len() < 19 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || !matches!(bytes.get(10), Some(b'T' | b't' | b' '))
        || bytes.get(13) != Some(&b':')
        || bytes.get(16) != Some(&b':')
    {
        return None;
    }

    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: u32 = s.get(5..7)?.parse().ok()?;
    let day: u32 = s.get(8..10)?.parse().ok()?;
    let hour: u32 = s.get(11..13)?.parse().ok()?;
    let minute: u32 = s.get(14..16)?.parse().ok()?;
    let second: u32 = s.get(17..19)?.parse().ok()?;

    if !(1..=12).contains(&month)
        || day == 0
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }

    let mut rest = s.get(19..)?;
    let mut frac_s = 0.0_f64;
    if let Some(after_dot) = rest.strip_prefix('.') {
        let digit_len = after_dot
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        if digit_len == 0 {
            return None;
        }
        let take = digit_len.min(9);
        let frac_slice = after_dot.get(..take)?;
        let frac_int: f64 = frac_slice.parse().ok()?;
        let denom = 10_f64.powi(i32::try_from(take).ok()?);
        frac_s = frac_int / denom;
        if !frac_s.is_finite() {
            return None;
        }
        rest = after_dot.get(digit_len..)?;
    }

    let offset_s: i64 = if rest.is_empty() || rest == "Z" || rest == "z" {
        0
    } else {
        let sign: i64 = match rest.as_bytes().first()? {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let tz = rest.get(1..)?;
        let (tz_h, tz_m): (i64, i64) = if tz.len() == 5 && tz.as_bytes().get(2) == Some(&b':') {
            (tz.get(0..2)?.parse().ok()?, tz.get(3..5)?.parse().ok()?)
        } else if tz.len() == 4 {
            (tz.get(0..2)?.parse().ok()?, tz.get(2..4)?.parse().ok()?)
        } else {
            return None;
        };
        if !(0..=23).contains(&tz_h) || !(0..=59).contains(&tz_m) {
            return None;
        }
        sign * (tz_h * 3600 + tz_m * 60)
    };

    let days = days_from_civil(year, month, day);
    let secs = days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second))?
        .checked_sub(offset_s)?;
    #[allow(clippy::cast_precision_loss)]
    let ts = (secs as f64) + frac_s;
    if !ts.is_finite() {
        return None;
    }
    Some(ts)
}

const fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

const fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Howard Hinnant's civil-to-days algorithm (days since 1970-01-01).
const fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month as i64;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + (day as i64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

// ---------------------------------------------------------------------------
// Zero-dependency linear-time Thompson NFA regex engine for policy path walls
// ---------------------------------------------------------------------------

/// Maximum group nesting depth permitted in policy regex patterns.
const MAX_REGEX_DEPTH: usize = 32;

/// Maximum explicit `{m,n}` repeat bound permitted in policy regex patterns.
const MAX_REGEX_REPEAT: usize = 64;

/// Maximum compiled NFA states per pattern (prevents multiplicative quantifier blowup).
const MAX_NFA_STATES: usize = 2_048;

/// Maximum AST compilation steps per pattern (bounds compile time even for zero-state ASTs).
const MAX_COMPILE_STEPS: usize = 4_096;

/// Maximum per-match NFA state steps before failing closed (`true`).
const MAX_NFA_MATCH_STEPS: usize = 10_000;

#[derive(Debug, Clone)]
enum CharMatcher {
    AnyNonNewline,
    Literal(char),
    Digit(bool),
    Word(bool),
    Space(bool),
    Class { negated: bool, items: Vec<ClassItem> },
}

#[derive(Debug, Clone)]
enum ClassItem {
    Single(char),
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

impl CharMatcher {
    fn matches(&self, ch: char) -> bool {
        match self {
            Self::AnyNonNewline => ch != '\n',
            Self::Literal(expected) => ch == *expected,
            Self::Digit(neg) => ch.is_ascii_digit() ^ *neg,
            Self::Word(neg) => (ch.is_alphanumeric() || ch == '_') ^ *neg,
            Self::Space(neg) => ch.is_whitespace() ^ *neg,
            Self::Class { negated, items } => {
                let hit = items.iter().any(|item| match item {
                    ClassItem::Single(c) => ch == *c,
                    ClassItem::Range(lo, hi) => {
                        (ch >= *lo && ch <= *hi)
                            || ch.to_uppercase().any(|u| u >= *lo && u <= *hi)
                    }
                    ClassItem::Digit(n) => ch.is_ascii_digit() ^ *n,
                    ClassItem::Word(n) => (ch.is_alphanumeric() || ch == '_') ^ *n,
                    ClassItem::Space(n) => ch.is_whitespace() ^ *n,
                });
                hit ^ *negated
            }
        }
    }
}

#[derive(Debug, Clone)]
enum NfaState {
    Match,
    Split(usize, usize),
    Jump(usize),
    AnchorStart(usize),
    AnchorEnd(usize),
    Consume(CharMatcher, usize),
}

#[derive(Debug, Clone)]
enum Ast {
    Empty,
    Atom(CharMatcher),
    AnchorStart,
    AnchorEnd,
    Seq(Vec<Ast>),
    Alt(Vec<Ast>),
    Repeat {
        inner: Box<Ast>,
        min: usize,
        max: Option<usize>,
    },
}

/// Linear-time case-insensitive regex matcher supporting the full regular subset used by
/// `policy.json` path walls (`(?:...)`, `|`, `^`, `$`, `.`, `[...]`, `\d`, `\w`, `\s`,
/// `*`, `+`, `?`, `{m,n}`) with explicit depth, state, and step limits and zero external
/// crate dependencies.
#[derive(Debug, Clone)]
struct MiniRegex {
    states: Vec<NfaState>,
    start: usize,
}

impl MiniRegex {
    fn compile(pattern: &str) -> Result<Self, String> {
        let chars: Vec<char> = pattern.chars().collect();
        let mut parser = RegexParser {
            chars,
            pos: 0,
            depth: 0,
        };
        let ast = parser.parse_alt()?;
        if parser.pos < parser.chars.len() {
            return Err(format!("unexpected trailing character at {}", parser.pos));
        }
        let mut states = Vec::new();
        let accept = push_state(&mut states, NfaState::Match)?;
        let mut remaining_steps = MAX_COMPILE_STEPS;
        let start = compile_ast(&ast, accept, &mut states, 0, &mut remaining_steps)?;
        Ok(Self { states, start })
    }

    /// Case-insensitive substring search (matching Python `re.search(..., re.IGNORECASE)`).
    ///
    /// Enforces `MAX_NFA_MATCH_STEPS` per match and fails closed (`true`) if exceeded so
    /// pathological inputs can never bypass path-based security/privacy walls.
    fn is_match(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
        let len = chars.len();
        let num_states = self.states.len();
        let mut current = vec![false; num_states];
        let mut next = vec![false; num_states];
        let mut stack = Vec::with_capacity(num_states);
        let mut steps: usize = 0;

        for pos in 0..=len {
            if let Some(slot) = current.get_mut(self.start) {
                *slot = true;
            }
            if self.epsilon_closure(&mut current, &mut stack, pos == 0, pos == len, &mut steps) {
                return true;
            }
            let Some(&ch) = chars.get(pos) else {
                break;
            };
            next.fill(false);
            for (idx, active) in current.iter().enumerate() {
                if !*active {
                    continue;
                }
                steps = steps.saturating_add(1);
                if steps > MAX_NFA_MATCH_STEPS {
                    return true;
                }
                if let Some(NfaState::Consume(matcher, out)) = self.states.get(idx) {
                    if matcher.matches(ch) {
                        if let Some(dst) = next.get_mut(*out) {
                            *dst = true;
                        }
                    }
                }
            }
            std::mem::swap(&mut current, &mut next);
        }
        false
    }

    fn epsilon_closure(
        &self,
        active: &mut [bool],
        stack: &mut Vec<usize>,
        at_start: bool,
        at_end: bool,
        steps: &mut usize,
    ) -> bool {
        stack.clear();
        for (idx, is_on) in active.iter().enumerate() {
            if *is_on {
                stack.push(idx);
            }
        }
        while let Some(idx) = stack.pop() {
            *steps = steps.saturating_add(1);
            if *steps > MAX_NFA_MATCH_STEPS {
                return true;
            }
            match self.states.get(idx) {
                Some(NfaState::Match) => return true,
                Some(NfaState::Jump(dst)) => {
                    if let Some(slot) = active.get_mut(*dst) {
                        if !*slot {
                            *slot = true;
                            stack.push(*dst);
                        }
                    }
                }
                Some(NfaState::Split(a, b)) => {
                    for dst in [*a, *b] {
                        if let Some(slot) = active.get_mut(dst) {
                            if !*slot {
                                *slot = true;
                                stack.push(dst);
                            }
                        }
                    }
                }
                Some(NfaState::AnchorStart(dst)) => {
                    if at_start {
                        if let Some(slot) = active.get_mut(*dst) {
                            if !*slot {
                                *slot = true;
                                stack.push(*dst);
                            }
                        }
                    }
                }
                Some(NfaState::AnchorEnd(dst)) => {
                    if at_end {
                        if let Some(slot) = active.get_mut(*dst) {
                            if !*slot {
                                *slot = true;
                                stack.push(*dst);
                            }
                        }
                    }
                }
                Some(NfaState::Consume(_, _)) | None => {}
            }
        }
        false
    }
}

fn push_state(states: &mut Vec<NfaState>, st: NfaState) -> Result<usize, String> {
    if states.len() >= MAX_NFA_STATES {
        return Err(format!(
            "compiled regex exceeds maximum NFA state limit ({MAX_NFA_STATES})"
        ));
    }
    let idx = states.len();
    states.push(st);
    Ok(idx)
}

fn consume_compile_step(remaining_steps: &mut usize) -> Result<(), String> {
    if *remaining_steps == 0 {
        return Err(format!(
            "regex compilation work budget exceeded ({MAX_COMPILE_STEPS} steps)"
        ));
    }
    *remaining_steps -= 1;
    Ok(())
}

fn compile_ast(
    ast: &Ast,
    next: usize,
    states: &mut Vec<NfaState>,
    depth: usize,
    remaining_steps: &mut usize,
) -> Result<usize, String> {
    consume_compile_step(remaining_steps)?;
    if depth > MAX_REGEX_DEPTH + 16 {
        return Err(format!(
            "regex AST compilation depth exceeds limit ({MAX_REGEX_DEPTH})"
        ));
    }
    match ast {
        Ast::Empty => Ok(next),
        Ast::Atom(m) => push_state(states, NfaState::Consume(m.clone(), next)),
        Ast::AnchorStart => push_state(states, NfaState::AnchorStart(next)),
        Ast::AnchorEnd => push_state(states, NfaState::AnchorEnd(next)),
        Ast::Seq(items) => {
            let mut cur = next;
            for item in items.iter().rev() {
                cur = compile_ast(item, cur, states, depth + 1, remaining_steps)?;
            }
            Ok(cur)
        }
        Ast::Alt(branches) => {
            let mut iter = branches.iter().rev();
            let Some(last) = iter.next() else {
                return Ok(next);
            };
            let mut cur = compile_ast(last, next, states, depth + 1, remaining_steps)?;
            for branch in iter {
                let b_start = compile_ast(branch, next, states, depth + 1, remaining_steps)?;
                cur = push_state(states, NfaState::Split(b_start, cur))?;
            }
            Ok(cur)
        }
        Ast::Repeat { inner, min, max } => {
            if matches!(inner.as_ref(), Ast::Empty) || *max == Some(0) {
                return Ok(next);
            }
            let mut tail = next;
            match max {
                None => {
                    let split = push_state(states, NfaState::Jump(next))?;
                    let body = compile_ast(inner, split, states, depth + 1, remaining_steps)?;
                    if let Some(slot) = states.get_mut(split) {
                        *slot = NfaState::Split(body, next);
                    }
                    tail = split;
                }
                Some(max_n) => {
                    let opt_count = max_n.saturating_sub(*min);
                    for _ in 0..opt_count {
                        consume_compile_step(remaining_steps)?;
                        let body = compile_ast(inner, tail, states, depth + 1, remaining_steps)?;
                        tail = push_state(states, NfaState::Split(body, tail))?;
                    }
                }
            }
            for _ in 0..*min {
                consume_compile_step(remaining_steps)?;
                tail = compile_ast(inner, tail, states, depth + 1, remaining_steps)?;
            }
            Ok(tail)
        }
    }
}

struct RegexParser {
    chars: Vec<char>,
    pos: usize,
    depth: usize,
}

impl RegexParser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse_alt(&mut self) -> Result<Ast, String> {
        let mut branches = vec![self.parse_seq()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            branches.push(self.parse_seq()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap_or(Ast::Empty))
        } else if branches.iter().all(|b| matches!(b, Ast::Empty)) {
            Ok(Ast::Empty)
        } else {
            Ok(Ast::Alt(branches))
        }
    }

    fn parse_seq(&mut self) -> Result<Ast, String> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            let atom = self.parse_atom()?;
            let quantified = self.parse_quantifier(atom)?;
            if !matches!(quantified, Ast::Empty) {
                items.push(quantified);
            }
        }
        if items.is_empty() {
            Ok(Ast::Empty)
        } else if items.len() == 1 {
            Ok(items.pop().unwrap_or(Ast::Empty))
        } else {
            Ok(Ast::Seq(items))
        }
    }

    fn parse_atom(&mut self) -> Result<Ast, String> {
        let Some(ch) = self.next() else {
            return Err("unexpected end of pattern".to_owned());
        };
        match ch {
            '^' => Ok(Ast::AnchorStart),
            '$' => Ok(Ast::AnchorEnd),
            '.' => Ok(Ast::Atom(CharMatcher::AnyNonNewline)),
            '(' => {
                self.depth += 1;
                if self.depth > MAX_REGEX_DEPTH {
                    return Err(format!(
                        "regex nesting depth exceeds limit ({MAX_REGEX_DEPTH})"
                    ));
                }
                if self.peek() == Some('?') {
                    self.pos += 1;
                    if self.next() != Some(':') {
                        return Err("only (?:...) non-capturing groups are supported".to_owned());
                    }
                }
                let inner = self.parse_alt()?;
                if self.next() != Some(')') {
                    return Err("unclosed group '('".to_owned());
                }
                self.depth -= 1;
                Ok(inner)
            }
            '[' => self.parse_class(),
            '\\' => self.parse_escape(),
            '*' | '+' | '?' => Err(format!("unexpected quantifier '{ch}'")),
            other => {
                let lowered: Vec<char> = other.to_lowercase().collect();
                if let [single] = lowered.as_slice() {
                    Ok(Ast::Atom(CharMatcher::Literal(*single)))
                } else {
                    Ok(Ast::Seq(
                        lowered
                            .into_iter()
                            .map(|c| Ast::Atom(CharMatcher::Literal(c)))
                            .collect(),
                    ))
                }
            }
        }
    }

    fn parse_escape(&mut self) -> Result<Ast, String> {
        let Some(ch) = self.next() else {
            return Err("dangling escape '\\'".to_owned());
        };
        let matcher = match ch {
            'd' => CharMatcher::Digit(false),
            'D' => CharMatcher::Digit(true),
            'w' => CharMatcher::Word(false),
            'W' => CharMatcher::Word(true),
            's' => CharMatcher::Space(false),
            'S' => CharMatcher::Space(true),
            'n' => CharMatcher::Literal('\n'),
            'r' => CharMatcher::Literal('\r'),
            't' => CharMatcher::Literal('\t'),
            other if other.is_ascii_punctuation() => CharMatcher::Literal(other),
            other => {
                return Err(format!("unsupported regex escape '\\{other}'"));
            }
        };
        Ok(Ast::Atom(matcher))
    }

    fn parse_class(&mut self) -> Result<Ast, String> {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let Some(ch) = self.next() else {
                return Err("unclosed character class '['".to_owned());
            };
            if ch == ']' && !first {
                break;
            }
            first = false;
            let (raw_single, item) = if ch == '\\' {
                let Some(esc) = self.next() else {
                    return Err("dangling escape in character class".to_owned());
                };
                match esc {
                    'd' => (None, ClassItem::Digit(false)),
                    'D' => (None, ClassItem::Digit(true)),
                    'w' => (None, ClassItem::Word(false)),
                    'W' => (None, ClassItem::Word(true)),
                    's' => (None, ClassItem::Space(false)),
                    'S' => (None, ClassItem::Space(true)),
                    'n' => (Some('\n'), ClassItem::Single('\n')),
                    'r' => (Some('\r'), ClassItem::Single('\r')),
                    't' => (Some('\t'), ClassItem::Single('\t')),
                    other if other.is_ascii_punctuation() => {
                        (Some(other), ClassItem::Single(other))
                    }
                    other => {
                        return Err(format!(
                            "unsupported regex escape '\\{other}' in character class"
                        ));
                    }
                }
            } else {
                (Some(ch), ClassItem::Single(to_lower_char(ch)))
            };

            if let Some(lo_raw) = raw_single {
                if self.peek() == Some('-') && self.chars.get(self.pos + 1) != Some(&']') {
                    self.pos += 1;
                    let Some(hi_raw_ch) = self.next() else {
                        return Err("unclosed range in character class".to_owned());
                    };
                    let hi_raw = if hi_raw_ch == '\\' {
                        let Some(esc) = self.next() else {
                            return Err("dangling escape in range".to_owned());
                        };
                        match esc {
                            'n' => '\n',
                            'r' => '\r',
                            't' => '\t',
                            other if other.is_ascii_punctuation() => other,
                            other => {
                                return Err(format!(
                                    "unsupported regex escape '\\{other}' in character class range"
                                ));
                            }
                        }
                    } else {
                        hi_raw_ch
                    };
                    if lo_raw > hi_raw {
                        return Err("reversed range in character class".to_owned());
                    }
                    items.push(ClassItem::Range(lo_raw, hi_raw));
                    continue;
                }
            }
            items.push(item);
        }
        Ok(Ast::Atom(CharMatcher::Class { negated, items }))
    }

    fn parse_quantifier(&mut self, atom: Ast) -> Result<Ast, String> {
        let Some(ch) = self.peek() else {
            return Ok(atom);
        };
        let (min, max) = match ch {
            '*' => {
                self.pos += 1;
                (0, None)
            }
            '+' => {
                self.pos += 1;
                (1, None)
            }
            '?' => {
                self.pos += 1;
                (0, Some(1))
            }
            '{' => {
                let saved = self.pos;
                self.pos += 1;
                match self.parse_brace_quantifier()? {
                    Some(bounds) => bounds,
                    None => {
                        self.pos = saved;
                        return Ok(atom);
                    }
                }
            }
            _ => return Ok(atom),
        };
        // Consume optional non-greedy '?' modifier (match/no-match semantics are identical).
        if self.peek() == Some('?') {
            self.pos += 1;
        }
        if let Some(m) = max {
            if m < min {
                return Err("quantifier max < min".to_owned());
            }
        }
        if max == Some(0) || matches!(atom, Ast::Empty) {
            return Ok(Ast::Empty);
        }
        Ok(Ast::Repeat {
            inner: Box::new(atom),
            min,
            max,
        })
    }

    fn parse_brace_quantifier(&mut self) -> Result<Option<(usize, Option<usize>)>, String> {
        let saved = self.pos;
        let Some(min_digits) = self.scan_digit_str() else {
            self.pos = saved;
            return Ok(None);
        };
        match self.peek() {
            Some('}') => {
                self.pos += 1;
                let min = parse_bounded_repeat(&min_digits)?;
                Ok(Some((min, Some(min))))
            }
            Some(',') => {
                self.pos += 1;
                if self.peek() == Some('}') {
                    self.pos += 1;
                    let min = parse_bounded_repeat(&min_digits)?;
                    Ok(Some((min, None)))
                } else {
                    let Some(max_digits) = self.scan_digit_str() else {
                        self.pos = saved;
                        return Ok(None);
                    };
                    if self.next() != Some('}') {
                        self.pos = saved;
                        return Ok(None);
                    }
                    let min = parse_bounded_repeat(&min_digits)?;
                    let max = parse_bounded_repeat(&max_digits)?;
                    Ok(Some((min, Some(max))))
                }
            }
            _ => {
                self.pos = saved;
                Ok(None)
            }
        }
    }

    fn scan_digit_str(&mut self) -> Option<String> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        Some(self.chars.get(start..self.pos)?.iter().collect())
    }
}

fn parse_bounded_repeat(digits: &str) -> Result<usize, String> {
    let val = digits.parse::<usize>().map_err(|_| {
        format!("quantifier bound '{digits}' exceeds maximum ({MAX_REGEX_REPEAT})")
    })?;
    if val > MAX_REGEX_REPEAT {
        return Err(format!(
            "quantifier bound '{val}' exceeds maximum ({MAX_REGEX_REPEAT})"
        ));
    }
    Ok(val)
}

fn to_lower_char(ch: char) -> char {
    ch.to_lowercase().next().unwrap_or(ch)
}
