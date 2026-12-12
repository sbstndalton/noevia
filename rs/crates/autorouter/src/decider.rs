//! Rung 0 hard invariants, in-memory transient feature extraction, Rung 2 rule scorer,
//! Rung 3 static fallback table, and Rung 4 guaranteed non-failing floor.
//!
//! PRIVACY: `extract_features` inspects text strictly in memory and returns only boolean/numeric
//! signals. No raw text is ever stored or logged.

use crate::types::{Category, MessageFeatures, ReasonCode, Role, RouteRequest};

/// Result of Rung 0 hard-invariant evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rung0Outcome {
    pub local_only_locked: bool,
    pub user_pin_role: Option<Role>,
    pub force_vision: bool,
    pub forced_category: Option<Category>,
    pub reason: Option<ReasonCode>,
}

/// Evaluate Rung 0 deterministic hard invariants (< 0.5 ms).
///
/// 1. Diary / Diary-tainted / sealed project / local-only policy -> `local_only_locked = true`
///    (FAIL-CLOSED: cannot be overridden by caller, System 1, or any fallback rung).
/// 2. User explicit pin (`pinned_role` or `explicit_chat_override`) -> always wins.
/// 3. Image attachment present -> requires `Vision` capability.
#[must_use]
pub fn evaluate_rung0(req: &RouteRequest) -> Rung0Outcome {
    let is_diary_private =
        req.project.is_diary || req.project.is_diary_tainted || req.features.has_diary_mention;
    let local_only_locked = is_diary_private || req.project.local_only_policy;
    let force_vision = req.attachments.images > 0;
    let user_pin_role = req.user_saved_roles.pinned_role;

    let (forced_category, reason) = if is_diary_private {
        (
            Some(Category::DiaryPrivate),
            Some(ReasonCode::Rung0DiaryLocalLock),
        )
    } else if user_pin_role.is_some() || req.user_saved_roles.explicit_chat_override.is_some() {
        (None, Some(ReasonCode::Rung0UserPin))
    } else if force_vision {
        (
            Some(Category::Vision),
            Some(ReasonCode::Rung0VisionAttachment),
        )
    } else {
        (None, None)
    };

    Rung0Outcome {
        local_only_locked,
        user_pin_role,
        force_vision,
        forced_category,
        reason,
    }
}

/// Extract transient in-memory boolean/numeric features from a prompt string.
///
/// The prompt slice is never stored, cloned, or logged.
#[must_use]
pub fn extract_features(prompt: &str) -> MessageFeatures {
    let trimmed = prompt.trim();
    let lower = trimmed.to_lowercase();
    let char_len = u32::try_from(trimmed.chars().count()).unwrap_or(u32::MAX);
    let est_tokens = (char_len / 4).max(1);
    let question_count = u8::try_from(trimmed.matches('?').count()).unwrap_or(u8::MAX);

    let has_code_fence = trimmed.contains("```");
    let has_inline_code = !has_code_fence && trimmed.matches('`').count() >= 2;
    let has_stacktrace = contains_any(
        &lower,
        &[
            "traceback",
            "stack trace",
            "stacktrace",
            "panicked at",
            "segmentation fault",
            "segfault",
            "nullpointerexception",
            "typeerror:",
            "referenceerror:",
            "thread '",
            "exit code",
            "deadlock",
            "race condition",
            "memory leak",
            "core dumped",
            "assertion failed",
            "sigsegv",
        ],
    );
    let has_url = lower.contains("http://") || lower.contains("https://") || lower.contains("www.");
    let has_diary_mention = has_word_any(
        &lower,
        &[
            "diary", "diaries", "tagebuch", "dagbok", "dagboek", "diario", "diário",
        ],
    ) || contains_any(
        &lower,
        &[
            "in my journal",
            "my journal",
            "journal entry",
            "journal entries",
            "private journal",
            "personal journal",
            "journal intime",
            "diary tool",
            "sealed diary",
        ],
    );
    let has_math = contains_any(
        &lower,
        &[
            "prove that",
            "proof of",
            "prove the",
            "integral",
            "derivative",
            "eigenvalue",
            "matrix",
            "probability",
            "combinatorics",
            "theorem",
            "lemma",
            "equation",
            "solve for x",
            "solve the recurrence",
            "recurrence",
            "polynomial",
            "induction",
            "modular arithmetic",
            "congruent to",
            "prime numbers",
            "expected number",
            "expected value",
            "fair coin",
            "time complexity",
            "space complexity",
            "asymptotic",
            "upper bound",
            "lower bound",
            "closed form",
            "bayes",
            "markov",
            "pigeonhole",
            "nash equilibrium",
            "game theory",
            "how many ways",
            "minimum number of",
            "maximum number of",
            "if and only if",
            "counterexample",
            "paradox",
            "logic puzzle",
            "knights and knaves",
            "beweise",
            "démontre",
            "demuestra",
            "calculate the exact",
            "step-by-step proof",
            "real solutions",
            "converges",
            "diverges",
            "radius of convergence",
            "lagrange",
            "minimize f(",
            "maximize f(",
            "determinant",
            "p(a|b)",
            "p(b|a)",
            "eigenvector",
            "halting problem",
            "undecidable",
            "diagonalization",
            "congruences",
            "irrational",
            "stationary distribution",
            "partial sum",
            "harmonic series",
            "vertices",
        ],
    );
    let has_code_debug_signal = has_stacktrace
        || contains_any(
            &lower,
            &[
                "debug",
                "root cause",
                "root-cause",
                "why does this crash",
                "why is this failing",
                "why does `",
                "why is `",
                "fix this bug",
                "fix the bug",
                "fix this ",
                "fix the ",
                "failing test",
                "flaky test",
                "off-by-one",
                "use-after-free",
                "borrow checker",
                "borrow-checker",
                "error e0",
                "lifetime error",
                "null pointer",
                "nullptr",
                "undefined behavior",
                "nan in",
                "logit shift",
                "hangs intermittently",
                "corrupts state",
                "oom",
                "crashes when",
                "returns 500",
                "returns 400",
                "returns 403",
                "infinite loop",
                "replayed ",
                "regression in",
            ],
        );
    let has_code_write_signal = contains_any(
        &lower,
        &[
            "implement ",
            "write a function",
            "write a rust",
            "write a python",
            "write a typescript",
            "write a javascript",
            "write a go ",
            "write a c++",
            "write a bash",
            "write a shell",
            "write a sql",
            "write a script",
            "write unit tests",
            "write tests for",
            "create a python",
            "create a rust",
            "create a typescript",
            "create a script",
            "create a cli",
            "create a class",
            "refactor ",
            "add a new endpoint",
            "build a cli",
            "build a parser",
            "scaffold ",
            "migrate this code",
            "code a ",
            "rate limiter",
            "lru cache",
            "sse parser",
            "implementiere",
            "implémente",
            "implementa",
        ],
    );
    let has_code_read_signal = (has_inline_code
        && contains_any(
            &lower,
            &[
                "explain",
                "what does",
                "what are",
                "summarize",
                "review",
                "read this",
                "walk me through",
                "how does",
                "difference between",
            ],
        ))
        || contains_any(
            &lower,
            &[
                "explain this code",
                "explain what this",
                "explain how this",
                "review this diff",
                "review this pr",
                "review this function",
                "code review",
                "summarize this file",
                "summarize the control flow",
                "what does this snippet",
                "what does this function",
                "what does this query",
                "what are the lifetime",
                "walk me through",
                "trace this function",
                "trace the execution",
                "read this module",
                "how does this sql",
                "how does this rust",
                "how does this async",
                "erkläre diesen code",
                "explique ce code",
                "explica este código",
                "spiega cosa fa",
                "review this dockerfile",
                "review this nginx",
                "read this python",
                "read this go ",
                "explain why this react",
                "explain what a foreign key",
                "explain this regex",
                "explain this one-line",
            ],
        );
    let has_planning_signal = contains_any(
        &lower,
        &[
            "architecture",
            "roadmap",
            "trade-off",
            "tradeoff",
            "migration plan",
            "rollout plan",
            "system design",
            "design doc",
            "design a ",
            "disaster recovery",
            "runbook",
            "milestone",
            "phase 1",
            "pros and cons",
            "capacity plan",
            "rfc ",
            "zero downtime",
            "zero-downtime",
            "blue-green",
            "canary deployment",
            "scaling plan",
            "deployment strategy",
            "incident response plan",
            "decision matrix",
            "architektur",
            "plan de migration",
            "planificación",
            "distributed rate limiter",
            "high-availability",
        ],
    );
    let has_long_writing_signal = contains_any(
        &lower,
        &[
            "write an essay",
            "write a report",
            "write a detailed",
            "write a comprehensive",
            "write a thorough",
            "draft a detailed",
            "draft a formal",
            "compose a long",
            "comprehensive report",
            "executive summary",
            "whitepaper",
            "white paper",
            "technical specification",
            "onboarding guide",
            "long-form",
            "postmortem",
            "case study",
            "policy document",
            "deep dive",
            "deep-dive",
            "2000-word",
            "2,000-word",
            "1500-word",
            "1,500-word",
            "1200-word",
            "1,200-word",
            "full proposal",
            "ausführlicher bericht",
            "rapport détaillé",
            "informe detallado",
        ],
    );
    let has_creative_long_signal = contains_any(
        &lower,
        &[
            "short story",
            "write a story",
            "opening chapter",
            "novel chapter",
            "stage play",
            "screenplay",
            "fantasy tale",
            "sci-fi",
            "character backstory",
            "worldbuilding",
            "dialogue between",
            "3-scene",
            "three-act",
            "800-word",
            "1000-word",
            "1,000-word",
            "novella",
            "monologue",
            "fable about",
            "tale about",
            "story about",
            "narrative about",
            "epic poem",
            "ballad about",
            "kurzgeschichte",
            "nouvelle de science",
            "relato corto",
        ],
    );
    let has_creative_signal = has_creative_long_signal
        || contains_any(
            &lower,
            &[
                "write a poem",
                "haiku",
                "limerick",
                "tagline",
                "slogan",
                "brainstorm",
                "tell me a joke",
                "tell a short",
                "dad joke",
                "joke about",
                "product blurb",
                "blurb for",
                "punchy ",
                "catchy ",
                "one-liner",
                "riddle",
                "acrostic",
                "funny",
                "creative copy",
                "fantasy world",
                "gedicht",
                "histoire",
                "poema",
                "poème",
                "poem",
                "witty ",
                "playful ",
                "celebratory",
                "microcopy",
                "welcome banner",
                "metaphor",
                "out-of-office",
                "icon labels",
                "fictional ",
                "snappy ",
                "subheading",
                "alliterative",
                "codenames",
                "status-pill",
                "2-sentence",
                "3-sentence",
                "two-line",
                "1-line",
                "slogans",
                "catchy names",
            ],
        );
    let has_research_signal = has_url
        || contains_any(
            &lower,
            &[
                "search the web",
                "look up online",
                "look up current",
                "look up the latest",
                "find the official",
                "official documentation",
                "official docs",
                "release notes",
                "changelog",
                "latest news",
                "latest benchmarks",
                "latest version",
                "latest release",
                "research the latest",
                "current price",
                "today's weather",
                "recent release",
                "browse ",
                "find sources",
                "check online",
                "what happened today",
                "who won ",
                "current version of",
                "driver requirements",
                "up-to-date",
                "recherchiere im web",
                "cherche sur le web",
                "busca en internet",
                "look up ",
                "search for ",
                "find the latest",
                "find recent",
                "what is the latest",
                "what are the latest",
                "compare the latest",
                "official spec",
                "breaking changes in",
                "new features in",
                "security advisory",
                "cve-",
                "recent papers",
                "published in 202",
            ],
        );
    let imperative_tool_signal = contains_any(
        &lower,
        &[
            "run the command",
            "run tests and",
            "run the unit test",
            "run the test",
            "run the dry-run",
            "search the workspace",
            "edit the file",
            "update the config",
            "open the repo",
            "check git status",
            "deploy ",
            "restart the service",
            "execute ",
            "create a calendar",
            "send an email",
            "trigger the workflow",
            "trigger the n8n",
            "n8n workflow",
            "inspect the last",
            "check disk usage",
            "report anomalies",
            "container logs",
            "automate ",
            "run shell",
            "call the tool",
            "use the mcp",
            "list files in",
            "find all files",
            "clean up old",
            "archive old",
            "sync today's",
            "git worktree",
            "cherry-pick",
            "run clippy",
            "open a draft pr",
            "background tasks",
            "clean up stale",
            "query the local api",
            "save a json",
            "find every todo",
            "backup verification",
            "journal logs",
            "fetch the latest pr",
            "apply the requested",
            "push the branch",
            "run `",
            "verify `",
            "check disk",
        ],
    );
    let has_rag_doc_signal = contains_any(
        &lower,
        &[
            "attached pdf",
            "uploaded document",
            "in this document",
            "from the attached",
            "in the pdf",
            "according to the handbook",
            "project docs",
            "knowledge base",
            "cite the section",
            "page 12",
            "appendix",
            "vertrag",
            "documento adjunto",
            "document joint",
        ],
    );
    let has_domain_signal = has_code_fence
        || has_math
        || has_url
        || has_code_debug_signal
        || has_code_write_signal
        || has_code_read_signal
        || has_planning_signal
        || has_long_writing_signal
        || has_creative_signal
        || has_research_signal
        || imperative_tool_signal
        || has_rag_doc_signal;
    let has_greeting_only = char_len <= 48
        && !has_domain_signal
        && contains_any(
            &lower,
            &[
                "hi",
                "hello",
                "hey",
                "thanks",
                "thank you",
                "good morning",
                "good evening",
                "good night",
                "how are you",
                "yo",
                "sup",
                "hallo",
                "danke",
                "bonjour",
                "merci",
                "hola",
                "gracias",
                "ciao",
                "hei",
                "takk",
                "hej",
                "tack",
                "olá",
                "obrigado",
                "hoi",
                "bedankt",
            ],
        );
    let has_quick_fact_signal = char_len <= 140
        && !has_domain_signal
        && (contains_any(
            &lower,
            &[
                "what is the capital",
                "convert ",
                "how many ",
                "when was ",
                "who invented",
                "define ",
                "definition of",
                "what does ",
                "abbreviation",
                "boiling point",
                "atomic number",
                "utc to ",
                "kilometers to miles",
                "celsius to fahrenheit",
                "was ist die hauptstadt",
                "quelle est la capitale",
                "cuál es la capital",
            ],
        ) || (question_count >= 1 && char_len <= 80));

    MessageFeatures {
        char_len,
        est_tokens,
        language_hint: None,
        has_code_fence,
        has_stacktrace,
        has_math,
        has_url,
        question_count,
        imperative_tool_signal,
        has_greeting_only,
        has_diary_mention,
        has_planning_signal,
        has_long_writing_signal,
        has_creative_signal,
        has_creative_long_signal,
        has_code_read_signal,
        has_code_write_signal,
        has_code_debug_signal,
        has_research_signal,
        has_rag_doc_signal,
        has_quick_fact_signal,
    }
}

/// Rung 2 deterministic multi-signal scorer (`< 2 ms`, runs when System 1 is down/timed out/low-conf).
///
/// Returns `Some((Category, score))` when a signal wins clearly, or `None` to fall to Rung 3.
#[must_use]
pub fn rung2_score(req: &RouteRequest) -> Option<(Category, i32)> {
    let f = &req.features;

    // Hard structural signals first.
    if req.project.is_diary || req.project.is_diary_tainted || f.has_diary_mention {
        return Some((Category::DiaryPrivate, 100));
    }
    if req.attachments.images > 0 {
        return Some((Category::Vision, 95));
    }
    if req.attachments.docs > 0
        || (req.project.has_rag_sources && f.has_rag_doc_signal)
        || f.has_rag_doc_signal
    {
        return Some((Category::DocumentRag, 85));
    }

    let mut scores: [(Category, i32); 12] = [
        (Category::CodeDebug, 0),
        (Category::CodeWrite, 0),
        (Category::CodeRead, 0),
        (Category::ToolAgent, 0),
        (Category::ResearchBrowse, 0),
        (Category::ReasoningMath, 0),
        (Category::Planning, 0),
        (Category::LongWriting, 0),
        (Category::CreativeLong, 0),
        (Category::CreativeShort, 0),
        (Category::QuickFact, 0),
        (Category::Chitchat, 0),
    ];

    let bump = |arr: &mut [(Category, i32); 12], cat: Category, pts: i32| {
        for item in arr.iter_mut() {
            if item.0 == cat {
                item.1 = item.1.saturating_add(pts);
            }
        }
    };

    if f.has_stacktrace {
        bump(&mut scores, Category::CodeDebug, 60);
    }
    if f.has_code_debug_signal {
        bump(&mut scores, Category::CodeDebug, 45);
    }
    if f.has_code_write_signal {
        bump(&mut scores, Category::CodeWrite, 52);
    }
    if f.has_code_read_signal {
        bump(&mut scores, Category::CodeRead, 54);
    }
    if f.has_code_fence {
        bump(&mut scores, Category::CodeRead, 20);
        bump(&mut scores, Category::CodeDebug, 15);
        bump(&mut scores, Category::CodeWrite, 10);
    }
    if f.imperative_tool_signal {
        bump(&mut scores, Category::ToolAgent, 58);
    }
    if req.project.has_custom_tools && f.imperative_tool_signal {
        bump(&mut scores, Category::ToolAgent, 20);
    }
    if f.has_research_signal {
        bump(&mut scores, Category::ResearchBrowse, 56);
    }
    if f.has_url {
        bump(&mut scores, Category::ResearchBrowse, 25);
    }
    if f.has_math {
        bump(&mut scores, Category::ReasoningMath, 55);
    }
    if f.has_planning_signal {
        bump(&mut scores, Category::Planning, 52);
    }
    if f.has_long_writing_signal {
        bump(&mut scores, Category::LongWriting, 55);
    }
    if f.has_creative_long_signal {
        bump(&mut scores, Category::CreativeLong, 62);
    } else if f.has_creative_signal {
        if f.char_len >= 120 || f.has_long_writing_signal {
            bump(&mut scores, Category::CreativeLong, 58);
        } else {
            bump(&mut scores, Category::CreativeShort, 54);
        }
    }
    if f.has_quick_fact_signal {
        bump(&mut scores, Category::QuickFact, 35);
    }
    if f.has_greeting_only {
        bump(&mut scores, Category::Chitchat, 45);
    }

    let mut best: Option<(Category, i32)> = None;
    for &(cat, sc) in &scores {
        if sc <= 0 {
            continue;
        }
        let better = match best {
            None => true,
            Some((_, cur)) => sc > cur,
        };
        if better {
            best = Some((cat, sc));
        }
    }
    best
}

/// Rung 3 static deterministic fallback (< 0.2 ms) when Rung 2 had no positive signal.
#[must_use]
pub fn rung3_static_fallback(req: &RouteRequest) -> Option<Category> {
    if req.attachments.images > 0 {
        return Some(Category::Vision);
    }
    if req.attachments.docs > 0 || req.project.has_rag_sources {
        return Some(Category::DocumentRag);
    }
    if req.features.has_code_fence {
        return Some(Category::CodeRead);
    }
    if req.features.has_url {
        return Some(Category::ResearchBrowse);
    }
    if req.features.char_len <= 32 && req.features.question_count == 0 {
        return Some(Category::Chitchat);
    }
    if req.features.question_count >= 1 && req.features.char_len <= 160 {
        return Some(Category::QuickFact);
    }
    None
}

/// Rung 4 guaranteed non-failing floor (< 0.1 ms) mapped from the user's default role.
#[must_use]
pub const fn rung4_default_category(default_role: Option<Role>) -> Category {
    match default_role {
        Some(Role::Code) => Category::CodeWrite,
        Some(Role::Creative) => Category::CreativeShort,
        Some(Role::Smart) => Category::Planning,
        Some(Role::Vision) => Category::Vision,
        Some(Role::Fast | Role::BackgroundCpu) | None => Category::QuickFact,
    }
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn has_word_any(haystack: &str, words: &[&str]) -> bool {
    haystack
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| !tok.is_empty() && words.contains(&tok))
}
