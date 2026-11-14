//! noevia-core's `server/chat-skill-routing.cjs` `createChatSkillRouter(...).select` in Rust: the
//! skill auto-load beside the tool router (same switch, same embedding identity). When one message
//! clearly matches one enabled skill's description, that skill is loaded into the prompt; any doubt
//! (switch off, nothing to load, a blank message, embeddings down, no clear match, a near tie)
//! loads none. Unused until a native chat preparation calls it; the prompt blocks themselves are
//! chat-prepare's (`skill_block`, `pinned_skill_block`).
//!
//! Followed rule by rule:
//! - rows are the skills with `valid !== false`, a non-empty `content` and a non-empty
//!   `description`; with the switch off, no row, or a message that is blank after JS `trim()`:
//!   `off or nothing to load` (the switch is read first, as `||` does);
//! - `skillText` = `` `${name}: ${description}` `` cut to 1000 UTF-16 units (a missing name reads
//!   `undefined`); the cache is keyed by hex sha256 of `` `${embedIdentity()}\0${skillText}` ``,
//!   holds `cacheMax` entries, oldest inserted out first;
//! - the missing skills are embedded (kind `document`) in one call, then the message, cut to 2000
//!   units but not trimmed (kind `query`); a failure is `embeddings unavailable: <message>`;
//! - each row scores the cosine of its vector and the message's (0 when either is missing), rows are
//!   sorted by score, descending and stable; below `threshold` is `no skill matched`, a runner-up
//!   within `margin` is `ambiguous match`, else the best row is `matched` with every row's
//!   `[file, Math.round(score * 1000) / 1000]`.
//!
//! Fixed on the way:
//! - noevia#2822: Node awaits both embed calls with no deadline, so a hung embedder hangs the chat
//!   before its first model call (the tool router got its deadline for this; the skill router did
//!   not). Here each call has the tool router's deadline, `skill embedding timed out after <ms>ms`
//!   / `message embedding timed out after <ms>ms`, and fails open like any other failure.
//! - noevia#2821 (same cache code as the tool router): a short reply is not cached, and the vectors
//!   of this call are read from what was fetched or hit, not from the cache after eviction.
//!
//! Named differences: the U+FFFD rule for a cut surrogate pair and the error text, as in
//! [`crate::select`]; a NaN score sorts last (V8's order for an inconsistent comparator is not
//! specified; vectors with NaN do not come from an embedder); skills are typed
//! ([`SkillRow`]: a non-string field reads as missing); `embedIdentity()` is read once per call.
use crate::cosine;
use crate::select::{cache_key, js_cut, within, Cache, EmbedKind, EMBED_TIMEOUT_MS};
use js_json::JValue;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Mutex, PoisonError};

/// `MESSAGE_CHARS`.
pub const MESSAGE_CHARS: usize = 2000;
/// `skillText`'s cut.
pub const SKILL_TEXT_CHARS: usize = 1000;
/// `MAX_SKILLS`.
pub const MAX_SKILLS: usize = 1;
/// `threshold`'s default.
pub const DEFAULT_THRESHOLD: f64 = 0.5;
/// `margin`'s default.
pub const DEFAULT_MARGIN: f64 = 0.03;

/// One skill of the snapshot pinned for this exchange.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillRow {
    pub file: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub content: Option<String>,
    /// `valid === false`.
    pub invalid: bool,
}

impl SkillRow {
    /// A skill from its JSON form; non-string fields read as missing, `valid` is `false` only
    /// when it is the boolean `false`. `None` for a falsy entry (`s && ...`).
    pub fn from_json(v: &JValue) -> Option<SkillRow> {
        if !v.truthy() {
            return None;
        }
        let text = |k: &str| v.opt(k).as_str().map(str::to_owned);
        Some(SkillRow {
            file: text("file"),
            name: text("name"),
            description: text("description"),
            content: text("content"),
            invalid: v.opt("valid").as_bool() == Some(false),
        })
    }

    fn loadable(&self) -> bool {
        !self.invalid
            && self.content.as_deref().is_some_and(|c| !c.is_empty())
            && self.description.as_deref().is_some_and(|d| !d.is_empty())
    }
}

/// `skillText(s)`.
pub fn skill_text(s: &SkillRow) -> String {
    js_cut(
        &format!(
            "{}: {}",
            s.name.as_deref().unwrap_or("undefined"),
            s.description.as_deref().unwrap_or("undefined")
        ),
        SKILL_TEXT_CHARS,
    )
}

/// JS `String.prototype.trim`'s white space (WhiteSpace and LineTerminator).
fn js_space(c: char) -> bool {
    matches!(
        c,
        '\u{9}'..='\u{D}'
            | ' '
            | '\u{A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

/// `Math.round(x)`: half toward +Infinity.
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let f = x.floor();
    let r = if x - f >= 0.5 { f + 1.0 } else { f };
    // Math.round(-0.4) is -0.
    if r == 0.0 && x < 0.0 {
        -0.0
    } else {
        r
    }
}

/// What the skill router asks its caller.
pub trait SkillPorts: Send + Sync {
    /// `enabled()` (core: the tool router's switch).
    fn enabled(&self) -> bool;
    /// `embedIdentity()`. Default `''`.
    fn embed_identity(&self) -> String {
        String::new()
    }
    /// `embed(texts, { kind })`.
    fn embed(
        &self,
        texts: Vec<String>,
        kind: EmbedKind,
    ) -> impl Future<Output = Result<Vec<Vec<f64>>, String>> + Send;
}

/// `createChatSkillRouter`'s numeric options.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkillOptions {
    pub threshold: f64,
    pub margin: f64,
    pub cache_max: f64,
    /// The deadline of each embed call (noevia#2822; Node has none).
    pub timeout_ms: f64,
}

impl Default for SkillOptions {
    fn default() -> Self {
        SkillOptions {
            threshold: DEFAULT_THRESHOLD,
            margin: DEFAULT_MARGIN,
            cache_max: crate::select::DEFAULT_CACHE_MAX,
            timeout_ms: EMBED_TIMEOUT_MS,
        }
    }
}

/// `select`'s answer.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillPick {
    /// `loaded`: at most [`MAX_SKILLS`] rows.
    pub loaded: Vec<SkillRow>,
    pub reason: String,
    /// `scores` (only when `matched`): every row's file and rounded score, best first.
    pub scores: Option<Vec<(Option<String>, f64)>>,
}

impl SkillPick {
    fn none(reason: impl Into<String>) -> Self {
        SkillPick {
            loaded: vec![],
            reason: reason.into(),
            scores: None,
        }
    }

    /// The answer as `JSON.stringify` writes it, with each loaded skill given by `skill_json`
    /// (Node returns the caller's own objects).
    pub fn to_json(&self, skill_json: impl Fn(&SkillRow) -> JValue) -> JValue {
        let mut pairs = vec![
            (
                "loaded".to_owned(),
                JValue::Arr(self.loaded.iter().map(skill_json).collect()),
            ),
            ("reason".to_owned(), JValue::from(self.reason.as_str())),
        ];
        if let Some(scores) = &self.scores {
            pairs.push((
                "scores".to_owned(),
                JValue::Arr(
                    scores
                        .iter()
                        .map(|(file, score)| {
                            JValue::Arr(vec![
                                file.as_deref().map_or(JValue::Null, JValue::from),
                                JValue::from(*score),
                            ])
                        })
                        .collect(),
                ),
            ));
        }
        JValue::Obj(pairs)
    }
}

/// `createChatSkillRouter(deps)`.
pub struct ChatSkillRouter<P> {
    ports: P,
    options: SkillOptions,
    cache: Mutex<Cache>,
}

impl<P: SkillPorts> ChatSkillRouter<P> {
    pub fn new(ports: P, options: SkillOptions) -> Self {
        ChatSkillRouter {
            ports,
            options,
            cache: Mutex::new(Cache::default()),
        }
    }

    pub fn ports(&self) -> &P {
        &self.ports
    }

    /// How many skill vectors are cached.
    pub fn cached(&self) -> usize {
        self.lock().len()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `select(skills, message)`.
    pub async fn select(&self, skills: &[SkillRow], message: &str) -> SkillPick {
        let rows: Vec<&SkillRow> = skills.iter().filter(|s| s.loadable()).collect();
        if !self.ports.enabled() || rows.is_empty() || message.trim_matches(js_space).is_empty() {
            return SkillPick::none("off or nothing to load");
        }
        let identity = self.ports.embed_identity();
        let keyed: Vec<(String, String)> = rows
            .iter()
            .map(|s| {
                let text = skill_text(s);
                let key = cache_key(&identity, &text);
                (text, key)
            })
            .collect();
        let mut known: HashMap<String, Vec<f64>> = HashMap::new();
        let mut missing: Vec<&(String, String)> = vec![];
        {
            let cache = self.lock();
            for row in &keyed {
                match cache.map.get(&row.1) {
                    Some(v) => {
                        known.insert(row.1.clone(), v.clone());
                    }
                    None => missing.push(row),
                }
            }
        }
        if !missing.is_empty() {
            let texts = missing.iter().map(|(t, _)| t.clone()).collect();
            let vectors = match within(
                self.ports.embed(texts, EmbedKind::Document),
                self.options.timeout_ms,
                "skill embedding",
            )
            .await
            {
                Ok(v) => v,
                Err(e) => return SkillPick::none(format!("embeddings unavailable: {e}")),
            };
            let mut cache = self.lock();
            for ((_, key), v) in missing.iter().zip(vectors) {
                cache.set(key, v.clone());
                known.insert(key.clone(), v);
            }
            cache.evict_to(self.options.cache_max);
        }
        let task = match within(
            self.ports
                .embed(vec![js_cut(message, MESSAGE_CHARS)], EmbedKind::Query),
            self.options.timeout_ms,
            "message embedding",
        )
        .await
        {
            Ok(v) => v.into_iter().next(),
            Err(e) => return SkillPick::none(format!("embeddings unavailable: {e}")),
        };
        let mut ranked: Vec<(&SkillRow, f64)> = rows
            .iter()
            .zip(&keyed)
            .map(|(s, (_, key))| {
                let score = match (known.get(key), task.as_deref()) {
                    (Some(v), Some(t)) => cosine(v, t),
                    _ => 0.0,
                };
                (*s, score)
            })
            .collect();
        // Stable, descending. A NaN score sorts last (a total order: std's sort may panic on an
        // inconsistent comparator); its value is kept for the threshold rules below. -0 and 0 are
        // equal, as `b.score - a.score` reads them.
        let order = |x: f64| {
            if x.is_nan() {
                f64::NEG_INFINITY
            } else if x == 0.0 {
                0.0
            } else {
                x
            }
        };
        ranked.sort_by(|a, b| order(b.1).total_cmp(&order(a.1)));
        let threshold = self.options.threshold;
        let Some(&(_, best)) = ranked.first() else {
            return SkillPick::none("no skill matched");
        };
        if best < threshold {
            return SkillPick::none("no skill matched");
        }
        if let Some(&(_, second)) = ranked.get(1) {
            if best - second < self.options.margin {
                return SkillPick::none("ambiguous match");
            }
        }
        SkillPick {
            loaded: ranked
                .iter()
                .take(MAX_SKILLS)
                .filter(|(_, score)| *score >= threshold)
                .map(|(s, _)| (*s).clone())
                .collect(),
            reason: "matched".to_owned(),
            scores: Some(
                ranked
                    .iter()
                    .map(|(s, score)| (s.file.clone(), js_round(score * 1000.0) / 1000.0))
                    .collect(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_round_is_half_up() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(0.49999999999999994), 0.0);
        assert_eq!(js_round(1.4), 1.0);
        assert!(js_round(-0.4).is_sign_negative());
        assert_eq!(js_round(707.1067811865476), 707.0);
        assert!(js_round(f64::NAN).is_nan());
    }

    #[test]
    fn trim_spaces_are_js_ones() {
        assert!(js_space('\u{FEFF}'));
        assert!(!js_space('\u{85}'));
        assert!(js_space('\u{3000}'));
        assert!(!js_space('x'));
    }

    #[test]
    fn skill_text_reads_missing_name_as_undefined() {
        let s = SkillRow {
            description: Some("d".to_owned()),
            ..SkillRow::default()
        };
        assert_eq!(skill_text(&s), "undefined: d");
        let long = SkillRow {
            name: Some("n".to_owned()),
            description: Some("y".repeat(2000)),
            ..SkillRow::default()
        };
        assert_eq!(skill_text(&long), format!("n: {}", "y".repeat(997)));
    }
}
