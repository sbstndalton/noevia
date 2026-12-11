//! Config-driven per-category route table (v2.1 §9.3).
//!
//! Stores the cheapest `(Tier, ThinkingEffort)` per category that stays within
//! `<= 2.0 pts` of the highest-scoring tier on the empirical quality-per-category eval.
//! Zero hard-coded model names — roles, tiers, and capabilities only.

use crate::types::{
    Capability, Category, Role, ThinkingConfig, ThinkingEffort, Tier, ToolGroup, ToolsPlan,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Default maximum acceptable quality gap (percentage points) when selecting the cheapest tier.
pub const DEFAULT_QUALITY_TOLERANCE_PTS: f64 = 2.0;

/// One row in the per-category empirical route table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryRouteEntry {
    pub category: Category,
    pub role: Role,
    pub tier: Tier,
    pub thinking: ThinkingConfig,
    pub tools: ToolsPlan,
    pub speculative_draft: bool,
    pub max_tokens: u32,
    pub context_budget: u32,
    pub expected_out_tokens: u32,
    pub required_caps: Vec<Capability>,
}

/// Empirical quality observation for a `(Category, Tier, ThinkingEffort)` cell.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct QualityScoreRow {
    pub category: Category,
    pub tier: Tier,
    pub effort: ThinkingEffort,
    /// Quality score on a 0..100 scale.
    pub quality_pts: f64,
    /// Mean decode latency in seconds (tie-breaker among equal-cost tiers).
    pub mean_decode_s: f64,
}

/// Per-category route table, loadable from JSON config (`route_table.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteTable {
    pub entries: BTreeMap<Category, CategoryRouteEntry>,
}

impl Default for RouteTable {
    fn default() -> Self {
        Self::v2_1_default()
    }
}

/// Embedded shadow-only empirical route table draft (OFF by default; not used by `Default`).
///
/// Preliminary data (`n=2`/category, `<= 2.0 pts` cheapest-tier rule) for shadow comparison only;
/// to be refreshed from the `>= 8`/category 95%-CI eval before PR5 switch-on.
pub const SHADOW_EMPIRICAL_DRAFT_JSON: &str =
    include_str!("../config/empirical-route-table.shadow.json");

impl RouteTable {
    /// Parse a config-driven `RouteTable` from JSON (zero hard-coded model names).
    pub fn from_json_str(raw: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(raw)
    }

    /// Load the shadow-only empirical draft table (falls back to `v2_1_default` if parsing fails).
    #[must_use]
    pub fn shadow_empirical_draft() -> Self {
        Self::from_json_str(SHADOW_EMPIRICAL_DRAFT_JSON).unwrap_or_else(|_| Self::v2_1_default())
    }

    /// Look up the entry for a category, falling back to `QuickFact` defaults if missing.
    #[must_use]
    pub fn get(&self, category: Category) -> CategoryRouteEntry {
        if let Some(entry) = self.entries.get(&category) {
            return entry.clone();
        }
        default_entry_for(category)
    }

    /// Build a route table from empirical quality-per-category benchmark rows (v2.1 §9.3).
    ///
    /// For each category `c`, picks the cheapest `(tier, thinking_effort)` whose `quality_pts`
    /// is within `tolerance_pts` (typically `2.0`) of the highest-scoring row for `c`.
    /// Never assumes "big = better".
    #[must_use]
    pub fn from_quality_scores(rows: &[QualityScoreRow], tolerance_pts: f64) -> Self {
        let mut table = Self::v2_1_default();
        for cat in Category::ALL {
            let mut best_score = f64::NEG_INFINITY;
            for row in rows {
                if row.category == cat && row.quality_pts > best_score {
                    best_score = row.quality_pts;
                }
            }
            if !best_score.is_finite() {
                continue;
            }
            let floor = best_score - tolerance_pts.max(0.0);
            let mut chosen: Option<&QualityScoreRow> = None;
            for row in rows {
                if row.category != cat || row.quality_pts < floor {
                    continue;
                }
                let replace = match chosen {
                    None => true,
                    Some(cur) => {
                        let cur_key = (cur.tier.cost_rank(), cur.effort.rank());
                        let new_key = (row.tier.cost_rank(), row.effort.rank());
                        if new_key != cur_key {
                            new_key < cur_key
                        } else {
                            row.mean_decode_s < cur.mean_decode_s
                        }
                    }
                };
                if replace {
                    chosen = Some(row);
                }
            }
            if let Some(winner) = chosen {
                let mut entry = table.get(cat);
                entry.tier = winner.tier;
                entry.thinking = ThinkingConfig::on(winner.effort);
                if winner.tier == Tier::CpuFast && cat != Category::Vision {
                    entry.role = Role::Fast;
                }
                table.entries.insert(cat, entry);
            }
        }
        table
    }

    /// Default v2.1 route table aligned with `autorouter-v2.md` §3 & §9.
    #[must_use]
    pub fn v2_1_default() -> Self {
        let mut entries = BTreeMap::new();
        for cat in Category::ALL {
            entries.insert(cat, default_entry_for(cat));
        }
        Self { entries }
    }
}

#[must_use]
fn default_entry_for(category: Category) -> CategoryRouteEntry {
    match category {
        Category::Chitchat => CategoryRouteEntry {
            category,
            role: Role::Fast,
            tier: Tier::MainNoThink,
            thinking: ThinkingConfig::OFF,
            tools: ToolsPlan::off(),
            speculative_draft: false,
            max_tokens: 256,
            context_budget: 8_192,
            expected_out_tokens: 64,
            required_caps: vec![Capability::Text],
        },
        Category::QuickFact => CategoryRouteEntry {
            category,
            role: Role::Fast,
            tier: Tier::MainNoThink,
            thinking: ThinkingConfig::OFF,
            tools: ToolsPlan::off(),
            speculative_draft: true,
            max_tokens: 512,
            context_budget: 16_384,
            expected_out_tokens: 160,
            required_caps: vec![Capability::Text],
        },
        Category::ReasoningMath => CategoryRouteEntry {
            category,
            role: Role::Smart,
            tier: Tier::MainThinkHigh,
            thinking: ThinkingConfig::on(ThinkingEffort::High),
            tools: ToolsPlan::off(),
            speculative_draft: true,
            max_tokens: 4_096,
            context_budget: 65_536,
            expected_out_tokens: 1_200,
            required_caps: vec![Capability::Text],
        },
        Category::Planning => CategoryRouteEntry {
            category,
            role: Role::Smart,
            tier: Tier::MainThinkBalanced,
            thinking: ThinkingConfig::on(ThinkingEffort::Medium),
            tools: ToolsPlan::off(),
            speculative_draft: true,
            max_tokens: 4_096,
            context_budget: 131_072,
            expected_out_tokens: 1_200,
            required_caps: vec![Capability::Text, Capability::LongCtx],
        },
        Category::LongWriting => CategoryRouteEntry {
            category,
            role: Role::Creative,
            tier: Tier::MainThinkBalanced,
            thinking: ThinkingConfig::on(ThinkingEffort::Low),
            tools: ToolsPlan::off(),
            speculative_draft: true,
            max_tokens: 8_192,
            context_budget: 65_536,
            expected_out_tokens: 2_048,
            required_caps: vec![Capability::Text],
        },
        Category::CreativeShort => CategoryRouteEntry {
            category,
            role: Role::Creative,
            tier: Tier::MainNoThink,
            thinking: ThinkingConfig::OFF,
            tools: ToolsPlan::off(),
            speculative_draft: true,
            max_tokens: 1_024,
            context_budget: 16_384,
            expected_out_tokens: 256,
            required_caps: vec![Capability::Text],
        },
        Category::CreativeLong => CategoryRouteEntry {
            category,
            role: Role::Creative,
            tier: Tier::MainThinkBalanced,
            thinking: ThinkingConfig::on(ThinkingEffort::Low),
            tools: ToolsPlan::off(),
            speculative_draft: true,
            max_tokens: 8_192,
            context_budget: 65_536,
            expected_out_tokens: 2_048,
            required_caps: vec![Capability::Text],
        },
        Category::CodeRead => CategoryRouteEntry {
            category,
            role: Role::Code,
            tier: Tier::MainThinkBalanced,
            thinking: ThinkingConfig::on(ThinkingEffort::Low),
            tools: ToolsPlan::off(),
            speculative_draft: true,
            max_tokens: 2_048,
            context_budget: 65_536,
            expected_out_tokens: 512,
            required_caps: vec![Capability::Text, Capability::Code],
        },
        Category::CodeWrite => CategoryRouteEntry {
            category,
            role: Role::Code,
            tier: Tier::MainThinkBalanced,
            thinking: ThinkingConfig::on(ThinkingEffort::Medium),
            tools: ToolsPlan::scoped(vec![ToolGroup::Code]),
            speculative_draft: true,
            max_tokens: 4_096,
            context_budget: 65_536,
            expected_out_tokens: 1_024,
            required_caps: vec![Capability::Text, Capability::Code, Capability::Tools],
        },
        Category::CodeDebug => CategoryRouteEntry {
            category,
            role: Role::Code,
            tier: Tier::MainThinkHigh,
            thinking: ThinkingConfig::on(ThinkingEffort::High),
            tools: ToolsPlan::scoped(vec![ToolGroup::Code]),
            speculative_draft: true,
            max_tokens: 4_096,
            context_budget: 65_536,
            expected_out_tokens: 1_200,
            required_caps: vec![Capability::Text, Capability::Code, Capability::Tools],
        },
        Category::Vision => CategoryRouteEntry {
            category,
            role: Role::Vision,
            tier: Tier::MainThinkBalanced,
            thinking: ThinkingConfig::on(ThinkingEffort::Low),
            tools: ToolsPlan::off(),
            speculative_draft: true,
            max_tokens: 2_048,
            context_budget: 32_768,
            expected_out_tokens: 512,
            required_caps: vec![Capability::Vision],
        },
        Category::ToolAgent => CategoryRouteEntry {
            category,
            role: Role::Code,
            tier: Tier::MainThinkBalanced,
            thinking: ThinkingConfig::on(ThinkingEffort::Medium),
            tools: ToolsPlan::scoped(vec![ToolGroup::FileShell, ToolGroup::Code]),
            speculative_draft: true,
            max_tokens: 4_096,
            context_budget: 65_536,
            expected_out_tokens: 768,
            required_caps: vec![Capability::Text, Capability::Tools],
        },
        Category::ResearchBrowse => CategoryRouteEntry {
            category,
            role: Role::Smart,
            tier: Tier::MainThinkBalanced,
            thinking: ThinkingConfig::on(ThinkingEffort::Low),
            tools: ToolsPlan::scoped(vec![ToolGroup::Web]),
            speculative_draft: true,
            max_tokens: 4_096,
            context_budget: 65_536,
            expected_out_tokens: 1_024,
            required_caps: vec![Capability::Text, Capability::Tools],
        },
        Category::DiaryPrivate => CategoryRouteEntry {
            category,
            role: Role::Fast,
            tier: Tier::MainNoThink,
            thinking: ThinkingConfig::OFF,
            tools: ToolsPlan::scoped(vec![ToolGroup::DiaryOnly]),
            speculative_draft: true,
            max_tokens: 2_048,
            context_budget: 32_768,
            expected_out_tokens: 512,
            required_caps: vec![Capability::Text, Capability::LocalOnly],
        },
        Category::DocumentRag => CategoryRouteEntry {
            category,
            role: Role::Smart,
            tier: Tier::MainThinkBalanced,
            thinking: ThinkingConfig::on(ThinkingEffort::Low),
            tools: ToolsPlan::scoped(vec![ToolGroup::Rag]),
            speculative_draft: true,
            max_tokens: 4_096,
            context_budget: 131_072,
            expected_out_tokens: 1_024,
            required_caps: vec![
                Capability::Text,
                Capability::LongCtx,
                Capability::Embed,
                Capability::Rerank,
            ],
        },
    }
}
