//! Part 8 Task Offer signal — "Could this chat message be a task, and should it be planned first?"
//!
//! Extends the existing single turn decision (`TurnPlan`) without adding a second router or any
//! automatic Plan/Build switcher (`AUTOROUTER-TODAY.md` §4).
//!
//! Hard invariants:
//! 1. **Offers only**: this module never starts a task, build, or agent, and never widens tool
//!    rights (`read_only_plan_ceiling` stays `true` until an explicit owner start).
//! 2. **Diary provenance hard invariant**: when `input.is_diary` is `true`, the signal is
//!    unconditionally `suggest_task = false, should_plan = false, reason_code = DiaryExcluded`,
//!    even under `TaskOfferOverride::ForcePlan` or on a large multi-file refactor prompt.
//!    Diary exclusion is provenance-based — NEVER content-regex guessing.
//! 3. **Fail closed to Plan**: whenever the rules are unsure, risky, multi-step, or broad/vague,
//!    `should_plan` defaults to `true`.
//! 4. **Zero raw-text retention**: `message` is inspected strictly in memory and never stored or
//!    logged.
//!
//! Note: `TurnPlan::task_offer` is computed in `Autorouter::route` from `RouteRequest` features
//! only (because `RouteRequest` intentionally carries zero raw prompt text) and always under
//! `TaskOfferOverride::Auto`. `POST /api/chat/task-offer` runs the same shared
//! [`fallback_category`] + [`evaluate_task_offer`] with the transient request text and
//! client-supplied override.

use crate::decider::{rung2_score, rung3_static_fallback, rung4_default_category};
use crate::types::{Category, MessageFeatures, ReasonCode, RouteRequest, Rung};
use serde::{Deserialize, Serialize};

/// Shared deterministic category fallback ladder (with rung and reason) used by both
/// `Autorouter::route` (when System 1 is unavailable) and `POST /api/chat/task-offer`, so both
/// share a single decision path.
#[must_use]
pub fn fallback_category_with_rung(req: &RouteRequest) -> (Category, Rung, ReasonCode) {
    if let Some((cat, _score)) = rung2_score(req) {
        return (cat, Rung::Rung2, ReasonCode::Rung2S1Unavailable);
    }
    if let Some(cat) = rung3_static_fallback(req) {
        return (cat, Rung::Rung3, ReasonCode::Rung3DeciderErr);
    }
    let floor_cat = rung4_default_category(req.user_saved_roles.default_role);
    (floor_cat, Rung::Rung4, ReasonCode::Rung4StaticNoMatch)
}

/// Shared deterministic category fallback used by `POST /api/chat/task-offer` and `TurnPlan`.
#[must_use]
pub fn fallback_category(req: &RouteRequest) -> Category {
    fallback_category_with_rung(req).0
}

/// Client-supplied per-request thread override (`AUTOROUTER-TODAY.md` §4.5).
///
/// The server endpoint is stateless today and honors whatever override the client sends on each
/// request; persisting the override per thread belongs to the caller/UI or a follow-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskOfferOverride {
    #[default]
    Auto,
    ForcePlan,
    ForceDirect,
    Dismissed,
}

impl TaskOfferOverride {
    /// Parse the wire value accepted by `POST /api/chat/task-offer`.
    #[must_use]
    pub fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "plan" => Some(Self::ForcePlan),
            "direct" => Some(Self::ForceDirect),
            "dismissed" => Some(Self::Dismissed),
            _ => None,
        }
    }
}

/// Plain UI hint indicating which helper fits the offered task (never invents fake agents).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferHelperKind {
    #[default]
    Novie,
    Code,
    Research,
    General,
}

impl OfferHelperKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Novie => "novie",
            Self::Code => "code",
            Self::Research => "research",
            Self::General => "general",
        }
    }
}

/// Machine-readable reason code shown as "why" on the page.
///
/// Uses an enum so `TaskOfferSignal` and `TurnPlan` deserialize cleanly for any lifetime `'de`,
/// and any unrecognized future wire value fails closed to [`Self::AmbiguousFailClosedPlan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferReasonCode {
    DiaryExcluded,
    ThreadDismissed,
    ThreadOverridePlan,
    ThreadOverrideDirect,
    GreetingOrChitchat,
    QuickQuestion,
    SingleStepTask,
    MultiStepWork,
    CodeBuildScope,
    PlanningSignal,
    ResearchScope,
    #[default]
    #[serde(other)]
    AmbiguousFailClosedPlan,
}

impl OfferReasonCode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DiaryExcluded => "diary_excluded",
            Self::ThreadDismissed => "thread_dismissed",
            Self::ThreadOverridePlan => "thread_override_plan",
            Self::ThreadOverrideDirect => "thread_override_direct",
            Self::GreetingOrChitchat => "greeting_or_chitchat",
            Self::QuickQuestion => "quick_question",
            Self::SingleStepTask => "single_step_task",
            Self::MultiStepWork => "multi_step_work",
            Self::CodeBuildScope => "code_build_scope",
            Self::PlanningSignal => "planning_signal",
            Self::ResearchScope => "research_scope",
            Self::AmbiguousFailClosedPlan => "ambiguous_fail_closed_plan",
        }
    }
}

/// Read-only task offer signal attached to `TurnPlan` and returned by `POST /api/chat/task-offer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskOfferSignal {
    /// UI hint to show the Part 8 card (Start / Plan first / Just talking). Never starts a task.
    pub suggest_task: bool,
    /// Default `true` when unsure (fail closed to Plan).
    pub should_plan: bool,
    /// Short machine-readable reason code shown as "why" on the page.
    #[serde(default)]
    pub reason_code: OfferReasonCode,
    /// Plain helper hint ("novie", "code", "research", "general").
    pub helper: OfferHelperKind,
    /// True whenever `should_plan` is true or before an explicit owner start (narrow-only ceiling).
    pub read_only_plan_ceiling: bool,
}

impl Default for TaskOfferSignal {
    fn default() -> Self {
        Self {
            suggest_task: false,
            should_plan: true,
            reason_code: OfferReasonCode::AmbiguousFailClosedPlan,
            helper: OfferHelperKind::Novie,
            read_only_plan_ceiling: true,
        }
    }
}

/// Transient input to [`evaluate_task_offer`].
#[derive(Debug, Clone, Copy)]
pub struct TaskOfferInput<'a> {
    pub message: &'a str,
    /// Provenance-based Diary flag (NEVER guessed from message content regexes).
    pub is_diary: bool,
    pub category: Category,
    pub features: &'a MessageFeatures,
    pub override_mode: TaskOfferOverride,
}

/// Evaluate whether a chat turn merits a Part 8 task offer and whether it should be planned first.
///
/// Pure, deterministic, zero external calls, zero side effects.
#[must_use]
pub fn evaluate_task_offer(input: &TaskOfferInput<'_>) -> TaskOfferSignal {
    // Rung 0: Diary provenance hard invariant. Beats every rule and every thread override.
    if input.is_diary {
        return TaskOfferSignal {
            suggest_task: false,
            should_plan: false,
            reason_code: OfferReasonCode::DiaryExcluded,
            helper: OfferHelperKind::Novie,
            read_only_plan_ceiling: true,
        };
    }

    let trimmed = input.message.trim();
    let lower = trimmed.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .collect();
    let f = input.features;

    let file_count = count_distinct_file_mentions(trimmed);
    let has_multi_file = file_count >= 2 || has_multi_file_phrase(&lower);
    let has_multi_step = has_multi_step_phrase(&lower);
    let has_broad_verb = has_word_any(
        &words,
        &[
            "refactor",
            "migrate",
            "migration",
            "rewrite",
            "redesign",
            "architect",
            "architecture",
            "overhaul",
            "scaffold",
            "implement",
            "build",
            "investigate",
            "compare",
            "audit",
            "benchmark",
            "plan",
            "roadmap",
            "rfc",
            "strategy",
        ],
    );
    let has_heavy_code_verb = has_word_any(
        &words,
        &[
            "refactor",
            "migrate",
            "migration",
            "rewrite",
            "redesign",
            "overhaul",
            "scaffold",
            "architecture",
            "implement",
            "build",
        ],
    );
    let has_risky_tool_verb = has_word_any(
        &words,
        &[
            "deploy",
            "redeploy",
            "restart",
            "stop",
            "delete",
            "remove",
            "drop",
            "destroy",
            "push",
            "execute",
            "run",
            "send",
            "publish",
            "release",
            "rollback",
            "force",
            "uninstall",
            "wipe",
            "reset",
            "terminate",
            "commit",
        ],
    );
    let opening_work_verb =
        starts_with_work_verb(&lower) && !f.has_creative_signal && !f.has_creative_long_signal;
    let has_work_verb = has_broad_verb || has_risky_tool_verb || opening_work_verb;
    let has_research_scope = f.has_research_signal
        || input.category == Category::ResearchBrowse
        || contains_any(
            &lower,
            &[
                "compare ",
                "investigate ",
                "evaluate ",
                "trade-off",
                "tradeoff",
                "pros and cons",
                "deep dive",
                "find sources",
                "literature review",
                "benchmark ",
            ],
        );
    let has_code_scope = f.has_code_write_signal
        || f.has_code_debug_signal
        || matches!(input.category, Category::CodeWrite | Category::CodeDebug)
        || (f.has_code_fence && has_work_verb)
        || (file_count >= 1 && has_work_verb);
    let has_planning = f.has_planning_signal || input.category == Category::Planning;
    let helper = select_helper(
        input.category,
        f,
        has_code_scope,
        has_research_scope,
        file_count,
    );

    // Rung 0b: Client-supplied per-request override.
    match input.override_mode {
        TaskOfferOverride::Dismissed => {
            return TaskOfferSignal {
                suggest_task: false,
                should_plan: false,
                reason_code: OfferReasonCode::ThreadDismissed,
                helper,
                read_only_plan_ceiling: true,
            };
        }
        TaskOfferOverride::ForcePlan => {
            return TaskOfferSignal {
                suggest_task: true,
                should_plan: true,
                reason_code: OfferReasonCode::ThreadOverridePlan,
                helper,
                read_only_plan_ceiling: true,
            };
        }
        TaskOfferOverride::ForceDirect => {
            return TaskOfferSignal {
                suggest_task: false,
                should_plan: false,
                reason_code: OfferReasonCode::ThreadOverrideDirect,
                helper,
                // Offer evaluation runs before any explicit owner Start, so keep ceiling narrow.
                read_only_plan_ceiling: true,
            };
        }
        TaskOfferOverride::Auto => {}
    }

    let msg_chars = u32::try_from(trimmed.chars().count()).unwrap_or(u32::MAX);
    let effective_len = f.char_len.max(msg_chars);
    let is_vague_work_ask = contains_any(
        &lower,
        &[
            "sort out",
            "clean up",
            "figure out",
            "make it better",
            "improve the",
            "not sure how",
            "messy backend",
            "messy codebase",
        ],
    );

    // 1. Explicit planning signal always offers a task with Plan first.
    if has_planning {
        return TaskOfferSignal {
            suggest_task: true,
            should_plan: true,
            reason_code: OfferReasonCode::PlanningSignal,
            helper,
            read_only_plan_ceiling: true,
        };
    }

    // 2. Short, single-question online fact lookup (never intercepts code, tool, URL+work, or risky verbs).
    let is_quick_online_fact = f.has_research_signal
        && !has_code_scope
        && !f.imperative_tool_signal
        && !has_work_verb
        && !has_multi_file
        && !has_multi_step
        && !f.has_url
        && !contains_any(
            &lower,
            &[
                "compare ",
                "investigate ",
                "evaluate ",
                "research ",
                "report",
                "sources",
                "deep dive",
                "pros and cons",
                "trade-off",
                "tradeoff",
            ],
        )
        && effective_len <= 100
        && f.question_count >= 1;
    if is_quick_online_fact {
        return TaskOfferSignal {
            suggest_task: false,
            should_plan: false,
            reason_code: OfferReasonCode::QuickQuestion,
            helper: OfferHelperKind::Novie,
            read_only_plan_ceiling: true,
        };
    }

    // 3. Multi-file, risky, or substantial code build / refactor / migration scope.
    if has_multi_file
        || (has_code_scope
            && (has_multi_step
                || has_heavy_code_verb
                || has_risky_tool_verb
                || effective_len > 100))
    {
        return TaskOfferSignal {
            suggest_task: true,
            should_plan: true,
            reason_code: OfferReasonCode::CodeBuildScope,
            helper: if has_code_scope || file_count >= 1 {
                OfferHelperKind::Code
            } else {
                helper
            },
            read_only_plan_ceiling: true,
        };
    }

    // 4. Bounded code scope: only allow should_plan = false for a narrow allow-list of tiny asks.
    if has_code_scope {
        let is_allowlisted_tiny_code_ask = contains_any(
            &lower,
            &[
                "write a function",
                "write a helper",
                "rename ",
                "fix the typo",
                "fix typo",
                "add a comment",
                "format this",
            ],
        );
        let is_small_crisp_single_step = !trimmed.is_empty()
            && effective_len <= 100
            && is_allowlisted_tiny_code_ask
            && !has_work_verb
            && !has_multi_file
            && !has_multi_step
            && !is_vague_work_ask;
        return TaskOfferSignal {
            suggest_task: true,
            should_plan: !is_small_crisp_single_step,
            reason_code: if is_small_crisp_single_step {
                OfferReasonCode::SingleStepTask
            } else {
                OfferReasonCode::CodeBuildScope
            },
            helper: OfferHelperKind::Code,
            read_only_plan_ceiling: true,
        };
    }

    // 5. Multi-step / imperative tool / risky verb / long-writing work.
    //    Runs before Research so "deploy the latest release" or "URL + work verb" plans first.
    if has_multi_step
        || f.imperative_tool_signal
        || opening_work_verb
        || f.has_long_writing_signal
        || input.category == Category::ToolAgent
    {
        let is_harmless_read_only_check = contains_any(
            &lower,
            &[
                "check git status",
                "git status",
                "git diff",
                "list files",
                "check disk space",
                "check memory usage",
            ],
        );
        let is_small_crisp_tool_step = !trimmed.is_empty()
            && effective_len <= 60
            && is_harmless_read_only_check
            && !has_work_verb
            && !has_multi_step
            && !has_multi_file
            && !f.has_long_writing_signal
            && !is_vague_work_ask;
        return TaskOfferSignal {
            suggest_task: true,
            should_plan: !is_small_crisp_tool_step,
            reason_code: if is_small_crisp_tool_step {
                OfferReasonCode::SingleStepTask
            } else {
                OfferReasonCode::MultiStepWork
            },
            helper,
            read_only_plan_ceiling: true,
        };
    }

    // 6. Research / comparison / investigation scope.
    if has_research_scope {
        return TaskOfferSignal {
            suggest_task: true,
            should_plan: true,
            reason_code: OfferReasonCode::ResearchScope,
            helper: OfferHelperKind::Research,
            read_only_plan_ceiling: true,
        };
    }

    let has_any_work_signal = has_work_verb || f.has_creative_long_signal || is_vague_work_ask;

    // 7. Short greetings / chitchat / short creative asks with real feature evidence only.
    if (input.category == Category::CreativeShort
        || f.has_greeting_only
        || (f.has_creative_signal && !f.has_creative_long_signal))
        && !has_any_work_signal
        && effective_len <= 160
    {
        return TaskOfferSignal {
            suggest_task: false,
            should_plan: false,
            reason_code: OfferReasonCode::GreetingOrChitchat,
            helper: OfferHelperKind::Novie,
            read_only_plan_ceiling: true,
        };
    }

    // 8. Short quick facts / standalone math Q&A with real feature evidence only.
    //    If the request opened with a polite action prefix ("Can you ..."), do not treat
    //    a bare question mark's `has_quick_fact_signal` as a harmless fact lookup.
    let stripped_polite = strip_polite_prefix(lower.trim_start()).len() < lower.trim_start().len();
    let real_quick_fact = f.has_quick_fact_signal && !stripped_polite;
    if (input.category == Category::ReasoningMath || real_quick_fact || f.has_math)
        && !has_any_work_signal
        && effective_len <= 200
    {
        return TaskOfferSignal {
            suggest_task: false,
            should_plan: false,
            reason_code: OfferReasonCode::QuickQuestion,
            helper: OfferHelperKind::Novie,
            read_only_plan_ceiling: true,
        };
    }

    // 9. Focused single-file read/explain question.
    if f.has_code_read_signal
        && !has_any_work_signal
        && effective_len <= 160
        && f.question_count >= 1
    {
        return TaskOfferSignal {
            suggest_task: false,
            should_plan: false,
            reason_code: OfferReasonCode::QuickQuestion,
            helper: OfferHelperKind::Code,
            read_only_plan_ceiling: true,
        };
    }

    // 10. Vague work asks still offer a card with Plan first.
    if is_vague_work_ask {
        return TaskOfferSignal {
            suggest_task: true,
            should_plan: true,
            reason_code: OfferReasonCode::AmbiguousFailClosedPlan,
            helper,
            read_only_plan_ceiling: true,
        };
    }

    // 11. Ambiguous non-work fallback: do NOT spam a task card, while failing closed to Plan.
    TaskOfferSignal {
        suggest_task: false,
        should_plan: true,
        reason_code: OfferReasonCode::AmbiguousFailClosedPlan,
        helper,
        read_only_plan_ceiling: true,
    }
}

/// Produce a short plain title (`<= 80` Unicode scalar values) for an offered task card.
///
/// Uppercases the leading character *before* truncating so expansions like `ß` -> `SS` never
/// exceed the 80-character ceiling, and strips trailing combining marks before appending `…`.
/// Pure in-memory string shaping; never logs or persists the message.
#[must_use]
pub fn summarize_offer_title(message: &str) -> String {
    let collapsed: String = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = collapsed.to_lowercase();
    let stripped = [
        "can you please ",
        "could you please ",
        "please ",
        "can you ",
        "could you ",
        "help me ",
        "i want you to ",
        "i need you to ",
    ]
    .iter()
    .find_map(|prefix| {
        if lower.starts_with(prefix) && collapsed.len() >= prefix.len() {
            // Safe because all prefixes above are pure ASCII.
            collapsed.get(prefix.len()..)
        } else {
            None
        }
    })
    .unwrap_or(&collapsed)
    .trim();

    if stripped.is_empty() {
        return "Follow up on this request".to_owned();
    }

    let mut raw_chars = stripped.chars();
    let titled: String = match raw_chars.next() {
        Some(first) => first.to_uppercase().chain(raw_chars).collect(),
        None => return "Follow up on this request".to_owned(),
    };

    if titled.chars().count() <= 80 {
        return titled;
    }

    let mut out: String = titled.chars().take(79).collect();
    while out.chars().last().is_some_and(is_combining_mark) {
        out.pop();
    }
    let out = out.trim_end().to_owned();
    format!("{out}…")
}

fn is_combining_mark(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE20}'..='\u{FE2F}')
}

/// Short plain description of what the owner gets for the offered task.
#[must_use]
pub const fn offer_outcome(helper: OfferHelperKind, should_plan: bool) -> &'static str {
    if should_plan {
        match helper {
            OfferHelperKind::Code => "Drafts a read-only plan before any code changes start.",
            OfferHelperKind::Research => {
                "Outlines questions and sources to compare before running."
            }
            OfferHelperKind::Novie | OfferHelperKind::General => {
                "Turns this into a reviewed plan before starting work."
            }
        }
    } else {
        match helper {
            OfferHelperKind::Code => "Handles this bounded code task once you choose to start.",
            OfferHelperKind::Research => "Runs a focused lookup once you choose to start.",
            OfferHelperKind::Novie | OfferHelperKind::General => {
                "Tracks this small step as a task once you choose to start."
            }
        }
    }
}

fn select_helper(
    category: Category,
    features: &MessageFeatures,
    has_code_scope: bool,
    has_research_scope: bool,
    file_count: usize,
) -> OfferHelperKind {
    if has_code_scope
        || file_count >= 1
        || features.has_code_read_signal
        || features.has_code_fence
        || matches!(
            category,
            Category::CodeWrite | Category::CodeDebug | Category::CodeRead
        )
    {
        OfferHelperKind::Code
    } else if has_research_scope || category == Category::ResearchBrowse {
        OfferHelperKind::Research
    } else if matches!(category, Category::Chitchat | Category::QuickFact)
        || features.has_planning_signal
        || category == Category::Planning
    {
        OfferHelperKind::Novie
    } else {
        OfferHelperKind::General
    }
}

fn count_distinct_file_mentions(text: &str) -> usize {
    const EXTS: &[&str] = &[
        ".rs", ".ts", ".tsx", ".js", ".jsx", ".cjs", ".mjs", ".py", ".go", ".sql", ".toml",
        ".yaml", ".yml", ".json", ".md", ".css", ".html", ".sh", ".cpp", ".cc", ".h", ".java",
    ];
    let mut seen: Vec<String> = Vec::new();
    for raw_tok in text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | ';' | ':' | '(' | ')' | '[' | ']' | '"' | '\'' | '`'
            )
    }) {
        let tok = raw_tok.trim_matches(['.', '?', '!']);
        let lower = tok.to_ascii_lowercase();
        let is_file = EXTS.iter().any(|ext| {
            lower
                .strip_suffix(ext)
                .is_some_and(|stem| !stem.is_empty() && stem.chars().any(char::is_alphanumeric))
        });
        if is_file && !seen.contains(&lower) {
            seen.push(lower);
        }
    }
    seen.len()
}

fn has_multi_file_phrase(lower: &str) -> bool {
    contains_any(
        lower,
        &[
            "multiple files",
            "several files",
            "across files",
            "across modules",
            "across crates",
            "across packages",
            "across the repo",
            "across the codebase",
            "all files",
            "two files",
            "three files",
            "few files",
            "multiple modules",
            "multiple crates",
            "multiple services",
            "both files",
        ],
    )
}

fn has_multi_step_phrase(lower: &str) -> bool {
    contains_any(
        lower,
        &[
            "and then",
            "step by step",
            "step-by-step",
            "after that",
            "end to end",
            "end-to-end",
            "in phases",
            "phase 1",
            "phase 2",
            "across files",
            "across modules",
            "across crates",
            "across services",
            "across packages",
            "across the repo",
            "across the codebase",
            "from scratch",
            "roll out",
            "rollout",
            "overhaul",
            "restructure",
            "break down",
            "split up",
            "wire up",
            "first step",
        ],
    )
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn starts_with_work_verb(lower: &str) -> bool {
    let body = strip_polite_prefix(lower.trim_start());
    const OPENING_VERBS: &[&str] = &[
        "set up ",
        "setup ",
        "fix ",
        "add ",
        "create ",
        "make ",
        "move ",
        "install ",
        "configure ",
        "rename ",
        "erase ",
        "delete ",
        "remove ",
        "drop ",
        "deploy ",
        "redeploy ",
        "restart ",
        "stop ",
        "push ",
        "commit ",
        "run ",
        "execute ",
        "send ",
        "publish ",
        "release ",
        "rollback ",
        "uninstall ",
        "wipe ",
        "reset ",
        "terminate ",
        "refactor ",
        "migrate ",
        "rewrite ",
        "redesign ",
        "implement ",
        "build ",
        "update ",
        "upgrade ",
    ];
    OPENING_VERBS.iter().any(|v| {
        if *v == "make " && body.starts_with("make me ") {
            return false;
        }
        body.starts_with(v)
    })
}

fn strip_polite_prefix(lower: &str) -> &str {
    const PREFIXES: &[&str] = &[
        "can you please ",
        "could you please ",
        "would you please ",
        "please ",
        "can you ",
        "could you ",
        "would you ",
        "help me ",
        "i need you to ",
        "i want you to ",
    ];
    for prefix in PREFIXES {
        if let Some(rest) = lower.strip_prefix(prefix) {
            return rest.trim_start();
        }
    }
    lower
}

fn has_word_any(words: &[&str], targets: &[&str]) -> bool {
    words.iter().any(|tok| targets.contains(tok))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::decider::extract_features;

    fn eval(
        message: &str,
        is_diary: bool,
        category: Category,
        ov: TaskOfferOverride,
    ) -> TaskOfferSignal {
        let features = extract_features(message);
        evaluate_task_offer(&TaskOfferInput {
            message,
            is_diary,
            category,
            features: &features,
            override_mode: ov,
        })
    }

    fn eval_shared(message: &str, ov: TaskOfferOverride) -> TaskOfferSignal {
        let features = extract_features(message);
        let mut route_features = features.clone();
        route_features.has_diary_mention = false;
        let req = RouteRequest {
            features: route_features,
            ..RouteRequest::default()
        };
        let category = fallback_category(&req);
        evaluate_task_offer(&TaskOfferInput {
            message,
            is_diary: false,
            category,
            features: &features,
            override_mode: ov,
        })
    }

    #[test]
    fn diary_provenance_always_excludes_even_on_refactor_and_force_plan() {
        let msg = "Refactor auth.rs, session.rs, and routes.rs to share token validation and then add tests across the repo";
        for ov in [
            TaskOfferOverride::Auto,
            TaskOfferOverride::ForcePlan,
            TaskOfferOverride::ForceDirect,
            TaskOfferOverride::Dismissed,
        ] {
            let sig = eval(msg, true, Category::CodeWrite, ov);
            assert!(!sig.suggest_task, "{ov:?}");
            assert!(!sig.should_plan, "{ov:?}");
            assert_eq!(sig.reason_code, OfferReasonCode::DiaryExcluded, "{ov:?}");
            assert_eq!(sig.helper, OfferHelperKind::Novie, "{ov:?}");
            assert!(sig.read_only_plan_ceiling, "{ov:?}");
        }
    }

    #[test]
    fn non_diary_mention_of_diary_word_is_not_excluded_by_content_regex() {
        let msg =
            "Refactor diary_helper.rs and diary_index.rs to reduce allocations and then add tests";
        let sig = eval_shared(msg, TaskOfferOverride::Auto);
        assert!(sig.suggest_task);
        assert!(sig.should_plan);
        assert_eq!(sig.reason_code, OfferReasonCode::CodeBuildScope);
        assert_eq!(sig.helper, OfferHelperKind::Code);
    }

    #[test]
    fn all_four_override_modes_hold() {
        let refactor = "Refactor auth.rs and session.rs and then add integration tests";
        let auto = eval(
            refactor,
            false,
            Category::CodeWrite,
            TaskOfferOverride::Auto,
        );
        assert!(auto.suggest_task && auto.should_plan);

        let dismissed = eval(
            refactor,
            false,
            Category::CodeWrite,
            TaskOfferOverride::Dismissed,
        );
        assert!(!dismissed.suggest_task);
        assert!(!dismissed.should_plan);
        assert_eq!(dismissed.reason_code, OfferReasonCode::ThreadDismissed);

        let direct = eval(
            refactor,
            false,
            Category::CodeWrite,
            TaskOfferOverride::ForceDirect,
        );
        assert!(!direct.suggest_task);
        assert!(!direct.should_plan);
        assert_eq!(direct.reason_code, OfferReasonCode::ThreadOverrideDirect);
        assert!(direct.read_only_plan_ceiling);

        let plan = eval(
            "Hi!",
            false,
            Category::Chitchat,
            TaskOfferOverride::ForcePlan,
        );
        assert!(plan.suggest_task);
        assert!(plan.should_plan);
        assert_eq!(plan.reason_code, OfferReasonCode::ThreadOverridePlan);
        assert!(plan.read_only_plan_ceiling);
    }

    #[test]
    fn greetings_chitchat_creative_math_facts_and_personal_do_not_offer_tasks() {
        let long_personal = format!(
            "I had a lovely walk by the lake this morning and {}.",
            "watched the ducks swim".repeat(12)
        );
        for msg in [
            "Hi!",
            "Thanks for the help",
            "What is the capital of France?",
            "How many grams in an ounce?",
            "What's the weather in Oslo today?",
            "Tell me a joke",
            "Who was the first person on the moon?",
            "What's the release date of Dune?",
            "How do I stop hiccups?",
            "I can't stop thinking about it",
            "Prove that the square root of 2 is irrational",
            long_personal.as_str(),
        ] {
            let sig = eval_shared(msg, TaskOfferOverride::Auto);
            assert!(!sig.suggest_task, "{msg}: {sig:?}");
            assert!(sig.read_only_plan_ceiling, "{msg}: {sig:?}");
        }
    }

    #[test]
    fn risky_multi_part_and_url_work_asks_fail_closed_to_plan() {
        for msg in [
            "Implement OAuth login with refresh tokens and role-based access",
            "Deploy to production",
            "Can you deploy the latest release to production?",
            "Restart the service",
            "Commit and push",
            "Can you check https://example.com/spec and implement the handler?",
            "Set up nightly backups for the home server",
            "Fix the login page",
            "Add dark mode to settings",
            "Erase the production database",
        ] {
            let sig = eval_shared(msg, TaskOfferOverride::Auto);
            assert!(sig.suggest_task, "{msg}: {sig:?}");
            assert!(sig.should_plan, "{msg}: {sig:?}");
            assert!(sig.read_only_plan_ceiling, "{msg}: {sig:?}");
        }
    }

    #[test]
    fn multi_file_refactor_planning_and_research_offer_task_with_plan_first() {
        let code = eval_shared(
            "Refactor auth.rs and session.rs to share token checks and then update routes.rs",
            TaskOfferOverride::Auto,
        );
        assert!(code.suggest_task && code.should_plan);
        assert_eq!(code.reason_code, OfferReasonCode::CodeBuildScope);
        assert_eq!(code.helper, OfferHelperKind::Code);
        assert!(code.read_only_plan_ceiling);

        let plan = eval_shared(
            "Create a migration plan and rollout roadmap for the storage layer",
            TaskOfferOverride::Auto,
        );
        assert!(plan.suggest_task && plan.should_plan);
        assert_eq!(plan.reason_code, OfferReasonCode::PlanningSignal);

        let research = eval_shared(
            "Compare three local embedding models for latency and recall across docs",
            TaskOfferOverride::Auto,
        );
        assert!(research.suggest_task && research.should_plan);
        assert_eq!(research.reason_code, OfferReasonCode::ResearchScope);
        assert_eq!(research.helper, OfferHelperKind::Research);
    }

    #[test]
    fn allowlisted_tiny_code_task_offers_without_forcing_plan() {
        let sig = eval_shared(
            "Write a function to reverse a string",
            TaskOfferOverride::Auto,
        );
        assert!(sig.suggest_task);
        assert!(!sig.should_plan);
        assert_eq!(sig.reason_code, OfferReasonCode::SingleStepTask);
        assert_eq!(sig.helper, OfferHelperKind::Code);
        assert!(sig.read_only_plan_ceiling);
    }

    #[test]
    fn polite_action_requests_with_unlisted_verbs_fail_closed_to_plan() {
        for msg in [
            "Can you organise my photo library by year?",
            "Can you translate this letter and email it to my landlord?",
        ] {
            let sig = eval_shared(msg, TaskOfferOverride::Auto);
            assert!(sig.should_plan, "{msg}: {sig:?}");
            assert!(sig.read_only_plan_ceiling, "{msg}: {sig:?}");
        }
    }

    #[test]
    fn vague_work_ask_fails_closed_to_plan() {
        let sig = eval_shared(
            "Can you sort out our messy backend thing sometime soon?",
            TaskOfferOverride::Auto,
        );
        assert!(sig.suggest_task);
        assert!(sig.should_plan);
        assert_eq!(sig.reason_code, OfferReasonCode::AmbiguousFailClosedPlan);
        assert!(sig.read_only_plan_ceiling);
    }

    #[test]
    fn signal_serde_round_trips_for_any_lifetime_and_defaults_fail_closed() {
        let sig = eval_shared(
            "Refactor a.rs and b.rs across crates",
            TaskOfferOverride::Auto,
        );
        let json = serde_json::to_string(&sig).unwrap();
        let back: TaskOfferSignal = serde_json::from_str(&json).unwrap();
        assert_eq!(back, sig);

        let unknown = r#"{"suggest_task":true,"should_plan":true,"reason_code":"future_code","helper":"code","read_only_plan_ceiling":true}"#;
        let parsed: TaskOfferSignal = serde_json::from_str(unknown).unwrap();
        assert_eq!(parsed.reason_code, OfferReasonCode::AmbiguousFailClosedPlan);

        let dflt = TaskOfferSignal::default();
        assert!(dflt.should_plan);
        assert!(dflt.read_only_plan_ceiling);
    }

    #[test]
    fn summarize_offer_title_handles_eszett_emoji_and_combining_marks() {
        assert_eq!(
            summarize_offer_title("  Can you please refactor   auth.rs  "),
            "Refactor auth.rs"
        );
        let long = "a".repeat(120);
        let title = summarize_offer_title(&long);
        assert!(title.chars().count() <= 80, "{}", title.chars().count());
        assert!(title.ends_with('…'));

        let eszett = format!("ß{}", "x".repeat(79));
        let title_sz = summarize_offer_title(&eszett);
        assert!(title_sz.starts_with("SS"), "{title_sz}");
        assert!(
            title_sz.chars().count() <= 80,
            "{}",
            title_sz.chars().count()
        );

        let emoji_comb = format!("{}e\u{0301}{}", "😀".repeat(78), "z".repeat(10));
        let title_ec = summarize_offer_title(&emoji_comb);
        assert!(
            title_ec.chars().count() <= 80,
            "{}",
            title_ec.chars().count()
        );
        assert!(title_ec.ends_with('…'));
        assert!(!title_ec.chars().any(is_combining_mark));

        assert_eq!(summarize_offer_title("   "), "Follow up on this request");
    }

    #[test]
    fn turn_plan_carries_task_offer_and_uses_provenance_not_content_regex() {
        use crate::cost_model::MachineRegistry;
        use crate::route_table::RouteTable;
        use crate::telemetry::RouterMetrics;
        use crate::types::{DefaultThinkingPolicy, ProjectContext, StaticQueueDepth};
        use crate::{Autorouter, AutorouterConfig, UnavailableSystemOne};

        let router = Autorouter::new(
            AutorouterConfig::default(),
            RouteTable::default(),
            MachineRegistry::default(),
        );
        let q = StaticQueueDepth::default();
        let tp = DefaultThinkingPolicy;
        let mut metrics = RouterMetrics::new();

        // Provenance Diary -> DiaryExcluded.
        let diary_req = RouteRequest {
            project: ProjectContext {
                is_diary: true,
                ..ProjectContext::default()
            },
            features: extract_features("Refactor a.rs and b.rs across the repo"),
            ..RouteRequest::default()
        };
        let diary_plan = router.route(&diary_req, &UnavailableSystemOne, &q, &tp, &mut metrics);
        assert!(!diary_plan.task_offer.suggest_task);
        assert!(!diary_plan.task_offer.should_plan);
        assert_eq!(
            diary_plan.task_offer.reason_code,
            OfferReasonCode::DiaryExcluded
        );

        // Ordinary project mentioning "diary" -> NOT excluded as DiaryExcluded!
        let non_diary_mention = RouteRequest {
            project: ProjectContext::default(),
            features: extract_features("Refactor diary_helper.rs and diary_index.rs"),
            ..RouteRequest::default()
        };
        let mention_plan = router.route(
            &non_diary_mention,
            &UnavailableSystemOne,
            &q,
            &tp,
            &mut metrics,
        );
        assert_ne!(
            mention_plan.task_offer.reason_code,
            OfferReasonCode::DiaryExcluded
        );

        let code_req = RouteRequest {
            features: extract_features("Refactor a.rs and b.rs to share token validation"),
            ..RouteRequest::default()
        };
        let code_plan = router.route(&code_req, &UnavailableSystemOne, &q, &tp, &mut metrics);
        assert!(code_plan.task_offer.suggest_task);
        assert!(code_plan.task_offer.should_plan);
        assert_eq!(
            code_plan.task_offer.reason_code,
            OfferReasonCode::CodeBuildScope
        );
        assert!(code_plan.task_offer.read_only_plan_ceiling);

        let hi_req = RouteRequest {
            features: extract_features("Hello!"),
            ..RouteRequest::default()
        };
        let hi_plan = router.route(&hi_req, &UnavailableSystemOne, &q, &tp, &mut metrics);
        assert!(!hi_plan.task_offer.suggest_task);
        assert!(!hi_plan.task_offer.should_plan);
        assert_eq!(
            hi_plan.task_offer.reason_code,
            OfferReasonCode::GreetingOrChitchat
        );
    }
}
