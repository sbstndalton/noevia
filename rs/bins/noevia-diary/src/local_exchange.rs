//! Diary S5a (`DIARY_RUST_LEGACY_STORAGE=1`): native `POST /api/local-exchange`.
//!
//! Runs an ephemeral in-memory diary exchange (`MemoryBackend`, no disk or remote corpus I/O)
//! with exact parity to Python `app.py::local_exchange`:
//! - Auth (`check_auth` + `X-Cowork-Tenant-Assertion`) before heavy body buffering.
//! - Payload validation (400 / 413 / 422) matching `MemoryBackend`, `message`, `entry_target`.
//! - In-memory corpus + `reference_text` + `memory_text` + optional `INDEX.md` standing sections.
//! - Companion answer + aux logging pipeline via `diary-answer` / `diary-core`.
//! - Exact JSON response (`{reply, reasoning, decision, xid, reason, files, [truncated]}`) and
//!   exact SSE stream (`stream: true`).
//! - Exact `503` `modelFailed` error shapes + reasons (`chat_timeout`, `length_cap`,
//!   `empty_answer`) with `saved: false`.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Response};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveTime, Timelike};
use diary_answer::deadline::{Budget, AUX_STEP_DEADLINE_S};
use diary_answer::exchange::{answer_messages, Answered, Exchange, ExchangeError};
use diary_answer::model::Client;
use diary_core::assembler::{Assembler, Store, StoreError};
use diary_core::llm::{self, LlmError, EMPTY_ANSWER_TEXT, LENGTH_CAP_TEXT};
use diary_core::pipeline::{
    Aux, AuxBudget, AuxReply, Failed, Journal as ExchangeJournal, NativeWriteUnavailable, Pipeline,
};
use diary_core::streaming::{self, Failure, MODEL_TIMEOUT_TEXT};
use diary_corpus_write as cw;
use serde_json::{json, Map, Value};

use crate::corpus::{self, Layout};
use crate::exchange::{self, EntryTarget, Frames, Setup, INVALID_ENTRY};
use crate::front::Front;
use crate::py;
use crate::server::{self, App};
use crate::workspace::{self, MAX_FILE, MAX_FILES};

/// `workspace_files.MAX_TOTAL` (12 MiB decoded UTF-8 text across all local files).
pub const MAX_TOTAL: usize = 12 * 1024 * 1024;
/// Maximum characters in `message` or each history entry (`app.py:2095`).
pub const MAX_MESSAGE_CHARS: usize = 32_000;
/// Body read deadline (matching `front.rs`).
const BODY_DEADLINE: Duration = Duration::from_secs(30);

const TOO_LARGE: &[u8] = br#"{"detail":"request body too large"}"#;
const BODY_TIMEOUT: &[u8] = br#"{"detail":"The request body did not arrive in time."}"#;
const INVALID_BODY_422: &[u8] = br#"{"detail":[{"type":"dict_type","loc":["body"],"msg":"Input should be a valid dictionary"}]}"#;

// ------------------------------------------------------------------------------- MemoryBackend

/// Ordered key-value pairs extracted directly from a JSON object without `serde_json/preserve_order`.
struct OrderedEntries(Vec<(String, Value)>);

impl<'de> serde::Deserialize<'de> for OrderedEntries {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = OrderedEntries;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut entries: Vec<(String, Value)> = Vec::new();
                let mut seen: std::collections::HashMap<String, usize> =
                    std::collections::HashMap::new();
                while let Some((k, v)) = map.next_entry::<String, Value>()? {
                    // Python `json.loads` dict semantics: a duplicate key keeps its first position
                    // and takes the last value.
                    if let Some(slot) = seen.get(&k).and_then(|&i| entries.get_mut(i)) {
                        slot.1 = v;
                    } else {
                        seen.insert(k.clone(), entries.len());
                        entries.push((k, v));
                    }
                }

                Ok(OrderedEntries(entries))
            }
        }
        deserializer.deserialize_map(V)
    }
}

/// Extract the `"files"` object entries in exact client wire order from raw JSON body bytes.
fn extract_ordered_files(bytes: &[u8]) -> Option<Vec<(String, Value)>> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum MaybeObj {
        Obj(OrderedEntries),
        Other(serde::de::IgnoredAny),
    }
    struct TopFiles(Option<Vec<(String, Value)>>);
    impl<'de> serde::Deserialize<'de> for TopFiles {
        fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            struct V;
            impl<'de> serde::de::Visitor<'de> for V {
                type Value = TopFiles;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("a JSON object")
                }
                fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
                where
                    A: serde::de::MapAccess<'de>,
                {
                    let mut found = None;
                    while let Some(k) = map.next_key::<String>()? {
                        if k == "files" {
                            // JSON last-wins: a later non-object (or null) `"files"` replaces an
                            // earlier object, exactly as Python's `json.loads` dict does.
                            found = match map.next_value::<MaybeObj>()? {
                                MaybeObj::Obj(OrderedEntries(entries)) => Some(entries),
                                MaybeObj::Other(_) => None,
                            };
                        } else {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                    Ok(TopFiles(found))
                }
            }
            deserializer.deserialize_map(V)
        }
    }
    serde_json::from_slice::<TopFiles>(bytes)
        .ok()
        .and_then(|t| t.0)
}

/// In-memory corpus backend matching Python `workspace_files.MemoryBackend`.
#[derive(Debug, Clone)]
pub struct MemoryBackend {
    pub original: BTreeMap<String, String>,
    pub files: BTreeMap<String, String>,
    pub order: Vec<String>,
}

impl MemoryBackend {
    /// Validate and construct from an ordered list of `(path, value)` entries (preserving client order).
    pub fn from_ordered(entries: &[(String, Value)]) -> Result<Self, (u16, &'static str)> {
        if entries.len() > MAX_FILES {
            return Err((413, "Choose a diary folder with at most 500 Markdown files"));
        }
        let mut total: usize = 0;
        let mut files = BTreeMap::new();
        let mut order = Vec::with_capacity(entries.len());
        for (path, val) in entries {
            if let Err(msg) = workspace::safe_path(path, false) {
                return Err((400, msg));
            }
            let Some(text) = val.as_str() else {
                return Err((413, "Markdown file exceeds 512 KiB"));
            };
            let len = text.len();
            if len > MAX_FILE {
                return Err((413, "Markdown file exceeds 512 KiB"));
            }
            if let Some(prev) = files.insert(path.clone(), text.to_owned()) {
                total = total.saturating_sub(prev.len());
            } else {
                order.push(path.clone());
            }
            total = total.saturating_add(len);
        }
        if total > MAX_TOTAL {
            return Err((413, "Local diary exceeds 12 MiB; choose a smaller folder"));
        }
        Ok(Self {
            original: files.clone(),
            files,
            order,
        })
    }

    /// Validate and construct from the request body's `"files"` field.
    pub fn from_value(raw: Option<&Value>) -> Result<Self, (u16, &'static str)> {
        let Some(Value::Object(map)) = raw else {
            return Err((413, "Choose a diary folder with at most 500 Markdown files"));
        };
        let entries: Vec<(String, Value)> =
            map.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        Self::from_ordered(&entries)
    }

    pub fn ordered_items(&self) -> Vec<(String, String)> {
        self.order
            .iter()
            .filter_map(|p| self.files.get(p).map(|t| (p.clone(), t.clone())))
            .collect()
    }

    pub fn get_text(&self, path: &str) -> Option<&str> {
        self.files.get(path).map(String::as_str)
    }

    pub fn put_text(&mut self, path: &str, text: String) -> Result<(), &'static str> {
        workspace::safe_path(path, false)?;
        if !self.files.contains_key(path) {
            self.order.push(path.to_owned());
        }
        self.files.insert(path.to_owned(), text);
        Ok(())
    }

    /// Files that were created or modified during the exchange.
    pub fn changed_files(&self) -> Map<String, Value> {
        let mut out = Map::new();
        for path in &self.order {
            if let Some(text) = self.files.get(path) {
                if self.original.get(path) != Some(text) {
                    out.insert(path.clone(), Value::String(text.clone()));
                }
            }
        }
        out
    }

    /// Direct children of `dir` ("" is root), matching `MemoryBackend.list_dir` and preserving client order.
    pub fn list_dir(&self, dir: &str) -> Vec<(String, String, bool)> {
        let trimmed = dir.trim_matches('/');
        let prefix = if trimmed.is_empty() {
            String::new()
        } else {
            format!("{trimmed}/")
        };
        let mut seen: HashSet<String> = HashSet::new();
        let mut children: Vec<(String, String, bool)> = Vec::new();
        for key in &self.order {
            if let Some(rest) = key.strip_prefix(&prefix) {
                if rest.is_empty() {
                    continue;
                }
                let name = rest.split('/').next().unwrap_or("");
                if name.is_empty() {
                    continue;
                }
                let is_dir = rest.contains('/');
                if seen.insert(name.to_owned()) {
                    children.push((name.to_owned(), format!("{prefix}{name}"), is_dir));
                }
            }
        }
        children
    }

    /// True if any diary month already exists in this in-memory corpus.
    /// Mirrors `CorpusStore.list_months()` used to gate one-time workspace scaffolding.
    pub fn has_months(&self, layout: &Layout) -> bool {
        if layout.daily {
            let root = corpus::join(&[&layout.entries_prefix]);
            for (year_name, year_path, year_is_dir) in self.list_dir(&root) {
                if !year_is_dir
                    || year_name.len() != 4
                    || !year_name.chars().all(|c| c.is_ascii_digit())
                {
                    continue;
                }
                for (month_name, month_path, month_is_dir) in self.list_dir(&year_path) {
                    if !month_is_dir || !corpus::MONTHS.contains(&month_name.as_str()) {
                        continue;
                    }
                    for (day_name, _, day_is_dir) in self.list_dir(&month_path) {
                        if !day_is_dir && day_name.ends_with(".md") {
                            return true;
                        }
                    }
                }
            }
            return false;
        }
        let dir = corpus::join(&[&layout.monthly_prefix]);
        let entries = self.list_dir(&dir);
        corpus::list_monthly_from_entries(
            entries
                .iter()
                .map(|(name, _, is_dir)| (name.as_str(), *is_dir)),
            layout,
        )
        .map(|v| !v.is_empty())
        .unwrap_or(false)
    }
}

/// Port of `workspace_files.reference_text(files, query="")`, preserving caller order on ties.
pub fn reference_text_ordered(files: &[(String, String)], query: &str) -> String {
    let words: HashSet<String> = match regex::Regex::new(r"\w{3,}") {
        Ok(rx) => rx
            .find_iter(&query.to_lowercase())
            .map(|m| m.as_str().to_owned())
            .collect(),
        Err(_) => HashSet::new(),
    };
    let mut items: Vec<(&str, &str, usize)> = files
        .iter()
        .map(|(p, t)| {
            let low = t.to_lowercase();
            let hits = words.iter().filter(|w| low.contains(w.as_str())).count();
            (p.as_str(), t.as_str(), hits)
        })
        .collect();
    items.sort_by_key(|a| std::cmp::Reverse(a.2));
    let joined = items
        .into_iter()
        .take(8)
        .map(|(p, t, _)| {
            let head = diary_core::pyconv::slice(t, None, Some(4000));
            format!("--- {p} ---\n{head}")
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    diary_core::pyconv::slice(&joined, None, Some(16_000))
}

/// Port of `workspace_files.reference_text(files, query="")`.
pub fn reference_text(files: &BTreeMap<String, String>, query: &str) -> String {
    let ordered: Vec<(String, String)> =
        files.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    reference_text_ordered(&ordered, query)
}

/// Port of `workspace_files.memory_text(store)` over an in-memory backend.
/// Filters non-Markdown and hidden files BEFORE taking the first 40 entries (matching
/// `workspace_files.file_list` + `memory_text`) and preserves client file order.
pub fn memory_text(backend: &MemoryBackend) -> String {
    let mut texts: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for folder in ["", "AI Memory", "memory", "Memory", "context", "Context"] {
        let entries = backend.list_dir(folder);
        let visible = entries.into_iter().filter(|(name, _, is_dir)| {
            !name.is_empty()
                && !name.contains('/')
                && !name.starts_with('.')
                && (*is_dir || name.to_ascii_lowercase().ends_with(".md"))
        });
        for (name, rel, is_dir) in visible.take(40) {
            if is_dir {
                continue;
            }
            if folder.is_empty()
                && !matches!(
                    name.to_ascii_lowercase().as_str(),
                    "memory.md" | "context.md" | "instructions.md"
                )
            {
                continue;
            }
            if let Some(content) = backend.get_text(&rel) {
                if !content.is_empty() && content.len() <= MAX_FILE {
                    let head = diary_core::pyconv::slice(content, None, Some(4000));
                    if seen.insert(rel.clone()) {
                        texts.push((rel, head));
                    } else if let Some(slot) = texts.iter_mut().find(|(k, _)| k == &rel) {
                        slot.1 = head;
                    }
                }
            }
            if texts.len() >= 8 {
                return reference_text_ordered(&texts, "");
            }
        }
    }
    reference_text_ordered(&texts, "")
}

// ------------------------------------------------------------------------------- Store & Journal

/// Read-only context store backed by `MemoryBackend`.
struct MemoryContextStore<'a> {
    backend: &'a MemoryBackend,
    layout: &'a Layout,
    memory: String,
}

impl Store for MemoryContextStore<'_> {
    fn day_text(&self, day: NaiveDate, max_chars: i64) -> Result<String, StoreError> {
        let doc = corpus::document_path(self.layout, day);
        let Some(text) = self.backend.get_text(&doc) else {
            return Ok(String::new());
        };
        Ok(corpus::format_day_text(text, day, max_chars, false))
    }

    fn standing_sections_text(&self, max_chars: i64) -> Result<String, StoreError> {
        if !self.layout.index_enabled {
            return Ok(String::new());
        }
        let idx_path = corpus::index_path(self.layout);
        let text = self.backend.get_text(&idx_path);
        match diary_index_transform::parse_index(text).and_then(|idx| idx.render()) {
            Ok(rendered) => Ok(crate::answer_store::cap_standing(rendered, max_chars)),
            Err(_) => Ok(crate::answer_store::empty_standing_sections_text(max_chars)),
        }
    }

    fn memory_text(&self) -> String {
        self.memory.clone()
    }
}

/// Write-side journal backed by `MemoryBackend`.
struct MemoryJournal<'a> {
    backend: &'a mut MemoryBackend,
    layout: &'a Layout,
    now: NaiveTime,
    has_exchange: bool,
}

impl MemoryJournal<'_> {
    /// Port of `CorpusStore._scaffold`: create-only workspace README seeds on first exchange.
    fn seed_scaffold(&mut self) -> Result<(), (bool, String)> {
        let seeds = [
            (
                self.layout.entries_prefix.as_str(),
                "Diary entries are saved in the configured daily or monthly layout.\n",
            ),
            (
                "AI Memory",
                "Keep durable diary memory and context as Markdown files here.\n",
            ),
            (
                "Raw Sources",
                "Keep original reference material for your diary here.\n",
            ),
        ];
        for (folder, text) in seeds {
            let path = corpus::join(&[folder, "README.md"]);
            if self.backend.get_text(&path).is_none() {
                self.backend
                    .put_text(&path, text.to_owned())
                    .map_err(|e| (false, e.to_owned()))?;
            }
        }
        Ok(())
    }
}

impl ExchangeJournal for MemoryJournal<'_> {
    fn log_exchange(
        &mut self,
        day: &str,
        sub_header: &str,
        me_text: &str,
        claude_text: &str,
    ) -> Result<String, (bool, String)> {
        let Ok(day) = NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
            return Err((false, format!("invalid day {day:?}")));
        };
        let scaffold = !self.has_exchange && !self.backend.has_months(self.layout);
        let xid = crate::write::uuid4().map_err(|e| (false, e.into_message()))?;
        let header_text = if py::strip(sub_header).is_empty() {
            format!("{:02}:{:02}", self.now.hour(), self.now.minute())
        } else {
            format!(
                "{:02}:{:02} \u{2014} {}",
                self.now.hour(),
                self.now.minute(),
                py::strip(sub_header)
            )
        };
        let body = cw::render_exchange(me_text, claude_text, &xid);
        let document = corpus::document_path(self.layout, day);
        let current = self.backend.get_text(&document);
        if current.is_some_and(|t| cw::has_marker(t, &xid)) {
            return Ok(xid);
        }
        let Some(updated) = cw::append_to_month_text(current, day, &header_text, &body) else {
            return Err((false, "invalid day".to_owned()));
        };
        self.backend
            .put_text(&document, updated)
            .map_err(|e| (false, e.to_owned()))?;
        self.has_exchange = true;
        if scaffold {
            self.seed_scaffold()?;
        }
        Ok(xid)
    }

    fn index_enabled(&self) -> bool {
        self.layout.index_enabled
    }

    fn standing_sections_text(&mut self, max_chars: i64) -> Result<String, Failed> {
        if !self.layout.index_enabled {
            return Ok(String::new());
        }
        let idx_path = corpus::index_path(self.layout);
        let text = self.backend.get_text(&idx_path);
        diary_index_transform::parse_index(text)
            .and_then(|idx| idx.render())
            .map(|r| crate::answer_store::cap_standing(r, max_chars))
            .map_err(|_| Failed)
    }

    fn update_standing_sections(
        &mut self,
        open_questions: &Value,
        timeline: &Value,
        today: &str,
    ) -> Result<Option<String>, Failed> {
        if !self.layout.index_enabled {
            return Ok(None);
        }
        let oq = crate::index_support::sanitize_index_ops(open_questions);
        let tl = crate::index_support::sanitize_index_ops(timeline);
        if oq.is_empty() && tl.is_empty() {
            return Ok(None);
        }
        let oq_ops = crate::index_support::to_edit_ops(&oq).map_err(|_| Failed)?;
        let tl_ops = crate::index_support::to_edit_ops(&tl).map_err(|_| Failed)?;
        let idx_path = corpus::index_path(self.layout);
        let current = self.backend.get_text(&idx_path);
        let mut idx = diary_index_transform::parse_index(current).map_err(|_| Failed)?;
        let changed = diary_index_transform::apply_index_edits(&mut idx, &oq_ops, &tl_ops, today)
            .map_err(|_| Failed)?;
        if changed {
            let rendered = idx.render().map_err(|_| Failed)?;
            self.backend
                .put_text(&idx_path, rendered)
                .map_err(|_| Failed)?;
            return Ok(Some(crate::write::uuid4().map_err(|_| Failed)?));
        }
        Ok(None)
    }
}

struct AuxModel<'a> {
    client: &'a Client,
    exchange: &'a Budget,
    handle: tokio::runtime::Handle,
}

impl Aux for AuxModel<'_> {
    fn call(&mut self, budget: AuxBudget, system: &str, prompt: &str) -> Result<AuxReply, Failed> {
        let messages =
            json!([{"role": "system", "content": system}, {"role": "user", "content": prompt}]);
        let maintenance = Budget::new(Some(AUX_STEP_DEADLINE_S), None);
        let b = match budget {
            AuxBudget::Exchange => self.exchange,
            AuxBudget::Maintenance => &maintenance,
        };
        let client = self.client;
        let reply = self
            .handle
            .block_on(b.run(false, Some(AUX_STEP_DEADLINE_S), |p| async move {
                client
                    .chat(&messages, 0.1, Some(2048), None, Some(&p))
                    .await
            }));
        match reply {
            Ok(Ok(r)) => Ok(AuxReply {
                text: r.content,
                truncated: r.truncated,
            }),
            _ => Err(Failed),
        }
    }
}

// ------------------------------------------------------------------------------- Parsed request

struct ParsedLocal {
    backend: MemoryBackend,
    message: String,
    history: Vec<Value>,
    extra: String,
    stream: bool,
    now: DateTime<FixedOffset>,
    day: NaiveDate,
}

fn parse_body(
    body: &Map<String, Value>,
    ordered_files: Option<&[(String, Value)]>,
) -> Result<Option<ParsedLocal>, Box<Response<Body>>> {
    let backend = match ordered_files {
        Some(entries) => MemoryBackend::from_ordered(entries),
        None => MemoryBackend::from_value(body.get("files")),
    }
    .map_err(|(status, msg)| Box::new(server::detail(status, msg)))?;
    let message = match body.get("message") {
        Some(Value::String(s))
            if !py::strip(s).is_empty() && s.chars().count() <= MAX_MESSAGE_CHARS =>
        {
            s.clone()
        }
        _ => {
            return Err(Box::new(server::detail(
                400,
                "message required (maximum 32000 characters)",
            )))
        }
    };
    let (now, day) = match exchange::entry_target(body) {
        Some(EntryTarget::At(now, day)) => (now, day),
        Some(EntryTarget::Invalid) => return Err(Box::new(server::detail(400, INVALID_ENTRY))),
        None => return Ok(None),
    };
    let history_raw: Vec<Value> = match body.get("history") {
        Some(Value::Array(items)) => {
            let start = items.len().saturating_sub(16);
            items
                .get(start..)
                .unwrap_or_default()
                .iter()
                .filter_map(|m| {
                    let obj = m.as_object()?;
                    let content = obj.get("content")?.as_str()?;
                    let role = obj.get("role")?.as_str()?;
                    Some(json!({
                        "role": role,
                        "content": diary_core::pyconv::slice(content, None, Some(MAX_MESSAGE_CHARS as i64)),
                    }))
                })
                .collect()
        }
        _ => Vec::new(),
    };
    let history = exchange::replayable_history(&history_raw);
    let extra = match (body.get("extrasEnabled"), body.get("extraContext")) {
        (Some(Value::Bool(true)), Some(Value::String(s))) => {
            diary_core::pyconv::slice(s, None, Some(12_000))
        }
        _ => String::new(),
    };
    let stream = body.get("stream") == Some(&Value::Bool(true));
    Ok(Some(ParsedLocal {
        backend,
        message,
        history,
        extra,
        stream,
        now,
        day,
    }))
}

fn local_layout(app: &App) -> Option<Layout> {
    let mut base = app.corpus.clone();
    base.monthly_prefix = Value::String(String::new());
    base.index_enabled = Value::Bool(false);
    let empty = serde_json::Map::new();
    corpus::layout_for(&base, &empty, true)
}

// ------------------------------------------------------------------------------- Execution

fn model_failed_response(reason: &'static str, text: &'static str) -> Response<Body> {
    server::json_response(
        503,
        &json!({
            "error": text,
            "detail": text,
            "code": "modelFailed",
            "reason": reason,
            "saved": false,
        }),
    )
}

fn local_error_response(e: &ExchangeError) -> Response<Body> {
    match e {
        ExchangeError::NativeWriteUnavailable => server::json_response(
            503,
            &json!({
                "error": "diary write transform unavailable",
                "code": "writeUnavailable",
            }),
        ),
        ExchangeError::Timeout {
            nothing_saved: true,
            ..
        } => model_failed_response("chat_timeout", MODEL_TIMEOUT_TEXT),
        ExchangeError::Model(LlmError::LengthCap) => {
            model_failed_response("length_cap", LENGTH_CAP_TEXT)
        }
        ExchangeError::Model(LlmError::EmptyAnswer) => {
            model_failed_response("empty_answer", EMPTY_ANSWER_TEXT)
        }
        ExchangeError::Context(_) => server::json_response(
            503,
            &json!({
                "error": "Failed to assemble diary context.",
                "detail": "Failed to assemble diary context.",
                "code": "contextUnavailable",
                "saved": false,
            }),
        ),
        ExchangeError::Timeout {
            nothing_saved: false,
            ..
        }
        | ExchangeError::Model(_) => server::internal_error(),
    }
}

/// Core execution of one local exchange with an optional budget override (for deterministic timeout
/// tests; production passes `None` to use `EXCHANGE_DEADLINE_S` / `FIRST_TOKEN_DEADLINE_S`).
#[allow(clippy::too_many_arguments)]
async fn execute_local_exchange(
    setup: &Setup,
    main: &Client,
    aux: &Client,
    layout: &Layout,
    mut backend: MemoryBackend,
    message: &str,
    mut history: Vec<Value>,
    extra: &str,
    now: NaiveTime,
    day: NaiveDate,
    budget_override: Option<(f64, f64)>,
    mut emit: Option<&mut (dyn FnMut(Value) + Send)>,
) -> Result<Map<String, Value>, ExchangeError> {
    let send = |e: Value, emit: &mut Option<&mut (dyn FnMut(Value) + Send)>| {
        if let Some(f) = emit.as_mut() {
            f(e);
        }
    };
    send(
        json!({"type": "status", "text": "Reading diary entries and memory…"}),
        &mut emit,
    );
    let local_reference = reference_text_ordered(&backend.ordered_items(), message);
    let mem_text = memory_text(&backend);
    let pipeline = Pipeline {
        templates: setup.templates.clone(),
    };
    let messages = {
        let store = MemoryContextStore {
            backend: &backend,
            layout,
            memory: mem_text,
        };
        let assembler = Assembler {
            store: &store,
            search: None,
            cfg: &setup.settings.cfg,
            system_prompt: setup.system_prompt.text().unwrap_or_default(),
            local_reference,
        };
        let ex = Exchange {
            assembler: &assembler,
            main,
            aux,
            pipeline: &pipeline,
            max_answer_tokens: setup.settings.max_answer_tokens,
        };
        ex.context(message, &history, day, extra, None)?
    };
    let budget = match budget_override {
        Some((total_s, first_token_s)) => Budget::new(Some(total_s), Some(first_token_s)),
        None => Budget::new(None, None),
    };
    send(
        json!({"type": "status", "text": "Generating companion response…"}),
        &mut emit,
    );
    let answered: Answered = {
        let forward: Option<&mut (dyn FnMut(Value) + Send)> = match emit.as_mut() {
            Some(f) => Some(&mut **f),
            None => None,
        };
        answer_messages(
            main,
            setup.settings.max_answer_tokens,
            &messages,
            &budget,
            forward,
        )
        .await?
    };
    let Answered {
        visible, truncated, ..
    } = answered;
    let handle = tokio::runtime::Handle::current();
    let outcome = tokio::task::block_in_place(|| {
        let mut aux_model = AuxModel {
            client: aux,
            exchange: &budget,
            handle,
        };
        let mut journal = MemoryJournal {
            backend: &mut backend,
            layout,
            now,
            has_exchange: false,
        };
        let mut progress = |e: Value| {
            if let Some(f) = emit.as_mut() {
                f(e);
            }
        };
        pipeline.log_exchange(
            &mut aux_model,
            &mut journal,
            message,
            &visible,
            "",
            &day.to_string(),
            &mut progress,
        )
    });
    let outcome =
        outcome.map_err(|NativeWriteUnavailable| ExchangeError::NativeWriteUnavailable)?;
    if matches!(outcome.decision, "logged" | "skipped") {
        history.push(json!({"role": "user", "content": message}));
        history.push(json!({"role": "companion", "content": visible}));
    }
    let mut result = Map::new();
    result.insert(
        "reply".into(),
        json!(if truncated {
            llm::with_shortened_note(&visible)
        } else {
            visible
        }),
    );
    result.insert("reasoning".into(), json!(""));
    result.insert("decision".into(), json!(outcome.decision));
    result.insert("xid".into(), json!(outcome.xid));
    result.insert("reason".into(), json!(outcome.reason));
    if truncated {
        result.insert("truncated".into(), json!(true));
    }
    result.insert("files".into(), Value::Object(backend.changed_files()));
    Ok(result)
}

async fn run_parsed(
    app: Arc<App>,
    setup: Arc<Setup>,
    layout: Layout,
    parsed: ParsedLocal,
    budget_override: Option<(f64, f64)>,
) -> Option<Response<Body>> {
    let main_model = exchange::served(&app, false).await;
    let aux_model = exchange::served(&app, true).await;
    let main = exchange::client(&app, &setup, false, main_model)?;
    let aux = exchange::client(&app, &setup, true, aux_model)?;
    if parsed.stream {
        return Some(stream_local_exchange(
            setup,
            main,
            aux,
            layout,
            parsed,
            budget_override,
        ));
    }
    let res = execute_local_exchange(
        &setup,
        &main,
        &aux,
        &layout,
        parsed.backend,
        &parsed.message,
        parsed.history,
        &parsed.extra,
        parsed.now.time(),
        parsed.day,
        budget_override,
        None,
    )
    .await;
    match res {
        Ok(result) => {
            if result.get("decision").and_then(Value::as_str) == Some("error") {
                let reason = result
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("exchange save failed");
                return Some(server::detail(503, reason));
            }
            Some(server::json_response(200, &Value::Object(result)))
        }
        Err(e) => Some(local_error_response(&e)),
    }
}

fn stream_local_exchange(
    setup: Arc<Setup>,
    main: Client,
    aux: Client,
    layout: Layout,
    parsed: ParsedLocal,
    budget_override: Option<(f64, f64)>,
) -> Response<Body> {
    let (tx, rx) = tokio::sync::mpsc::channel::<Bytes>(streaming::QUEUE_LIMIT);
    let (events_tx, mut events_rx) = tokio::sync::mpsc::unbounded_channel::<Option<Value>>();
    let handle = tokio::runtime::Handle::current();
    let frames = tx.clone();
    handle.spawn(async move {
        let _ = frames.send(Bytes::from(streaming::STATUS_FRAME)).await;
        loop {
            let next = tokio::time::timeout(
                Duration::from_secs(streaming::KEEP_ALIVE_AFTER_S),
                events_rx.recv(),
            )
            .await;
            let frame = match next {
                Err(_) => streaming::KEEP_ALIVE_FRAME.to_owned(),
                Ok(None | Some(None)) => break,
                Ok(Some(Some(event))) => streaming::frame(&event),
            };
            if frames.send(Bytes::from(frame)).await.is_err() {
                while let Some(Some(_)) = events_rx.recv().await {}
                break;
            }
        }
    });
    drop(tx);
    let worker = handle.clone();
    handle.spawn_blocking(move || {
        let sink = events_tx.clone();
        let mut emit = |e: Value| {
            if streaming::shown(&e) {
                let _ = sink.send(Some(e));
            }
        };
        let outcome = worker.block_on(execute_local_exchange(
            &setup,
            &main,
            &aux,
            &layout,
            parsed.backend,
            &parsed.message,
            parsed.history,
            &parsed.extra,
            parsed.now.time(),
            parsed.day,
            budget_override,
            Some(&mut emit),
        ));
        let last = match outcome {
            Ok(result) => {
                if result.get("decision").and_then(Value::as_str) == Some("error") {
                    vec![streaming::error_event(Failure::Other)]
                } else {
                    vec![streaming::result_event(&result), streaming::done_event()]
                }
            }
            Err(e) => vec![exchange::failure_event(&e)],
        };
        for e in last {
            let _ = events_tx.send(Some(e));
        }
        let _ = events_tx.send(None);
    });
    let mut resp = Response::builder().status(200);
    for (k, v) in streaming::HEADERS {
        resp = resp.header(k, v);
    }
    resp.body(Body::new(Frames(rx))).unwrap_or_default()
}

// ------------------------------------------------------------------------------- HTTP Entrypoints

fn raw_json(status: u16, body: &'static [u8]) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap_or_default()
}

fn check_pre_buffer(
    app: &App,
    headers: &HeaderMap,
    asserted: bool,
) -> Result<String, Box<Response<Body>>> {
    match server::check_auth(app, headers) {
        Err(()) => return Err(Box::new(server::internal_error())),
        Ok(false) => return Err(Box::new(server::detail(401, "unauthorized"))),
        Ok(true) => {}
    }
    let uid = server::header(headers, "x-cowork-user-id");
    if !server::is_uuid(&uid) {
        return Err(Box::new(server::detail(400, "invalid tenant")));
    }
    if !app.tenant_key.is_empty() && !asserted {
        return Err(Box::new(server::detail(401, "invalid tenant assertion")));
    }
    let uid_lower = uid.to_ascii_lowercase();
    if app.writers.is_deleted_natively(&uid_lower) {
        return Err(Box::new(server::detail(410, "tenant deleted")));
    }
    Ok(uid_lower)
}

fn parse_json_object(bytes: &[u8]) -> Result<Map<String, Value>, Box<Response<Body>>> {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(Box::new(raw_json(422, INVALID_BODY_422))),
    }
}

/// Handle `POST /api/local-exchange` from `front::public` when `DIARY_RUST_LEGACY_STORAGE=1`.
/// Returns `None` only when declining to Python (preserving `buffered` intact).
pub async fn handle_front(
    _front: &Arc<Front>,
    app: &Arc<App>,
    headers: &HeaderMap,
    asserted: bool,
    buffered: &mut Option<Bytes>,
    stream: &mut Option<Body>,
) -> Option<Response<Body>> {
    let setup = app
        .legacy_exchange
        .get()
        .or_else(|| app.exchange.get())
        .cloned()?;
    let layout = local_layout(app)?;
    // Auth + tenant UUID + assertion BEFORE buffering the potentially 12 MiB local folder payload.
    let uid = match check_pre_buffer(app, headers, asserted) {
        Ok(uid) => uid,
        Err(resp) => return Some(*resp),
    };
    if app.writers.is_fenced(&uid) {
        return None;
    }
    let bytes = match (buffered.take(), stream.take()) {
        (Some(b), _) => b,
        (None, Some(s)) => {
            match tokio::time::timeout(BODY_DEADLINE, axum::body::to_bytes(s, server::MAX_BODY))
                .await
            {
                Ok(Ok(b)) => b,
                Ok(Err(_)) => return Some(raw_json(413, TOO_LARGE)),
                Err(_) => return Some(raw_json(408, BODY_TIMEOUT)),
            }
        }
        (None, None) => Bytes::new(),
    };
    *buffered = Some(bytes.clone());
    let body = match parse_json_object(&bytes) {
        Ok(map) => map,
        Err(resp) => return Some(*resp),
    };
    let ordered_files = extract_ordered_files(&bytes);
    let parsed = match parse_body(&body, ordered_files.as_deref()) {
        Ok(Some(p)) => p,
        Ok(None) if app.standalone => return Some(server::detail(400, INVALID_ENTRY)),
        Ok(None) => return None,
        Err(resp) => return Some(*resp),
    };
    run_parsed(app.clone(), setup, layout, parsed, None).await
}

/// Handle `POST /api/local-exchange` from `server::handle` when `DIARY_RUST_LEGACY_STORAGE=1`.
pub async fn handle_server(
    app: &Arc<App>,
    headers: &HeaderMap,
    asserted: bool,
    bytes: Option<Bytes>,
    budget_override: Option<(f64, f64)>,
) -> Response<Body> {
    let Some(setup) = app
        .legacy_exchange
        .get()
        .or_else(|| app.exchange.get())
        .cloned()
    else {
        return server::decline();
    };
    let Some(layout) = local_layout(app) else {
        return server::decline();
    };
    let uid = match check_pre_buffer(app, headers, asserted) {
        Ok(uid) => uid,
        Err(resp) => return *resp,
    };
    if app.writers.is_fenced(&uid) {
        return server::decline();
    }
    let raw_bytes = bytes.as_deref().unwrap_or_default();
    let body = match parse_json_object(raw_bytes) {
        Ok(map) => map,
        Err(resp) => return *resp,
    };
    let ordered_files = extract_ordered_files(raw_bytes);
    let parsed = match parse_body(&body, ordered_files.as_deref()) {
        Ok(Some(p)) => p,
        Ok(None) => return server::decline(),
        Err(resp) => return *resp,
    };
    match run_parsed(app.clone(), setup, layout, parsed, budget_override).await {
        Some(resp) => resp,
        None => server::decline(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::config;
    use axum::routing::{get, post};
    use axum::Router;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::TempDir;

    fn test_setup() -> Arc<Setup> {
        let mut templates = Map::new();
        templates.insert(
            "skip_classifier".into(),
            json!("LOG or SKIP: {user_message}"),
        );
        templates.insert("summarizer".into(), json!("Summarize: {assistant_message}"));
        templates.insert("index_maintenance".into(), json!("SKIP"));
        templates.insert("index_edit".into(), json!("{}"));
        Arc::new(Setup {
            settings: diary_operator::server_config::ExchangeSettings {
                cfg: json!({"context": {"max_today_tokens": 1000, "max_standing_tokens": 1000}}),
                timeout_s: 10.0,
                max_retries: 1,
                max_answer_tokens: 256,
                reasoning_tokens: 0,
            },
            system_prompt: crate::exchange::Prompt::Text("You are a test companion.".into()),
            templates,
        })
    }

    fn test_app(data_root: &std::path::Path, llm_base: &str, auth_token: &str) -> Arc<App> {
        let cfg = config::parse(
            &json!({
                "port": 0,
                "control_token": "ctl",
                "forward_secret": "sec",
                "auth_token": auth_token,
                "tenant_key": "",
                "data_root": data_root.to_str().unwrap(),
                "legacy_user_id": "",
                "corpus": {
                    "monthly_prefix": "",
                    "entry_layout": "monthly",
                    "entries_prefix": "Entries",
                    "index_file": "INDEX.md",
                    "month_file_template": "{year}-{month02}.md",
                    "index_enabled": true
                },
                "llm": {
                    "main": {
                        "base_url": llm_base,
                        "api_key": "",
                        "chat_model": "mock-model",
                        "setting_key": "LLM_CHAT_MODEL", "fallback_setting_key": "LLM_CHAT_MODEL_FALLBACK"
                    },
                    "aux": {
                        "base_url": llm_base,
                        "api_key": "",
                        "chat_model": "mock-model",
                        "setting_key": "LLM_AUX_MODEL", "fallback_setting_key": "LLM_AUX_MODEL_FALLBACK"
                    },
                    "aux_prefers_main": true,
                    "configured": "mock-model"
                }
            })
            .to_string(),
        )
        .unwrap();
        let app = App::new(cfg).with_legacy_storage(true);
        let _ = app.exchange.set(test_setup());
        Arc::new(app)
    }

    fn json_resp(v: Value) -> Response<Body> {
        Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&v).unwrap()))
            .unwrap()
    }

    async fn spawn_mock_llm(mode: &'static str) -> (String, tokio::task::JoinHandle<()>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls2 = calls.clone();
        let router = Router::new()
            .route(
                "/v1/models",
                get(|| async {
                    json_resp(json!({"object": "list", "data": [{"id": "mock-model"}]}))
                }),
            )
            .route(
                "/v1/chat/completions",
                post(move |_body: Bytes| {
                    let c = calls2.fetch_add(1, Ordering::SeqCst);
                    async move {
                        match mode {
                            "happy" => {
                                let content = match c {
                                    0 => "Hello from mock companion!",
                                    1 => "LOG",
                                    _ => "Mock summary.",
                                };
                                json_resp(json!({
                                    "id": "cmpl-1",
                                    "choices": [{
                                        "index": 0,
                                        "message": {"role": "assistant", "content": content},
                                        "finish_reason": "stop"
                                    }]
                                }))
                            }
                            "length_cap" => json_resp(json!({
                                "id": "cmpl-2",
                                "choices": [{
                                    "index": 0,
                                    "message": {"role": "assistant", "content": "", "reasoning_content": "thinking forever"},
                                    "finish_reason": "length"
                                }]
                            })),
                            "empty_answer" => json_resp(json!({
                                "id": "cmpl-3",
                                "choices": [{
                                    "index": 0,
                                    "message": {"role": "assistant", "content": ""},
                                    "finish_reason": "stop"
                                }]
                            })),
                            "slow" => {
                                tokio::time::sleep(Duration::from_secs(5)).await;
                                json_resp(json!({
                                    "id": "cmpl-4",
                                    "choices": [{
                                        "index": 0,
                                        "message": {"role": "assistant", "content": "too late"},
                                        "finish_reason": "stop"
                                    }]
                                }))
                            }
                            _ => json_resp(json!({"choices": []})),
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        (format!("http://127.0.0.1:{port}/v1"), handle)
    }

    fn auth_headers(token: &str, uid: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("authorization", format!("Bearer {token}").parse().unwrap());
        h.insert("x-cowork-user-id", uid.parse().unwrap());
        h.insert("content-type", "application/json".parse().unwrap());
        h
    }

    async fn read_json(resp: Response<Body>) -> (u16, Value) {
        let status = resp.status().as_u16();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let val: Value = serde_json::from_slice(&bytes).unwrap();
        (status, val)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_exchange_auth_and_validation() {
        let tmp = TempDir::new().unwrap();
        let app = test_app(tmp.path(), "http://127.0.0.1:9/v1", "secret-tok");
        let uid = "11111111-1111-4111-8111-111111111111";

        // Missing auth -> 401 before parsing invalid JSON body
        let mut no_auth = HeaderMap::new();
        no_auth.insert("x-cowork-user-id", uid.parse().unwrap());
        let (st, val) = read_json(
            handle_server(&app, &no_auth, false, Some(Bytes::from("not json")), None).await,
        )
        .await;
        assert_eq!(st, 401);
        assert_eq!(val["detail"], "unauthorized");

        // Invalid JSON with valid auth -> 422
        let headers = auth_headers("secret-tok", uid);
        let (st, _) =
            read_json(handle_server(&app, &headers, false, Some(Bytes::from("{bad")), None).await)
                .await;
        assert_eq!(st, 422);

        // Non-object JSON -> 422
        let (st, _) =
            read_json(handle_server(&app, &headers, false, Some(Bytes::from("[1,2]")), None).await)
                .await;
        assert_eq!(st, 422);

        // Invalid path in files -> 400
        let body = json!({"files": {"../escape.md": "hi"}, "message": "hello"}).to_string();
        let (st, val) =
            read_json(handle_server(&app, &headers, false, Some(Bytes::from(body)), None).await)
                .await;
        assert_eq!(st, 400);
        assert_eq!(val["detail"], "Choose a path inside the diary folder");

        // Blank message -> 400
        let body = json!({"files": {}, "message": "   "}).to_string();
        let (st, val) =
            read_json(handle_server(&app, &headers, false, Some(Bytes::from(body)), None).await)
                .await;
        assert_eq!(st, 400);
        assert_eq!(val["detail"], "message required (maximum 32000 characters)");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_exchange_happy_path_updates_in_memory_files() {
        let tmp = TempDir::new().unwrap();
        let (base, srv) = spawn_mock_llm("happy").await;
        let app = test_app(tmp.path(), &base, "tok");
        let headers = auth_headers("tok", "22222222-2222-4222-8222-222222222222");
        let body = json!({
            "files": {"notes.md": "Remember the blue bicycle."},
            "message": "Tell me about the blue bicycle",
            "entryTime": "2026-11-27T10:30:00+00:00",
            "entryDay": "2026-11-27"
        })
        .to_string();
        let (st, val) =
            read_json(handle_server(&app, &headers, false, Some(Bytes::from(body)), None).await)
                .await;
        srv.abort();
        assert_eq!(st, 200, "unexpected reply: {val}");
        assert_eq!(val["reply"], "Hello from mock companion!");
        assert_eq!(val["decision"], "logged");
        assert!(val["xid"].as_str().is_some_and(|s| !s.is_empty()));
        let changed = val["files"].as_object().unwrap();
        assert!(changed.contains_key("2026-11.md"));
        assert!(changed.contains_key("Entries/README.md"));
        assert!(changed.contains_key("AI Memory/README.md"));
        assert!(changed.contains_key("Raw Sources/README.md"));
        assert!(!changed.contains_key("notes.md"));
        assert!(changed["2026-11.md"]
            .as_str()
            .unwrap()
            .contains("Tell me about the blue bicycle"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_exchange_503_model_failed_reasons_parity() {
        let tmp = TempDir::new().unwrap();
        let uid = "33333333-3333-4333-8333-333333333333";
        let headers = auth_headers("tok", uid);
        let req_body = json!({
            "files": {},
            "message": "How are things?",
            "entryTime": "2026-11-27T10:30:00+00:00",
            "entryDay": "2026-11-27"
        })
        .to_string();

        // length_cap
        let (base, srv) = spawn_mock_llm("length_cap").await;
        let app = test_app(tmp.path(), &base, "tok");
        let (st, val) = read_json(
            handle_server(
                &app,
                &headers,
                false,
                Some(Bytes::from(req_body.clone())),
                None,
            )
            .await,
        )
        .await;
        srv.abort();
        assert_eq!(st, 503);
        assert_eq!(val["code"], "modelFailed");
        assert_eq!(val["reason"], "length_cap");
        assert_eq!(val["saved"], false);
        assert_eq!(val["error"], LENGTH_CAP_TEXT);
        assert_eq!(val["detail"], LENGTH_CAP_TEXT);

        // empty_answer
        let (base, srv) = spawn_mock_llm("empty_answer").await;
        let app = test_app(tmp.path(), &base, "tok");
        let (st, val) = read_json(
            handle_server(
                &app,
                &headers,
                false,
                Some(Bytes::from(req_body.clone())),
                None,
            )
            .await,
        )
        .await;
        srv.abort();
        assert_eq!(st, 503);
        assert_eq!(val["code"], "modelFailed");
        assert_eq!(val["reason"], "empty_answer");
        assert_eq!(val["saved"], false);
        assert_eq!(val["error"], EMPTY_ANSWER_TEXT);
        assert_eq!(val["detail"], EMPTY_ANSWER_TEXT);

        // chat_timeout
        let (base, srv) = spawn_mock_llm("slow").await;
        let app = test_app(tmp.path(), &base, "tok");
        let (st, val) = read_json(
            handle_server(
                &app,
                &headers,
                false,
                Some(Bytes::from(req_body)),
                Some((0.15, 0.10)),
            )
            .await,
        )
        .await;
        srv.abort();
        assert_eq!(st, 503);
        assert_eq!(val["code"], "modelFailed");
        assert_eq!(val["reason"], "chat_timeout");
        assert_eq!(val["saved"], false);
        assert_eq!(val["error"], MODEL_TIMEOUT_TEXT);
        assert_eq!(val["detail"], MODEL_TIMEOUT_TEXT);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_exchange_off_mode_declines_byte_identically() {
        let tmp = TempDir::new().unwrap();
        let cfg = config::parse(
            &json!({
                "port": 0,
                "control_token": "ctl",
                "forward_secret": "sec",
                "auth_token": "tok",
                "tenant_key": "",
                "data_root": tmp.path().to_str().unwrap(),
                "legacy_user_id": "",
                "corpus": {
                    "monthly_prefix": "",
                    "entry_layout": "monthly",
                    "entries_prefix": "Entries",
                    "index_file": "INDEX.md",
                    "month_file_template": "{year}-{month02}.md",
                    "index_enabled": false
                },
                "llm": {
                    "main": {"base_url": "http://127.0.0.1:9/v1", "chat_model": "stub", "setting_key": "LLM_CHAT_MODEL", "fallback_setting_key": ""},
                    "aux": {"base_url": "http://127.0.0.1:9/v1", "chat_model": "stub", "setting_key": "LLM_AUX_MODEL", "fallback_setting_key": ""}
                }
            })
            .to_string(),
        )
        .unwrap();
        let app = Arc::new(App::new(cfg).with_legacy_storage(false));
        let req = axum::http::Request::builder()
            .method("POST")
            .uri("/api/local-exchange")
            .header("x-noevia-diary-forward", "sec")
            .header("authorization", "Bearer tok")
            .header("x-cowork-user-id", "11111111-1111-4111-8111-111111111111")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"files":{},"message":"hello"}"#))
            .unwrap();
        let resp = crate::server::handle(app, req).await;
        assert_eq!(resp.status().as_u16(), 421);
        assert_eq!(
            resp.headers().get(crate::server::DECLINE_HEADER).unwrap(),
            "1"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_exchange_streaming_emits_diary_and_done_events() {
        let tmp = TempDir::new().unwrap();
        let (base, srv) = spawn_mock_llm("happy").await;
        let app = test_app(tmp.path(), &base, "tok");
        let headers = auth_headers("tok", "22222222-2222-4222-8222-222222222223");
        let body = json!({
            "files": {},
            "message": "Stream test message",
            "entryTime": "2026-11-27T10:30:00+00:00",
            "entryDay": "2026-11-27",
            "stream": true
        })
        .to_string();
        let resp = handle_server(&app, &headers, false, Some(Bytes::from(body)), None).await;
        assert_eq!(resp.status().as_u16(), 200);
        assert!(resp
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/event-stream"));
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        srv.abort();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(text.contains("Opening diary context"));
        assert!(text.contains("\"type\":\"diary\""));
        assert!(text.contains("\"2026-11.md\""));
        assert!(text.contains("\"type\":\"done\""));
    }

    #[tokio::test]
    async fn context_error_returns_503_context_unavailable() {
        let resp = local_error_response(&ExchangeError::Context(
            diary_core::assembler::ContextError::Store,
        ));
        assert_eq!(resp.status().as_u16(), 503);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["code"], "contextUnavailable");
        assert_eq!(body["saved"], false);
    }

    #[test]
    fn memory_text_filters_hidden_and_non_md_before_taking_40() {
        let mut files = BTreeMap::new();
        let mut order = Vec::new();
        for i in 0..45 {
            let h = format!("AI Memory/.hidden-{i:02}.md");
            order.push(h.clone());
            files.insert(h, "secret".into());
            let t = format!("AI Memory/note-{i:02}.txt");
            order.push(t.clone());
            files.insert(t, "ignored".into());
        }
        let real = "AI Memory/real-note.md".to_owned();
        order.push(real.clone());
        files.insert(real, "important memory".into());
        let backend = MemoryBackend {
            original: files.clone(),
            files,
            order,
        };
        let text = memory_text(&backend);
        assert!(
            text.contains("AI Memory/real-note.md") && text.contains("important memory"),
            "expected real-note.md after filtering >40 hidden/non-md files, got: {text}"
        );
        assert!(!text.contains(".hidden-"));
        assert!(!text.contains(".txt"));
    }

    #[test]
    fn client_file_order_preserved_in_reference_and_memory_text() {
        let raw = br#"{"files":{"AI Memory/z-first.md":"alpha","AI Memory/a-second.md":"beta","z-ref.md":"first ref","a-ref.md":"second ref"},"message":"hello"}"#;
        let ordered = extract_ordered_files(raw).expect("ordered files");
        let backend = MemoryBackend::from_ordered(&ordered).unwrap();
        assert_eq!(
            backend.order,
            vec![
                "AI Memory/z-first.md",
                "AI Memory/a-second.md",
                "z-ref.md",
                "a-ref.md",
            ]
        );
        let mem = memory_text(&backend);
        let z_pos = mem.find("AI Memory/z-first.md").expect("z-first");
        let a_pos = mem.find("AI Memory/a-second.md").expect("a-second");
        assert!(
            z_pos < a_pos,
            "expected z-first before a-second in memory_text: {mem}"
        );

        let ref_txt = reference_text_ordered(&backend.ordered_items(), "unmatchedxyz");
        let zr_pos = ref_txt.find("z-ref.md").expect("z-ref");
        let ar_pos = ref_txt.find("a-ref.md").expect("a-ref");
        assert!(
            zr_pos < ar_pos,
            "expected z-ref before a-ref on tie: {ref_txt}"
        );
    }

    #[test]
    fn duplicate_files_keys_follow_python_last_wins() {
        // A later non-object / null "files" replaces an earlier object.
        assert!(extract_ordered_files(br#"{"files":{"a.md":"x"},"files":null}"#).is_none());
        assert!(extract_ordered_files(br#"{"files":{"a.md":"x"},"files":"nope"}"#).is_none());
        // A later object wins over an earlier non-object.
        let later = extract_ordered_files(br#"{"files":7,"files":{"b.md":"y"}}"#).expect("later");
        assert_eq!(later, vec![("b.md".to_owned(), json!("y"))]);
        // A duplicate path keeps its first position and takes the last value.
        let dup =
            extract_ordered_files(br#"{"files":{"z.md":"1","a.md":"2","z.md":"3"}}"#).expect("dup");
        assert_eq!(
            dup,
            vec![
                ("z.md".to_owned(), json!("3")),
                ("a.md".to_owned(), json!("2")),
            ]
        );
    }
}
