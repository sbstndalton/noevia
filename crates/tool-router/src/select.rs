//! noevia-core's `server/chat-tool-routing.cjs` in Rust: `createChatToolRouter(...).select`, the
//! task-conditional narrowing of a project's OWN selected toolboxes before the first model call.
//! One embedding of the message ranks the selected boxes (through [`crate::route`]); only the
//! matching ones are kept. It only narrows: a box the project did not select is never added. Any
//! doubt (switch off, one box, embeddings down or late, nothing clears the threshold) keeps the
//! whole selection. Unused until a native chat preparation calls it.
//!
//! Followed rule by rule:
//! - `boxText`: `` `${label || id}: ${description || ''}\n${tools}` `` with one
//!   `` `${name}: ${description || ''}` `` line per tool (a missing name reads `undefined`), cut to
//!   4000 UTF-16 units; the message is cut to 2000 units;
//! - the box-vector cache is keyed by the hex sha256 of `` `${embedModel()}\0${boxText}` `` (UTF-8),
//!   holds `cacheMax` entries and forgets the oldest inserted first (a `Map`: a hit does not refresh,
//!   a key set again keeps its place);
//! - only the boxes missing from the cache are embedded (kind `document`), in one call, then the
//!   message (kind `query`); each call has its own deadline (`timeoutMs`, as Node's `setTimeout`
//!   reads it: below 1, above 2^31-1 or NaN is 1 ms) whose expiry reads
//!   `toolbox embedding timed out after <ms>ms` / `message embedding timed out after <ms>ms`;
//! - a failed or late call keeps the selection with `embeddings unavailable: <message>`;
//! - the selection keeps duplicates and unknown ids in what it returns when nothing is narrowed;
//!   `available` is a `Map`, so of two boxes with one id the later one is used;
//! - [`crate::route`] runs with `offered = the selected boxes`, no user selection, the selected
//!   boxes as fallback, no tool cap, and the router's `topK`/`threshold`; no answer or an empty one
//!   is `no toolbox matched`; `narrowed` is whether a selected box was left out.
//!
//! Fixed on the way (noevia#2821):
//! - Node caches whatever position `i` of the reply holds, so a reply with fewer vectors than texts
//!   stores `undefined` for the rest and those boxes never rank again until the entry is evicted;
//!   here a missing vector is not cached (the box goes unranked this turn and is asked again next
//!   turn).
//! - Node evicts before it reads the vectors back, so with more boxes than `cacheMax` (or a
//!   `cacheMax` of 0) the vectors just fetched are dropped and those boxes are unranked; here the
//!   vectors of this call are used for this call, the cache still evicts as Node does.
//!
//! Named differences:
//! - a cut that splits a surrogate pair keeps the lone high surrogate in JS; here it becomes U+FFFD.
//!   The cache key is the same (Node's UTF-8 encoder writes a lone surrogate as U+FFFD's bytes);
//!   the text sent to the embedder carries U+FFFD where Node sends the lone surrogate.
//! - an error's message is the [`Ports::embed`] error text (Node: `error.message`, `undefined`
//!   when something other than an Error is thrown).
//! - the deadline needs a tokio runtime with its time driver (a task without one panics at the
//!   first wait); a reply that arrives after the deadline is dropped, as in Node.
//! - a tool with no name is ranked under a reserved name that no real tool takes, so two nameless
//!   tools still count as the same name (JS: `undefined === undefined` in the `Set`).
//! - the boxes are typed ([`BoxRow`]): a non-string label, description or tool name reads as
//!   missing (JS would print a truthy number), and a `tools` that is not an array or holds `null`
//!   reads as no tools / an empty tool where Node throws inside `boxText` and answers
//!   `embeddings unavailable: <TypeError>`; manifest rows never take those shapes.
//! - `embedModel()` is read once per call (Node: once per box row; only differs if the identity
//!   changes in the middle of one call).
use crate::{route, Input, ToolBox};
use js_json::{number_to_string, JValue};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// `MESSAGE_CHARS`: UTF-16 units of the message that are embedded.
pub const MESSAGE_CHARS: usize = 2000;
/// `boxText`'s cut, in UTF-16 units.
pub const BOX_TEXT_CHARS: usize = 4000;
/// `EMBED_TIMEOUT_MS`.
pub const EMBED_TIMEOUT_MS: f64 = 5000.0;
/// `cacheMax`'s default.
pub const DEFAULT_CACHE_MAX: f64 = 200.0;
/// Node's `TIMEOUT_MAX` (2^31 - 1 ms).
const TIMEOUT_MAX: f64 = 2_147_483_647.0;
/// The name a nameless tool ranks under (see the module docs).
const NAMELESS_TOOL: &str = "\u{0}undefined";

/// `{ kind }` of an embed call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedKind {
    /// The searched side (box texts).
    Document,
    /// The message.
    Query,
}

impl EmbedKind {
    /// The `kind` string Node passes.
    pub fn as_str(self) -> &'static str {
        match self {
            EmbedKind::Document => "document",
            EmbedKind::Query => "query",
        }
    }
}

/// One tool of a box: `t.function?.name`, `t.function?.description`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolRow {
    pub name: Option<String>,
    pub description: Option<String>,
}

/// One box as `boxes()` gives it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoxRow {
    pub id: String,
    pub label: Option<String>,
    pub description: Option<String>,
    /// `box.tools || []`.
    pub tools: Vec<ToolRow>,
}

impl BoxRow {
    /// A box from its JSON form (`{id, label?, description?, tools?: [{function: {name?, description?}}]}`).
    /// Non-string labels, descriptions and names read as missing; `None` without a string id.
    pub fn from_json(v: &JValue) -> Option<BoxRow> {
        let text = |v: &JValue| v.as_str().map(str::to_owned);
        let id = v.opt("id").as_str()?.to_owned();
        let tools = match v.opt("tools") {
            JValue::Arr(items) => items
                .iter()
                .map(|t| {
                    let f = t.opt("function");
                    ToolRow {
                        name: text(f.opt("name")),
                        description: text(f.opt("description")),
                    }
                })
                .collect(),
            _ => vec![],
        };
        Some(BoxRow {
            id,
            label: text(v.opt("label")),
            description: text(v.opt("description")),
            tools,
        })
    }
}

/// `x || ''` for an optional string.
fn or_empty(v: &Option<String>) -> &str {
    v.as_deref().unwrap_or("")
}

/// `boxText(box)`.
pub fn box_text(b: &BoxRow) -> String {
    let tools: Vec<String> = b
        .tools
        .iter()
        .map(|t| {
            format!(
                "{}: {}",
                t.name.as_deref().unwrap_or("undefined"),
                or_empty(&t.description)
            )
        })
        .collect();
    let label = match b.label.as_deref() {
        Some(l) if !l.is_empty() => l,
        _ => b.id.as_str(),
    };
    js_cut(
        &format!(
            "{label}: {}\n{}",
            or_empty(&b.description),
            tools.join("\n")
        ),
        BOX_TEXT_CHARS,
    )
}

/// `s.slice(0, n)` by UTF-16 units; a pair cut in half leaves U+FFFD (see the module docs).
pub fn js_cut(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    for ch in s.chars() {
        let w = ch.len_utf16();
        if units + w > n {
            if units < n {
                out.push('\u{FFFD}');
            }
            break;
        }
        units += w;
        out.push(ch);
    }
    out
}

/// The cache key: hex `sha256(`${model}\0${text}`)`.
pub fn cache_key(model: &str, text: &str) -> String {
    let mut h = Sha256::new();
    h.update(model.as_bytes());
    h.update([0u8]);
    h.update(text.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The wait Node's `setTimeout(fn, ms)` makes.
pub fn node_timer(ms: f64) -> Duration {
    let ms = if (1.0..=TIMEOUT_MAX).contains(&ms) {
        ms.trunc()
    } else {
        1.0
    };
    // In range by the line above, so the cast is exact.
    Duration::from_millis(ms as u64)
}

/// What the router asks its caller (`createChatToolRouter`'s deps).
pub trait Ports: Send + Sync {
    /// `enabled()`.
    fn enabled(&self) -> bool;
    /// `boxes()`.
    fn boxes(&self) -> Vec<BoxRow>;
    /// `embedModel()` (the embedding identity: model with its profile). Default `''`.
    fn embed_model(&self) -> String {
        String::new()
    }
    /// `embed(texts, { kind })`: one vector per text, in order; `Err` carries the message.
    fn embed(
        &self,
        texts: Vec<String>,
        kind: EmbedKind,
    ) -> impl Future<Output = Result<Vec<Vec<f64>>, String>> + Send;
}

/// `createChatToolRouter`'s numeric options (JS numbers).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    pub top_k: f64,
    pub threshold: f64,
    /// `cacheMax`: NaN or Infinity never evicts, 0 or less keeps nothing.
    pub cache_max: f64,
    pub timeout_ms: f64,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            top_k: crate::DEFAULT_TOP_K,
            threshold: crate::DEFAULT_THRESHOLD,
            cache_max: DEFAULT_CACHE_MAX,
            timeout_ms: EMBED_TIMEOUT_MS,
        }
    }
}

/// `select`'s answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    /// `{ ids: selected, routed: false, reason }`: the whole selection, as given.
    Kept { ids: Vec<String>, reason: String },
    /// `{ ids: picked, routed: true, narrowed, reasons }`: best match first.
    Routed {
        ids: Vec<String>,
        narrowed: bool,
        /// `reasons` as JS reads the object back ([`crate::Routed::reasons`]).
        reasons: Vec<(String, String)>,
    },
}

impl Selection {
    /// `ids`.
    pub fn ids(&self) -> &[String] {
        match self {
            Selection::Kept { ids, .. } | Selection::Routed { ids, .. } => ids,
        }
    }

    /// `routed`.
    pub fn routed(&self) -> bool {
        matches!(self, Selection::Routed { .. })
    }

    /// `reason` of a kept selection.
    pub fn reason(&self) -> Option<&str> {
        match self {
            Selection::Kept { reason, .. } => Some(reason.as_str()),
            Selection::Routed { .. } => None,
        }
    }

    /// The object `select` resolves to, as `JSON.stringify` writes it.
    pub fn to_json(&self) -> JValue {
        let ids =
            |ids: &[String]| JValue::Arr(ids.iter().map(|s| JValue::from(s.as_str())).collect());
        match self {
            Selection::Kept { ids: i, reason } => JValue::obj([
                ("ids", ids(i)),
                ("routed", JValue::Bool(false)),
                ("reason", JValue::from(reason.as_str())),
            ]),
            Selection::Routed {
                ids: i,
                narrowed,
                reasons,
            } => JValue::obj([
                ("ids", ids(i)),
                ("routed", JValue::Bool(true)),
                ("narrowed", JValue::Bool(*narrowed)),
                (
                    "reasons",
                    JValue::Obj(
                        reasons
                            .iter()
                            .map(|(k, v)| (k.clone(), JValue::from(v.as_str())))
                            .collect(),
                    ),
                ),
            ]),
        }
    }
}

/// The box-vector cache: a `Map` in insertion order.
#[derive(Default)]
pub(crate) struct Cache {
    pub(crate) map: HashMap<String, Vec<f64>>,
    order: VecDeque<String>,
}

impl Cache {
    #[cfg(test)]
    fn has(&self, key: &str) -> bool {
        self.map.contains_key(key)
    }

    pub(crate) fn set(&mut self, key: &str, v: Vec<f64>) {
        if self.map.insert(key.to_owned(), v).is_none() {
            self.order.push_back(key.to_owned());
        }
    }

    pub(crate) fn evict_to(&mut self, max: f64) {
        while (self.map.len() as f64) > max {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.map.remove(&oldest);
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }
}

/// `createChatToolRouter(deps)`: one per process, shared by every chat (the cache lives here).
pub struct ChatToolRouter<P> {
    ports: P,
    options: Options,
    cache: Mutex<Cache>,
}

/// One awaited embed call under its deadline.
pub(crate) async fn within<T>(
    fut: impl Future<Output = Result<T, String>>,
    ms: f64,
    label: &str,
) -> Result<T, String> {
    match tokio::time::timeout(node_timer(ms), fut).await {
        Ok(r) => r,
        Err(_) => Err(format!(
            "{label} timed out after {}ms",
            number_to_string(ms)
        )),
    }
}

impl<P: Ports> ChatToolRouter<P> {
    pub fn new(ports: P, options: Options) -> Self {
        ChatToolRouter {
            ports,
            options,
            cache: Mutex::new(Cache::default()),
        }
    }

    /// The ports given at creation.
    pub fn ports(&self) -> &P {
        &self.ports
    }

    /// How many box vectors are cached.
    pub fn cached(&self) -> usize {
        self.lock().len()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        // The cache holds plain data; a panic elsewhere cannot leave it half written.
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `boxEmbeddings(rows)`: the rows with their vectors, from the cache or one embed call.
    async fn box_embeddings(&self, rows: &[&BoxRow]) -> Result<Vec<ToolBox>, String> {
        let model = self.ports.embed_model();
        let keyed: Vec<(&BoxRow, String, String)> = rows
            .iter()
            .map(|b| {
                let text = box_text(b);
                let key = cache_key(&model, &text);
                (*b, text, key)
            })
            .collect();
        // The vectors this call reads: the cached ones as they are now, then the fetched ones
        // (Node reads the cache back after evicting; see the module docs).
        let mut known: HashMap<String, Vec<f64>> = HashMap::new();
        let mut missing: Vec<(String, String)> = vec![];
        {
            let cache = self.lock();
            for (_, text, key) in &keyed {
                match cache.map.get(key) {
                    Some(v) => {
                        known.insert(key.clone(), v.clone());
                    }
                    None => missing.push((text.clone(), key.clone())),
                }
            }
        }
        if !missing.is_empty() {
            let texts = missing.iter().map(|(t, _)| t.clone()).collect();
            let vectors = within(
                self.ports.embed(texts, EmbedKind::Document),
                self.options.timeout_ms,
                "toolbox embedding",
            )
            .await?;
            let mut cache = self.lock();
            for ((_, key), v) in missing.iter().zip(vectors) {
                cache.set(key, v.clone());
                known.insert(key.clone(), v);
            }
            cache.evict_to(self.options.cache_max);
        }
        Ok(keyed
            .into_iter()
            .map(|(b, _, key)| ToolBox {
                id: b.id.clone(),
                tools: b
                    .tools
                    .iter()
                    .map(|t| t.name.clone().unwrap_or_else(|| NAMELESS_TOOL.to_owned()))
                    .collect(),
                never_auto_load: false,
                requires: vec![],
                embedding: known.get(&key).cloned(),
            })
            .collect())
    }

    /// `select(selectedIds, message)`.
    pub async fn select(&self, selected: &[String], message: &str) -> Selection {
        let keep = |reason: String| Selection::Kept {
            ids: selected.to_vec(),
            reason,
        };
        if !self.ports.enabled() {
            return keep("off".to_owned());
        }
        let boxes = self.ports.boxes();
        let mut available: HashMap<&str, &BoxRow> = HashMap::new();
        for b in &boxes {
            available.insert(b.id.as_str(), b);
        }
        let rows: Vec<&BoxRow> = selected
            .iter()
            .filter_map(|id| available.get(id.as_str()).copied())
            .collect();
        if rows.len() <= 1 {
            return keep("nothing to narrow".to_owned());
        }
        let ranked = match self.box_embeddings(&rows).await {
            Ok(r) => r,
            Err(e) => return keep(format!("embeddings unavailable: {e}")),
        };
        let task = match within(
            self.ports
                .embed(vec![js_cut(message, MESSAGE_CHARS)], EmbedKind::Query),
            self.options.timeout_ms,
            "message embedding",
        )
        .await
        {
            Ok(v) => v.into_iter().next(),
            Err(e) => return keep(format!("embeddings unavailable: {e}")),
        };
        let mut seen: HashSet<&str> = HashSet::new();
        let in_selection: Vec<String> = rows
            .iter()
            .filter(|b| seen.insert(b.id.as_str()))
            .map(|b| b.id.clone())
            .collect();
        let offered = |id: &str| seen.contains(id);
        let result = route(&Input {
            boxes: &ranked,
            task_embedding: task.as_deref(),
            offered: &offered,
            user_selection: &[],
            fallback: &in_selection,
            max_tools: f64::INFINITY,
            top_k: self.options.top_k,
            threshold: self.options.threshold,
        });
        if !result.routed || result.boxes.is_empty() {
            return keep("no toolbox matched".to_owned());
        }
        let picked: Vec<String> = result
            .boxes
            .iter()
            .filter(|id| seen.contains(id.as_str()))
            .cloned()
            .collect();
        Selection::Routed {
            narrowed: picked.len() < in_selection.len(),
            ids: picked,
            reasons: result
                .reasons()
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn cut_by_utf16_units() {
        assert_eq!(js_cut("abc", 2), "ab");
        assert_eq!(js_cut("abc", 9), "abc");
        assert_eq!(js_cut("", 0), "");
        // "a😀b": 'a' (1) + pair (2) + 'b' (1).
        assert_eq!(js_cut("a\u{1F600}b", 3), "a\u{1F600}");
        assert_eq!(js_cut("a\u{1F600}b", 2), "a\u{FFFD}");
        assert_eq!(js_cut("a\u{1F600}b", 1), "a");
        assert_eq!(js_cut("\u{e9}\u{e9}", 1), "\u{e9}");
    }

    #[test]
    fn timer_reads_ms_as_node() {
        assert_eq!(node_timer(5000.0), Duration::from_millis(5000));
        assert_eq!(node_timer(20.7), Duration::from_millis(20));
        for odd in [0.0, 0.5, -3.0, f64::NAN, f64::INFINITY, 2_147_483_648.0] {
            assert_eq!(node_timer(odd), Duration::from_millis(1), "{odd}");
        }
        assert_eq!(
            node_timer(TIMEOUT_MAX),
            Duration::from_millis(2_147_483_647)
        );
    }

    #[test]
    fn cache_is_a_map_in_insertion_order() {
        let mut c = Cache::default();
        c.set("a", vec![1.0]);
        c.set("b", vec![2.0]);
        c.set("a", vec![3.0]); // keeps its place
        c.set("c", vec![4.0]);
        c.evict_to(2.0);
        assert!(!c.has("a") && c.has("b") && c.has("c"));
        c.evict_to(f64::NAN);
        assert_eq!(c.len(), 2);
        c.evict_to(f64::INFINITY);
        assert_eq!(c.len(), 2);
        c.evict_to(-1.0);
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn kinds_read_as_node() {
        assert_eq!(EmbedKind::Document.as_str(), "document");
        assert_eq!(EmbedKind::Query.as_str(), "query");
    }
}
