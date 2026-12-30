//! Part 7 server side ("She draws anything"): turns short words into a validated block or
//! outline-only dot drawing using the server's own loaded local chat model, cached per user.
//!
//! Guarantees:
//! - Opt-in switch [`SWITCH`] defaults OFF (unset/`""`/`"0"` = off, `"1"` = on, else refuse boot).
//! - Diary provenance refusal happens BEFORE any cache lookup or model call, purely by WHERE the
//!   request comes from (`isDiary`, `diaryJournal`, mandatory `spaceId`, `projectId` including
//!   `cowork-chat-context-diary-*`/`cowork-diary*`/`diary*`/`journal*` and `cowork-chat-context-<id>`,
//!   all copies of `x-noevia-space` and `referer`, and `chatId`/`projectId` metadata in
//!   `free-chats.json`, `projects.json`, sticky marks, and `chat_graph::used_diary`), failing closed
//!   on corrupt or unreadable files and on non-UTF-8 `x-noevia-space` bytes. Never uses regex on `words`.
//! - Clients MUST send a non-empty `spaceId` because browsers strip `#/diary` from `Referer`.
//! - Model names come strictly from the server's own loaded local chat models (never hardcoded,
//!   never triggering a model swap/load): calls go through [`crate::model_maint::router::Router`]
//!   (`no_redirects`, `no_proxy`, engine key/gate credentials) to
//!   `/v1/chat/completions?autoload=false` using the gate's `Lane::Background` headers when
//!   configured. Reports and caches the actual `model` returned by the engine.
//! - Runs at most 1 drawing at a time, steps aside when a user chat is active or arrives (when
//!   `app.agents` is active), and coalesces concurrent duplicate words via `tokio::sync::watch`
//!   under one total deadline.
//! - Strict validation rejects partial, malformed, non-finite, or out-of-range answers (never
//!   returns a half drawing, never caches bad/late/Diary results).
//! - `mode: "novie"` enforces pure open-stroke outlines (`close: false`, `fill: 0`, `solid: false`,
//!   converting ellipses/closed loops into open polylines) so `toPlaces()` never shades interiors.
//! - Cache lives under `users/<id>/drawings/<key_sha256>.json` (never creates `users/<id>` itself),
//!   so account deletion removes a user's drawings automatically. Cache filenames use SHA-256; note
//!   that `drawing.name` may echo the subject words returned by the model. Raw prompt words are
//!   never logged.

use crate::agents_runner;
use crate::model_kind;
use crate::model_library::{self, Location};
use crate::model_maint::router::{self, Router};
use chat_turn::web_dedup::is_diary_project;
use policy_leaves::diary_scope::{is_diary_chat_id, is_diary_space, normalise};
use reqwest::header::{HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{watch, Semaphore};

/// Strict opt-in env flag (`"1"` = on, unset/`""`/`"0"` = off; anything else refuses startup).
pub const SWITCH: &str = "NOEVIA_DRAW_BLOCKS";
pub const FLAG: &str = "drawBlocks";
/// Exact public HTTP route path.
pub const PATH: &str = "/api/draw/blocks";
/// Maximum request body size (16 KiB).
pub const MAX_BODY_BYTES: usize = 16 * 1024;
/// Per-user rate limit: 12 requests per minute.
pub const RATE_LIMIT: u64 = 12;
pub const RATE_WINDOW_MS: i64 = 60_000;
/// At most one drawing generation runs at a time, stepping aside for user chats.
pub const MAX_CONCURRENT_DRAWINGS: usize = 1;
/// Prompt length clamps (matching `noevia-draw.js`).
pub const MAX_WORDS_TINY: usize = 120;
pub const MAX_WORDS_NOVIE: usize = 200;
/// Default strict total deadline for `mode: "tiny"`.
pub const TINY_TIMEOUT: Duration = Duration::from_secs(8);
/// Default strict total deadline for `mode: "novie"` (more room for outline strokes).
pub const NOVIE_TIMEOUT: Duration = Duration::from_secs(30);
/// Token limits per mode.
pub const TINY_MAX_TOKENS: u32 = 768;
pub const NOVIE_MAX_TOKENS: u32 = 2048;
/// Per-user cache limits.
pub const MAX_CACHE_ENTRIES: usize = 256;
pub const MAX_CACHE_ENTRY_BYTES: usize = 64 * 1024;
/// Only remove orphaned `.tmp.*` files older than this age.
const TMP_ORPHAN_AGE_SECS: i64 = 60;
/// Upper bound for upstream HTTP response body reading (128 KiB).
const MAX_UPSTREAM_BYTES: usize = 128 * 1024;
/// Maximum drawing title length in Unicode scalar values.
const MAX_NAME_CHARS: usize = 60;
/// Allowed block part counts.
const MIN_BLOCK_PARTS: usize = 2;
const MAX_BLOCK_PARTS: usize = 14;
/// Allowed outline part counts (validator accepts up to 48; prompt/schema cap at 24).
const MIN_OUTLINE_PARTS: usize = 2;
const MAX_OUTLINE_PARTS: usize = 48;
const MAX_OUTLINE_SCHEMA_PARTS: usize = 24;
/// Allowed points per polyline in outline mode (ellipses expand to 41 open points).
const MIN_OUTLINE_POINTS: usize = 2;
const MAX_OUTLINE_POINTS: usize = 80;
const MAX_OUTLINE_SCHEMA_POINTS: usize = 24;
const ELLIPSE_SEGMENTS: usize = 40;
/// Non-evicting completion path (never triggers an engine model load or swap).
pub const COMPLETION_PATH: &str = "/v1/chat/completions?autoload=false";
/// Cache subdirectory inside each user's own directory (`users/<id>/drawings`).
const CACHE_DIR_NAME: &str = "drawings";
const CACHE_VERSION: u32 = 1;

/// Exact teapot example from `noevia-draw.js` `BLOCKS['A teapot']`, used in [`small_prompt`].
const TEAPOT_EXAMPLE_JSON: &str = r#"{"name":"A teapot","turn":"sway","parts":[{"s":"ball","at":[0,0,0],"size":[5,4,5]},{"s":"tube","from":[4,-0.6,0],"to":[8,2.8,0],"r":[1.4,0.7]},{"s":"ring","at":[-5.4,0.4,0],"r":[2.3,0.45],"face":"front","tone":"mid"},{"s":"ball","at":[0,3.7,0],"size":[2.4,0.7,2.4],"tone":"mid"},{"s":"ball","at":[0,4.8,0],"size":[0.7,0.7,0.7]},{"s":"tube","from":[0,-4.2,0],"to":[0,-3.4,0],"r":[3,3.2],"tone":"dark"}]}"#;

/// Parse [`SWITCH`] strictly: unset/`""`/`"0"` = false, `"1"` = true, anything else errors.
/// Error message never echoes the supplied value.
pub fn parse_switch(raw: Option<&str>) -> Result<bool, String> {
    match raw.map(str::trim) {
        None | Some("") | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(format!("{SWITCH} must be unset, 0 or 1")),
    }
}

/// Drawing mode requested by the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DrawMode {
    #[default]
    Tiny,
    Novie,
}

impl DrawMode {
    pub fn as_str(self) -> &'static str {
        match self {
            DrawMode::Tiny => "tiny",
            DrawMode::Novie => "novie",
        }
    }

    pub fn max_words(self) -> usize {
        match self {
            DrawMode::Tiny => MAX_WORDS_TINY,
            DrawMode::Novie => MAX_WORDS_NOVIE,
        }
    }

    pub fn default_timeout(self) -> Duration {
        match self {
            DrawMode::Tiny => TINY_TIMEOUT,
            DrawMode::Novie => NOVIE_TIMEOUT,
        }
    }

    pub fn max_tokens(self) -> u32 {
        match self {
            DrawMode::Tiny => TINY_MAX_TOKENS,
            DrawMode::Novie => NOVIE_MAX_TOKENS,
        }
    }
}

/// Structured fail-open refusal reasons returned inside HTTP 200 `{ ok: false, reason, drawing: null }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailReason {
    Diary,
    NoModel,
    Busy,
    Timeout,
    BadAnswer,
    Empty,
    Error,
}

impl FailReason {
    pub fn as_str(self) -> &'static str {
        match self {
            FailReason::Diary => "diary",
            FailReason::NoModel => "no-model",
            FailReason::Busy => "busy",
            FailReason::Timeout => "timeout",
            FailReason::BadAnswer => "bad-answer",
            FailReason::Empty => "empty",
            FailReason::Error => "error",
        }
    }
}

/// Provenance inputs checked before any cache lookup or model call (and again before cache write).
#[derive(Debug, Clone, Default)]
pub struct Provenance<'a> {
    pub is_diary: bool,
    pub diary_journal: bool,
    pub space_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub header_spaces: &'a [String],
    pub header_space_invalid_utf8: bool,
    pub referers: &'a [String],
    pub chat_id: Option<&'a str>,
    pub data_dir: Option<&'a Path>,
    pub user_id: &'a str,
}

/// Returns true if a space identifier denotes Diary or the journal space.
pub fn is_diary_or_exact_journal_space(raw: &str) -> bool {
    is_diary_space(raw) || normalise(raw) == "journal"
}

/// Returns true if a project identifier denotes a Diary or journal project
/// (`diary*`, `journal*`, `cowork-diary*`, `cowork-chat-context-diary-*`,
/// `cowork-chat-context-diary_*`).
pub fn is_diary_project_id(raw: &str) -> bool {
    is_diary_project(raw) || normalise(raw).starts_with("cowork-diary")
}

/// Extracts the chat id from a `cowork-chat-context-<chatId>` attachments project id.
fn context_project_chat_id(raw: &str) -> Option<&str> {
    raw.trim()
        .strip_prefix("cowork-chat-context-")
        .filter(|s| !s.is_empty())
}

/// Returns true if a `Referer` header points at a Diary route (`#/diary` or `/diary`).
pub fn referer_is_diary(raw: &str) -> bool {
    let norm = normalise(raw);
    for needle in ["#/diary", "/diary"] {
        let mut search = norm.as_str();
        while let Some(pos) = search.find(needle) {
            let after = search.get(pos + needle.len()..).unwrap_or("");
            let at_boundary = after
                .chars()
                .next()
                .is_none_or(|c| matches!(c, '/' | '?' | '#' | '&' | '=' | '-' | '_' | ' ' | '\t'));
            if at_boundary {
                return true;
            }
            search = after;
        }
    }
    false
}

/// Returns true if `value` marks a chat or project object as Diary-scoped.
fn json_object_is_diary_scoped(obj: &js_json::JValue) -> bool {
    if obj.get("isDiary").as_bool() == Some(true)
        || obj.get("diary").as_bool() == Some(true)
        || obj.get("diaryJournal").as_bool() == Some(true)
    {
        return true;
    }
    for key in ["spaceId", "space_id", "space"] {
        if obj
            .get(key)
            .as_str()
            .is_some_and(is_diary_or_exact_journal_space)
        {
            return true;
        }
    }
    for key in ["projectId", "project_id"] {
        if obj.get(key).as_str().is_some_and(is_diary_project_id) {
            return true;
        }
    }
    false
}

/// Strictly reads a JSON file: only `ErrorKind::NotFound` yields `Ok(None)`.
/// Any other I/O error or invalid JSON yields `Err(())` so callers fail closed.
fn read_json_strict(path: &Path) -> Result<Option<js_json::JValue>, ()> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let text = String::from_utf8_lossy(&bytes);
    js_json::wtf16::parse(&text).map(Some).map_err(|_| ())
}

/// Inspects `projects.json` strictly (via [`server_projects::store::read`]) to check whether
/// `project_id` is Diary-scoped. Fails closed on corrupt/unreadable `projects.json`.
pub fn project_metadata_is_diary(data_dir: &Path, user_id: &str, project_id: &str) -> bool {
    if is_diary_project_id(project_id) {
        return true;
    }
    if let Some(ctx_chat) = context_project_chat_id(project_id) {
        if chat_metadata_is_diary(data_dir, user_id, ctx_chat) {
            return true;
        }
    }
    let Ok(user_dir) = server_projects::store::user_dir(data_dir, user_id) else {
        return true;
    };
    let Ok(projects) = server_projects::store::read(&user_dir) else {
        return true;
    };
    for proj in &projects {
        if proj.get("id").as_str() == Some(project_id) && json_object_is_diary_scoped(proj) {
            return true;
        }
    }
    false
}

/// Inspects the user's workspace chat lists (`free-chats.json`, `projects.json`), sticky Diary
/// mark, and transcript/archive Diary tool history via [`crate::chat_graph::used_diary`].
/// Fails closed (returns `true`) on corrupt or unreadable files.
pub fn chat_metadata_is_diary(data_dir: &Path, user_id: &str, chat_id: &str) -> bool {
    if is_diary_chat_id(chat_id) || is_diary_space(chat_id) {
        return true;
    }
    let Ok(user_dir) = server_projects::store::user_dir(data_dir, user_id) else {
        return true;
    };
    if crate::chat_graph::used_diary(data_dir, user_id, chat_id) {
        return true;
    }
    match read_json_strict(&user_dir.join("free-chats.json")) {
        Ok(None) => {}
        Err(()) => return true,
        Ok(Some(free_chats)) => {
            let items = match &free_chats {
                js_json::JValue::Arr(list) => Some(list.as_slice()),
                other => match other.get("chats") {
                    js_json::JValue::Arr(list) => Some(list.as_slice()),
                    _ => None,
                },
            };
            let Some(list) = items else {
                return true;
            };
            for entry in list {
                if entry.get("id").as_str() == Some(chat_id) && json_object_is_diary_scoped(entry) {
                    return true;
                }
            }
        }
    }
    let Ok(projects) = server_projects::store::read(&user_dir) else {
        return true;
    };
    for proj in &projects {
        let proj_is_diary = proj.get("id").as_str().is_some_and(is_diary_project_id)
            || json_object_is_diary_scoped(proj);
        if let js_json::JValue::Arr(chats) = proj.get("chats") {
            for chat in chats {
                if chat.get("id").as_str() == Some(chat_id)
                    && (proj_is_diary || json_object_is_diary_scoped(chat))
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Returns `true` when the request originates from the Diary (or cannot be verified safe) and must
/// be refused with ZERO model call and ZERO cache access. Never inspects `words`.
pub fn is_diary_provenance(prov: &Provenance<'_>) -> bool {
    if prov.is_diary || prov.diary_journal || prov.header_space_invalid_utf8 {
        return true;
    }
    if prov.space_id.is_some_and(is_diary_or_exact_journal_space) {
        return true;
    }
    if prov
        .header_spaces
        .iter()
        .any(|s| is_diary_or_exact_journal_space(s))
    {
        return true;
    }
    if prov.referers.iter().any(|r| referer_is_diary(r)) {
        return true;
    }
    if let Some(project_id) = prov.project_id.map(str::trim).filter(|s| !s.is_empty()) {
        if is_diary_project_id(project_id) {
            return true;
        }
        let Some(data_dir) = prov.data_dir else {
            return true;
        };
        if project_metadata_is_diary(data_dir, prov.user_id, project_id) {
            return true;
        }
    }
    if let Some(chat_id) = prov.chat_id.map(str::trim).filter(|s| !s.is_empty()) {
        if is_diary_chat_id(chat_id) || is_diary_space(chat_id) {
            return true;
        }
        let Some(data_dir) = prov.data_dir else {
            return true;
        };
        if chat_metadata_is_diary(data_dir, prov.user_id, chat_id) {
            return true;
        }
    }
    false
}

/// Normalize cache key words: clamp to `max_chars`, trim, collapse internal ASCII whitespace to
/// single spaces, lowercase.
pub fn normalize_words(words: &str, max_chars: usize) -> String {
    let clamped: String = words.chars().take(max_chars).collect();
    let mut out = String::with_capacity(clamped.len());
    let mut pending_space = false;
    for ch in clamped.trim().chars() {
        if ch.is_ascii_whitespace() {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

/// SHA-256 lowercase hex digest.
pub fn sha256_hex(input: &[u8]) -> String {
    let digest = Sha256::digest(input);
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Computes the deterministic SHA-256 cache key hex for `(mode, words)`.
pub fn cache_key_hex(mode: DrawMode, words: &str) -> String {
    let norm = normalize_words(words, mode.max_words());
    let material = format!("{}\0{norm}", mode.as_str());
    sha256_hex(material.as_bytes())
}

/// Exact `SCHEMA` from `noevia-draw.js` for constrained JSON-schema decoding in `mode: "tiny"`.
pub fn blocks_schema() -> Value {
    let p3 = json!({
        "type": "array",
        "items": { "type": "integer", "minimum": -10, "maximum": 10 },
        "minItems": 3,
        "maxItems": 3
    });
    let r2 = json!({
        "type": "array",
        "items": { "type": "number", "minimum": 0, "maximum": 10 },
        "minItems": 2,
        "maxItems": 2
    });
    let tn = json!({ "enum": ["light", "mid", "dark", "glow"] });

    json!({
        "type": "object",
        "properties": {
            "name": { "type": "string", "maxLength": 60 },
            "turn": { "enum": ["sway", "spin"] },
            "parts": {
                "type": "array",
                "minItems": 2,
                "maxItems": 14,
                "items": {
                    "anyOf": [
                        {
                            "type": "object",
                            "properties": {
                                "s": { "const": "ball" },
                                "at": p3.clone(),
                                "size": {
                                    "type": "array",
                                    "items": { "type": "number", "minimum": 0.3, "maximum": 10 },
                                    "minItems": 3,
                                    "maxItems": 3
                                },
                                "half": { "enum": ["up", "down"] },
                                "tone": tn.clone()
                            },
                            "required": ["s", "at", "size"],
                            "additionalProperties": false
                        },
                        {
                            "type": "object",
                            "properties": {
                                "s": { "const": "box" },
                                "at": p3.clone(),
                                "size": {
                                    "type": "array",
                                    "items": { "type": "number", "minimum": 0.3, "maximum": 20 },
                                    "minItems": 3,
                                    "maxItems": 3
                                },
                                "lean": { "type": "integer", "minimum": -90, "maximum": 90 },
                                "tone": tn.clone()
                            },
                            "required": ["s", "at", "size"],
                            "additionalProperties": false
                        },
                        {
                            "type": "object",
                            "properties": {
                                "s": { "const": "tube" },
                                "from": p3.clone(),
                                "to": p3.clone(),
                                "r": r2.clone(),
                                "tone": tn.clone()
                            },
                            "required": ["s", "from", "to", "r"],
                            "additionalProperties": false
                        },
                        {
                            "type": "object",
                            "properties": {
                                "s": { "const": "ring" },
                                "at": p3,
                                "r": r2,
                                "face": { "enum": ["front", "up", "side"] },
                                "tone": tn
                            },
                            "required": ["s", "at", "r", "face"],
                            "additionalProperties": false
                        }
                    ]
                }
            }
        },
        "required": ["name", "turn", "parts"],
        "additionalProperties": false
    })
}

/// Compact JSON schema for `mode: "novie"` open-stroke outlines (`x` in ±150, `y` in ±90).
pub fn outline_schema() -> Value {
    let pt = json!({
        "type": "array",
        "prefixItems": [
            { "type": "integer", "minimum": -150, "maximum": 150 },
            { "type": "integer", "minimum": -90, "maximum": 90 }
        ]
    });
    json!({
        "type": "object",
        "properties": {
            "name": { "type": "string", "maxLength": 60 },
            "parts": {
                "type": "array",
                "minItems": MIN_OUTLINE_PARTS,
                "maxItems": MAX_OUTLINE_SCHEMA_PARTS,
                "items": {
                    "type": "object",
                    "properties": {
                        "p": {
                            "type": "array",
                            "items": pt,
                            "minItems": MIN_OUTLINE_POINTS,
                            "maxItems": MAX_OUTLINE_SCHEMA_POINTS
                        },
                        "curve": { "type": "boolean" },
                        "a": { "type": "number", "minimum": 0.25, "maximum": 1.0 },
                        "move": { "enum": ["sway", "bob", "spin"] }
                    },
                    "required": ["p"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["name", "parts"],
        "additionalProperties": false
    })
}

/// Exact `SMALL(words)` prompt from `noevia-draw.js` (clamping `words` to 120 chars).
pub fn small_prompt(words: &str) -> String {
    let clamped: String = words.chars().take(MAX_WORDS_TINY).collect();
    let quoted = serde_json::to_string(&clamped).unwrap_or_else(|_| "\"\"".to_owned());
    format!(
        "Build this thing from 4 to 14 simple blocks. Answer with JSON only.\n\
x goes right, y goes UP, z comes towards you. Numbers from -10 to 10. The middle is 0,0,0. Use most of the space.\n\
Blocks:\n\
{{\"s\":\"ball\",\"at\":[x,y,z],\"size\":[width,height,depth]}}   size is half of each; use it for bodies, heads, fruit, eyes. Add \"half\":\"up\" for a dome, \"half\":\"down\" for a bowl or a boat\n\
{{\"s\":\"box\",\"at\":[x,y,z],\"size\":[w,h,d],\"lean\":0}}   full sizes; lean in degrees\n\
{{\"s\":\"tube\",\"from\":[x,y,z],\"to\":[x,y,z],\"r\":[start,end]}}   end 0 makes a point; use it for legs, necks, roofs, trees\n\
{{\"s\":\"ring\",\"at\":[x,y,z],\"r\":[big,thick],\"face\":\"front\"}}   face: front, up or side; use it for wheels, handles\n\
Each may have \"tone\":\"light\", \"mid\", \"dark\" or \"glow\" (eyes, lamps, flames). Big parts first. Parts must touch. \"turn\":\"spin\" for round things, else \"sway\".\n\
Example, a teapot:\n\
{TEAPOT_EXAMPLE_JSON}\n\
Now build: {quoted}"
    )
}

/// Outline-only prompt for `mode: "novie"`, honoring rough open lines in the dust (no shading,
/// no solid fills, no closed shapes — repeat the starting point at the end of `p` to close a loop).
pub fn novie_outline_prompt(words: &str) -> String {
    let clamped: String = words.chars().take(MAX_WORDS_NOVIE).collect();
    let quoted = serde_json::to_string(&clamped).unwrap_or_else(|_| "\"\"".to_owned());
    format!(
        "You are drawing rough open outlines in the dust for a display made of 1600 small dots. \
Keep it quiet and honest: open lines only, NO shading and NO solid fills.\n\
\n\
Answer with JSON only:\n\
{{\"name\":\"what it is, 2 to 6 words\",\"parts\":[{{\"p\":[[x,y],...],\"curve\":true,\"a\":1,\"move\":\"sway\"}}]}}\n\
\n\
- x runs from -150 to 150, y from -90 to 90, y grows DOWNWARDS.\n\
- 2 to 24 parts, 2 to 24 points each. Outline first, then a few spare inner lines.\n\
- Every part is an open stroke. To make a closed loop, repeat the first [x, y] point as the last point.\n\
- Optional: \"curve\" (bool), \"a\" (0.25 to 1), \"move\" (\"sway\", \"bob\", or \"spin\").\n\
- No letters, no words, no frame.\n\
\n\
Subject: {quoted}"
    )
}

/// Extracts a JSON object from model output, rejecting stray prose or non-objects.
pub fn extract_json_object(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if trimmed.starts_with("```") {
        let rest = trimmed.strip_prefix("```")?;
        let rest = rest
            .strip_prefix("json")
            .or_else(|| rest.strip_prefix("JSON"))
            .unwrap_or(rest);
        let rest = rest
            .strip_prefix('\n')
            .or_else(|| rest.strip_prefix("\r\n"))?;
        rest.strip_suffix("```")?.trim()
    } else {
        trimmed
    };
    if !candidate.starts_with('{') || !candidate.ends_with('}') {
        return None;
    }
    let val: Value = serde_json::from_str(candidate).ok()?;
    val.is_object().then_some(val)
}

fn check_allowed_keys(obj: &serde_json::Map<String, Value>, allowed: &[&str]) -> bool {
    obj.keys().all(|k| allowed.contains(&k.as_str()))
}

fn finite_in(v: &Value, min: f64, max: f64) -> Option<f64> {
    let n = v.as_f64()?;
    if n.is_finite() && n >= min && n <= max {
        Some(n)
    } else {
        None
    }
}

fn parse_vec3(v: &Value, min: f64, max: f64) -> Option<[f64; 3]> {
    let arr = v.as_array()?;
    if arr.len() != 3 {
        return None;
    }
    Some([
        finite_in(arr.first()?, min, max)?,
        finite_in(arr.get(1)?, min, max)?,
        finite_in(arr.get(2)?, min, max)?,
    ])
}

fn parse_vec2(v: &Value, min: f64, max: f64) -> Option<[f64; 2]> {
    let arr = v.as_array()?;
    if arr.len() != 2 {
        return None;
    }
    Some([
        finite_in(arr.first()?, min, max)?,
        finite_in(arr.get(1)?, min, max)?,
    ])
}

fn parse_tone(obj: &serde_json::Map<String, Value>) -> Result<Option<String>, &'static str> {
    match obj.get("tone") {
        None => Ok(None),
        Some(v) => match v.as_str() {
            Some(t @ ("light" | "mid" | "dark" | "glow")) => Ok(Some(t.to_owned())),
            _ => Err("bad-tone"),
        },
    }
}

fn validate_name(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?.trim();
    if s.is_empty() || s.chars().count() > MAX_NAME_CHARS || s.chars().any(char::is_control) {
        return None;
    }
    Some(s.to_owned())
}

fn num_json(n: f64) -> Value {
    const MAX_EXACT_INT: f64 = 9_007_199_254_740_991.0;
    if n.fract() == 0.0 && n.abs() <= MAX_EXACT_INT {
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        let i = n as i64;
        #[allow(clippy::cast_precision_loss)]
        if (i as f64) == n {
            return Value::from(i);
        }
    }
    serde_json::Number::from_f64(n)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn vec3_json([x, y, z]: [f64; 3]) -> Value {
    Value::Array(vec![num_json(x), num_json(y), num_json(z)])
}

fn vec2_json([a, b]: [f64; 2]) -> Value {
    Value::Array(vec![num_json(a), num_json(b)])
}

/// Strictly validates a `mode: "tiny"` block drawing JSON string.
/// Rejects the entire drawing if ANY part is invalid or if fewer than 2 or more than 14 parts exist.
pub fn validate_blocks_drawing(raw: &str) -> Result<Value, &'static str> {
    let root_val = extract_json_object(raw).ok_or("bad-json")?;
    let root = root_val.as_object().ok_or("bad-root")?;
    if !check_allowed_keys(root, &["name", "turn", "parts"]) {
        return Err("extra-root-field");
    }
    let name = validate_name(root.get("name")).ok_or("bad-name")?;
    let turn = match root.get("turn").and_then(Value::as_str) {
        Some(t @ ("sway" | "spin")) => t,
        _ => return Err("bad-turn"),
    };
    let raw_parts = root
        .get("parts")
        .and_then(Value::as_array)
        .ok_or("bad-parts")?;
    if !(MIN_BLOCK_PARTS..=MAX_BLOCK_PARTS).contains(&raw_parts.len()) {
        return Err("parts-count");
    }

    let mut clean_parts = Vec::with_capacity(raw_parts.len());
    for part_val in raw_parts {
        let obj = part_val.as_object().ok_or("bad-part")?;
        let shape = obj.get("s").and_then(Value::as_str).ok_or("bad-shape")?;
        let tone = parse_tone(obj)?;
        let mut out = serde_json::Map::new();
        out.insert("s".to_owned(), Value::String(shape.to_owned()));
        match shape {
            "ball" => {
                if !check_allowed_keys(obj, &["s", "at", "size", "half", "tone"]) {
                    return Err("extra-ball-field");
                }
                let at =
                    parse_vec3(obj.get("at").ok_or("missing-at")?, -10.0, 10.0).ok_or("bad-at")?;
                let size = parse_vec3(obj.get("size").ok_or("missing-size")?, 0.3, 10.0)
                    .ok_or("bad-size")?;
                out.insert("at".to_owned(), vec3_json(at));
                out.insert("size".to_owned(), vec3_json(size));
                if let Some(half_val) = obj.get("half") {
                    match half_val.as_str() {
                        Some(h @ ("up" | "down")) => {
                            out.insert("half".to_owned(), Value::String(h.to_owned()));
                        }
                        _ => return Err("bad-half"),
                    }
                }
            }
            "box" => {
                if !check_allowed_keys(obj, &["s", "at", "size", "lean", "tone"]) {
                    return Err("extra-box-field");
                }
                let at =
                    parse_vec3(obj.get("at").ok_or("missing-at")?, -10.0, 10.0).ok_or("bad-at")?;
                let size = parse_vec3(obj.get("size").ok_or("missing-size")?, 0.3, 20.0)
                    .ok_or("bad-size")?;
                out.insert("at".to_owned(), vec3_json(at));
                out.insert("size".to_owned(), vec3_json(size));
                if let Some(lean_val) = obj.get("lean") {
                    let lean = finite_in(lean_val, -90.0, 90.0).ok_or("bad-lean")?;
                    out.insert("lean".to_owned(), num_json(lean));
                }
            }
            "tube" => {
                if !check_allowed_keys(obj, &["s", "from", "to", "r", "tone"]) {
                    return Err("extra-tube-field");
                }
                let from = parse_vec3(obj.get("from").ok_or("missing-from")?, -10.0, 10.0)
                    .ok_or("bad-from")?;
                let to =
                    parse_vec3(obj.get("to").ok_or("missing-to")?, -10.0, 10.0).ok_or("bad-to")?;
                let [fx, fy, fz] = from;
                let [tx, ty, tz] = to;
                let dx = tx - fx;
                let dy = ty - fy;
                let dz = tz - fz;
                let length = (dx * dx + dy * dy + dz * dz).sqrt();
                if !length.is_finite() || length < 0.1 {
                    return Err("degenerate-tube");
                }
                let r = parse_vec2(obj.get("r").ok_or("missing-r")?, 0.0, 10.0).ok_or("bad-r")?;
                if r.first().copied().unwrap_or(0.0) <= 0.0
                    && r.get(1).copied().unwrap_or(0.0) <= 0.0
                {
                    return Err("zero-tube-radius");
                }
                out.insert("from".to_owned(), vec3_json(from));
                out.insert("to".to_owned(), vec3_json(to));
                out.insert("r".to_owned(), vec2_json(r));
            }
            "ring" => {
                if !check_allowed_keys(obj, &["s", "at", "r", "face", "tone"]) {
                    return Err("extra-ring-field");
                }
                let at =
                    parse_vec3(obj.get("at").ok_or("missing-at")?, -10.0, 10.0).ok_or("bad-at")?;
                let r = parse_vec2(obj.get("r").ok_or("missing-r")?, 0.0, 10.0).ok_or("bad-r")?;
                if r.first().copied().unwrap_or(0.0) < 0.3
                    || r.get(1).copied().unwrap_or(0.0) < 0.12
                {
                    return Err("degenerate-ring");
                }
                let face = match obj.get("face").and_then(Value::as_str) {
                    Some(f @ ("front" | "up" | "side")) => f,
                    _ => return Err("bad-face"),
                };
                out.insert("at".to_owned(), vec3_json(at));
                out.insert("r".to_owned(), vec2_json(r));
                out.insert("face".to_owned(), Value::String(face.to_owned()));
            }
            _ => return Err("unknown-shape"),
        }
        if let Some(t) = tone {
            out.insert("tone".to_owned(), Value::String(t));
        }
        clean_parts.push(Value::Object(out));
    }

    Ok(json!({
        "name": name,
        "turn": turn,
        "parts": clean_parts
    }))
}

fn ellipse_to_open_polyline(cx: f64, cy: f64, rx: f64, ry: f64) -> Value {
    let mut pts = Vec::with_capacity(ELLIPSE_SEGMENTS + 1);
    for i in 0..=ELLIPSE_SEGMENTS {
        #[allow(clippy::cast_precision_loss)]
        let angle = (i % ELLIPSE_SEGMENTS) as f64 / (ELLIPSE_SEGMENTS as f64) * TAU;
        let x = (cx + rx * angle.cos()).clamp(-150.0, 150.0);
        let y = (cy + ry * angle.sin()).clamp(-90.0, 90.0);
        pts.push(vec2_json([
            (x * 100.0).round() / 100.0,
            (y * 100.0).round() / 100.0,
        ]));
    }
    Value::Array(pts)
}

/// Strictly validates a `mode: "novie"` outline drawing JSON string.
/// Enforces Novie's wish so `noevia-draw.js` `toPlaces()` never triggers its 0.18 default fill:
/// every emitted part is an open stroke (`close: false`, `fill: 0`, `solid: false`). Any ellipse
/// `o` is expanded into a 41-point open polyline, and closed polylines repeat their first point.
pub fn validate_outline_drawing(raw: &str) -> Result<Value, &'static str> {
    let root_val = extract_json_object(raw).ok_or("bad-json")?;
    let root = root_val.as_object().ok_or("bad-root")?;
    if !check_allowed_keys(root, &["name", "parts"]) {
        return Err("extra-root-field");
    }
    let name = validate_name(root.get("name")).ok_or("bad-name")?;
    let raw_parts = root
        .get("parts")
        .and_then(Value::as_array)
        .ok_or("bad-parts")?;
    if !(MIN_OUTLINE_PARTS..=MAX_OUTLINE_PARTS).contains(&raw_parts.len()) {
        return Err("parts-count");
    }

    let mut clean_parts = Vec::with_capacity(raw_parts.len());
    for part_val in raw_parts {
        let obj = part_val.as_object().ok_or("bad-part")?;
        if !check_allowed_keys(
            obj,
            &[
                "p", "o", "curve", "close", "fill", "solid", "a", "move", "at",
            ],
        ) {
            return Err("extra-outline-field");
        }
        let has_p = obj.contains_key("p");
        let has_o = obj.contains_key("o");
        if has_p == has_o {
            return Err("outline-geometry-required");
        }
        let wants_close = obj.get("close").and_then(Value::as_bool).unwrap_or(false);
        let mut out = serde_json::Map::new();
        if let Some(p_val) = obj.get("p") {
            let pts = p_val.as_array().ok_or("bad-points")?;
            if !(MIN_OUTLINE_POINTS..=MAX_OUTLINE_POINTS).contains(&pts.len()) {
                return Err("points-count");
            }
            let mut clean_pts = Vec::with_capacity(pts.len() + 1);
            for pt in pts {
                let pair = pt.as_array().ok_or("bad-point")?;
                if pair.len() != 2 {
                    return Err("bad-point-len");
                }
                let x = finite_in(pair.first().ok_or("bad-point")?, -150.0, 150.0)
                    .ok_or("point-x-oob")?;
                let y =
                    finite_in(pair.get(1).ok_or("bad-point")?, -90.0, 90.0).ok_or("point-y-oob")?;
                clean_pts.push(vec2_json([x, y]));
            }
            if wants_close
                && clean_pts.len() < MAX_OUTLINE_POINTS
                && clean_pts.first() != clean_pts.last()
            {
                if let Some(first) = clean_pts.first().cloned() {
                    clean_pts.push(first);
                }
            }
            out.insert("p".to_owned(), Value::Array(clean_pts));
        } else if let Some(o_val) = obj.get("o") {
            let arr = o_val.as_array().ok_or("bad-ellipse")?;
            if arr.len() != 4 {
                return Err("bad-ellipse-len");
            }
            let cx = finite_in(arr.first().ok_or("bad-ellipse")?, -150.0, 150.0)
                .ok_or("ellipse-cx-oob")?;
            let cy =
                finite_in(arr.get(1).ok_or("bad-ellipse")?, -90.0, 90.0).ok_or("ellipse-cy-oob")?;
            let rx =
                finite_in(arr.get(2).ok_or("bad-ellipse")?, 0.0, 150.0).ok_or("ellipse-rx-oob")?;
            let ry =
                finite_in(arr.get(3).ok_or("bad-ellipse")?, 0.0, 90.0).ok_or("ellipse-ry-oob")?;
            if rx <= 0.0 || ry <= 0.0 {
                return Err("degenerate-ellipse");
            }
            out.insert("p".to_owned(), ellipse_to_open_polyline(cx, cy, rx, ry));
        }

        if let Some(curve) = obj.get("curve") {
            out.insert(
                "curve".to_owned(),
                Value::Bool(curve.as_bool().ok_or("bad-curve")?),
            );
        }
        if let Some(a_val) = obj.get("a") {
            let a = finite_in(a_val, 0.25, 1.0).ok_or("bad-alpha")?;
            out.insert("a".to_owned(), num_json(a));
        }
        if let Some(mv_val) = obj.get("move") {
            match mv_val.as_str() {
                Some(mv @ ("sway" | "bob" | "spin")) => {
                    out.insert("move".to_owned(), Value::String(mv.to_owned()));
                }
                _ => return Err("bad-move"),
            }
        }
        if let Some(at_val) = obj.get("at") {
            let pair = at_val.as_array().ok_or("bad-at")?;
            if pair.len() != 2 {
                return Err("bad-at-len");
            }
            let x = finite_in(pair.first().ok_or("bad-at")?, -150.0, 150.0).ok_or("at-x-oob")?;
            let y = finite_in(pair.get(1).ok_or("bad-at")?, -90.0, 90.0).ok_or("at-y-oob")?;
            out.insert("at".to_owned(), vec2_json([x, y]));
        }

        // Open stroke only: prevents `toPlaces()` from applying its 0.18 default interior fill.
        out.insert("close".to_owned(), Value::Bool(false));
        out.insert("fill".to_owned(), Value::from(0));
        out.insert("solid".to_owned(), Value::Bool(false));
        clean_parts.push(Value::Object(out));
    }

    Ok(json!({
        "name": name,
        "parts": clean_parts
    }))
}

/// Validates a drawing according to `mode`.
pub fn validate_drawing(mode: DrawMode, raw: &str) -> Result<Value, &'static str> {
    match mode {
        DrawMode::Tiny => validate_blocks_drawing(raw),
        DrawMode::Novie => validate_outline_drawing(raw),
    }
}

fn candidate_id(model: &model_library::Model) -> &str {
    model
        .ini_section
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&model.name)
}

/// Returns the model id if a router row is currently loaded, serves chat (not embedding/reranking),
/// and is not assigned a system-routing role.
pub fn is_loaded_chat_row(row: &Value, roles: &HashMap<String, String>) -> Option<String> {
    if row.pointer("/status/value").and_then(Value::as_str) != Some("loaded") {
        return None;
    }
    if !agents_runner::is_chat_row(row) {
        return None;
    }
    let id = row.get("id").and_then(Value::as_str)?.trim();
    if id.is_empty() || model_kind::is_system_model(roles, id) {
        return None;
    }
    Some(id.to_owned())
}

fn is_eligible_library_chat_model(
    model: &model_library::Model,
    roles: &HashMap<String, String>,
) -> bool {
    model.location == Location::Local
        && model.size_bytes > 0
        && !model.held
        && model_library::slug(&model.type_name) == "language-models"
        && model_library::slug(&model.specialty) != "draft"
        && !model_kind::is_system_model(roles, candidate_id(model))
}

fn explicitly_disqualified_by_library(id: &str, library: &[model_library::Model]) -> bool {
    library.iter().any(|m| {
        let mid = candidate_id(m);
        mid.eq_ignore_ascii_case(id)
            && (m.held
                || model_library::slug(&m.type_name) != "language-models"
                || model_library::slug(&m.specialty) == "draft")
    })
}

/// Selects the smallest **currently loaded** local chat-generation model for `mode: "tiny"`.
/// Never selects unloaded, held, archive, routing, draft, embedding, or reranking models.
/// When no library sizes match, returns a model only if exactly one loaded chat model exists and
/// the library does not explicitly disqualify it as draft, routing, or held.
pub fn select_tiny_loaded_model(
    library: &[model_library::Model],
    roles: &HashMap<String, String>,
    live_rows: &[Value],
) -> Option<String> {
    let loaded: Vec<String> = live_rows
        .iter()
        .filter_map(|row| is_loaded_chat_row(row, roles))
        .collect();
    if loaded.is_empty() {
        return None;
    }
    let mut sized: Vec<(u64, String)> = library
        .iter()
        .filter(|m| is_eligible_library_chat_model(m, roles))
        .filter_map(|m| {
            let id = candidate_id(m);
            let matched = loaded
                .iter()
                .find(|l| l.as_str() == id)
                .or_else(|| loaded.iter().find(|l| l.eq_ignore_ascii_case(id)))?;
            Some((m.size_bytes, matched.clone()))
        })
        .collect();
    sized.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if let Some((_, id)) = sized.into_iter().next() {
        return Some(id);
    }
    // No size info available: succeed only when exactly one loaded chat model exists and it is
    // not explicitly disqualified by the library as held, draft, or non-language-models.
    match loaded.as_slice() {
        [only] if !explicitly_disqualified_by_library(only, library) => Some(only.clone()),
        _ => None,
    }
}

/// Selects the currently loaded active chat model for `mode: "novie"` (never swapping models).
pub fn select_novie_loaded_model(
    roles: &HashMap<String, String>,
    live_rows: &[Value],
    preferred: Option<&str>,
) -> Option<String> {
    let filtered: Vec<Value> = live_rows
        .iter()
        .filter(|row| is_loaded_chat_row(row, roles).is_some())
        .cloned()
        .collect();
    agents_runner::pick_model(&filtered, preferred)
}

/// Cached drawing entry stored inside `users/<id>/drawings/<key_sha256>.json`.
/// Note: filenames use SHA-256 hashes; `drawing.name` may echo subject words returned by the model.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedDrawing {
    pub version: u32,
    pub mode: DrawMode,
    pub model: String,
    pub drawing: Value,
    pub saved_at_ms: i64,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

#[cfg(unix)]
mod cache_io {
    use super::*;
    use rustix::fs::{
        mkdirat, open, openat, renameat, statat, unlinkat, AtFlags, Dir, Mode, OFlags,
    };
    use std::io::{Read, Write};
    use std::os::fd::OwnedFd;

    static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

    /// Opens `data_dir/users/<user_id>/drawings` without ever creating `users/<user_id>`.
    fn open_user_cache_dir(data_dir: &Path, user_id: &str, create: bool) -> Option<OwnedFd> {
        let user_dir = server_projects::store::user_dir(data_dir, user_id).ok()?;
        let leaf = user_dir.file_name()?.to_str()?;
        let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let data_fd = open(
            data_dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()?;
        let users_fd = openat(&data_fd, "users", dir_flags, Mode::empty()).ok()?;
        let user_fd = openat(&users_fd, leaf, dir_flags, Mode::empty()).ok()?;
        if create {
            match mkdirat(&user_fd, CACHE_DIR_NAME, Mode::from_bits_truncate(0o700)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(_) => return None,
            }
        }
        openat(&user_fd, CACHE_DIR_NAME, dir_flags, Mode::empty()).ok()
    }

    pub fn read_entry(
        data_dir: &Path,
        user_id: &str,
        key_hex: &str,
        expected_mode: DrawMode,
    ) -> Option<CachedDrawing> {
        let dir_fd = open_user_cache_dir(data_dir, user_id, false)?;
        let filename = format!("{key_hex}.json");
        let file_fd = openat(
            &dir_fd,
            filename.as_str(),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()?;
        let mut file = std::fs::File::from(file_fd);
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > (MAX_CACHE_ENTRY_BYTES as u64) {
            return None;
        }
        let mut buf = Vec::new();
        file.read_to_end(&mut buf).ok()?;
        if buf.len() > MAX_CACHE_ENTRY_BYTES {
            return None;
        }
        let entry: CachedDrawing = serde_json::from_slice(&buf).ok()?;
        if entry.version != CACHE_VERSION || entry.mode != expected_mode || entry.model.is_empty() {
            return None;
        }
        let encoded = serde_json::to_string(&entry.drawing).ok()?;
        let validated = validate_drawing(expected_mode, &encoded).ok()?;
        Some(CachedDrawing {
            drawing: validated,
            ..entry
        })
    }

    fn evict_oldest(dir_fd: &OwnedFd, max_entries: usize) {
        let Ok(iter_fd) = openat(
            dir_fd,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) else {
            return;
        };
        let Ok(mut dir) = Dir::read_from(iter_fd) else {
            return;
        };
        let now_secs = now_ms() / 1000;
        let mut files: Vec<(i64, String)> = Vec::new();
        while let Some(Ok(entry)) = dir.next() {
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if name == "." || name == ".." {
                continue;
            }
            let Ok(st) = statat(dir_fd, name, AtFlags::SYMLINK_NOFOLLOW) else {
                continue;
            };
            let is_reg = (st.st_mode & 0o170_000) == 0o100_000;
            if !is_reg {
                continue;
            }
            #[allow(clippy::useless_conversion)]
            let mtime = i64::from(st.st_mtime);
            if name.starts_with(".tmp.") {
                if now_secs.saturating_sub(mtime) > TMP_ORPHAN_AGE_SECS {
                    let _ = unlinkat(dir_fd, name, AtFlags::empty());
                }
                continue;
            }
            if !name.ends_with(".json") {
                continue;
            }
            files.push((mtime, name.to_owned()));
        }
        if files.len() <= max_entries {
            return;
        }
        files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let drop_count = files.len().saturating_sub(max_entries);
        for (_, name) in files.into_iter().take(drop_count) {
            let _ = unlinkat(dir_fd, name.as_str(), AtFlags::empty());
        }
    }

    pub fn write_entry(
        data_dir: &Path,
        user_id: &str,
        key_hex: &str,
        entry: &CachedDrawing,
        max_entries: usize,
    ) -> bool {
        let Ok(bytes) = serde_json::to_vec(entry) else {
            return false;
        };
        if bytes.len() > MAX_CACHE_ENTRY_BYTES {
            return false;
        }
        let Some(dir_fd) = open_user_cache_dir(data_dir, user_id, true) else {
            return false;
        };
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let tmp_name = format!(".tmp.{pid}.{seq}");
        let final_name = format!("{key_hex}.json");
        let Ok(tmp_fd) = openat(
            &dir_fd,
            tmp_name.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_bits_truncate(0o600),
        ) else {
            return false;
        };
        let mut tmp_file = std::fs::File::from(tmp_fd);
        if tmp_file.write_all(&bytes).is_err() || tmp_file.sync_all().is_err() {
            let _ = unlinkat(&dir_fd, tmp_name.as_str(), AtFlags::empty());
            return false;
        }
        drop(tmp_file);
        if renameat(&dir_fd, tmp_name.as_str(), &dir_fd, final_name.as_str()).is_err() {
            let _ = unlinkat(&dir_fd, tmp_name.as_str(), AtFlags::empty());
            return false;
        }
        evict_oldest(&dir_fd, max_entries);
        true
    }
}

#[cfg(not(unix))]
mod cache_io {
    use super::*;

    pub fn read_entry(
        _data_dir: &Path,
        _user_id: &str,
        _key_hex: &str,
        _expected_mode: DrawMode,
    ) -> Option<CachedDrawing> {
        None
    }

    pub fn write_entry(
        _data_dir: &Path,
        _user_id: &str,
        _key_hex: &str,
        _entry: &CachedDrawing,
        _max_entries: usize,
    ) -> bool {
        false
    }
}

/// Reads a validated cached drawing for `(user_id, mode, words)`.
pub fn cache_get(
    data_dir: &Path,
    user_id: &str,
    mode: DrawMode,
    words: &str,
) -> Option<CachedDrawing> {
    let key = cache_key_hex(mode, words);
    cache_io::read_entry(data_dir, user_id, &key, mode)
}

/// Writes a validated drawing atomically into `users/<id>/drawings/<key_sha256>.json`.
pub fn cache_put(
    data_dir: &Path,
    user_id: &str,
    mode: DrawMode,
    words: &str,
    model: &str,
    drawing: &Value,
) -> bool {
    let key = cache_key_hex(mode, words);
    let entry = CachedDrawing {
        version: CACHE_VERSION,
        mode,
        model: model.to_owned(),
        drawing: drawing.clone(),
        saved_at_ms: now_ms(),
    };
    cache_io::write_entry(data_dir, user_id, &key, &entry, MAX_CACHE_ENTRIES)
}

/// Returns the user's drawings cache directory path (`users/<id>/drawings`).
pub fn user_cache_dir(data_dir: &Path, user_id: &str) -> Option<PathBuf> {
    server_projects::store::user_dir(data_dir, user_id)
        .ok()
        .map(|d| d.join(CACHE_DIR_NAME))
}

/// Single-slot concurrency limiter so drawings never compete for GPU capacity.
pub fn concurrency_semaphore() -> &'static Semaphore {
    static SEM: OnceLock<Semaphore> = OnceLock::new();
    SEM.get_or_init(|| Semaphore::new(MAX_CONCURRENT_DRAWINGS))
}

/// Outcome shared among concurrent duplicate requests coalesced via `tokio::sync::watch`.
pub type SharedOutcome = Result<GeneratedDrawing, FailReason>;

fn inflight_map() -> &'static Mutex<HashMap<String, watch::Receiver<Option<SharedOutcome>>>> {
    static MAP: OnceLock<Mutex<HashMap<String, watch::Receiver<Option<SharedOutcome>>>>> =
        OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

pub struct InflightGuard {
    key: String,
    tx: Option<watch::Sender<Option<SharedOutcome>>>,
}

impl InflightGuard {
    pub fn finish(&mut self, outcome: SharedOutcome) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Some(outcome));
        }
    }
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = inflight_map().lock() {
            map.remove(&self.key);
        }
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Some(Err(FailReason::Error)));
        }
    }
}

pub enum InflightClaim {
    Leader(InflightGuard),
    Follower(watch::Receiver<Option<SharedOutcome>>),
}

/// Claims leadership for `(user_id, key_hex)` using a `watch` channel inserted under the lock
/// so waiting followers have zero lost wake-ups and receive the exact outcome without disk reads.
pub fn claim_inflight(user_id: &str, key_hex: &str) -> InflightClaim {
    let composite = format!("{}:{key_hex}", sha256_hex(user_id.as_bytes()));
    let Ok(mut map) = inflight_map().lock() else {
        let (tx, _rx) = watch::channel(None);
        return InflightClaim::Leader(InflightGuard {
            key: composite,
            tx: Some(tx),
        });
    };
    if let Some(rx) = map.get(&composite) {
        return InflightClaim::Follower(rx.clone());
    }
    let (tx, rx) = watch::channel(None);
    map.insert(composite.clone(), rx);
    InflightClaim::Leader(InflightGuard {
        key: composite,
        tx: Some(tx),
    })
}

/// Builds the `/v1/chat/completions?autoload=false` JSON request body for `mode`.
pub fn build_completion_body(mode: DrawMode, model: &str, words: &str) -> Value {
    let (prompt, schema_name, schema) = match mode {
        DrawMode::Tiny => (small_prompt(words), "drawing", blocks_schema()),
        DrawMode::Novie => (
            novie_outline_prompt(words),
            "outline_drawing",
            outline_schema(),
        ),
    };
    json!({
        "model": model,
        "messages": [
            { "role": "user", "content": prompt }
        ],
        "stream": false,
        "max_tokens": mode.max_tokens(),
        "cache_prompt": false,
        "chat_template_kwargs": { "enable_thinking": false },
        "response_format": {
            "type": "json_schema",
            "json_schema": {
                "name": schema_name,
                "strict": true,
                "schema": schema
            }
        }
    })
}

/// Result of a drawing generation attempt.
#[derive(Debug, Clone)]
pub struct GeneratedDrawing {
    pub model: String,
    pub drawing: Value,
}

/// Engine dependencies bundled for [`generate_drawing`].
pub struct DrawEngine<'a> {
    pub router: &'a Router,
    pub library: &'a model_library::Handle,
    pub preferred_novie_model: Option<&'a str>,
    pub lane_headers: &'a [(HeaderName, HeaderValue)],
    pub agents: Option<&'a Arc<agents_runner::Service>>,
}

/// Runs model discovery, non-evicting completion (`?autoload=false`, gate `Lane::Background`
/// headers), and strict validation inside one shared `deadline`, stepping aside immediately with
/// [`FailReason::Busy`] if another user chat becomes active.
pub async fn generate_drawing(
    engine: &DrawEngine<'_>,
    mode: DrawMode,
    words: &str,
    deadline: tokio::time::Instant,
) -> Result<GeneratedDrawing, FailReason> {
    let remaining = || deadline.saturating_duration_since(tokio::time::Instant::now());
    let total = remaining();
    if total.is_zero() {
        return Err(FailReason::Timeout);
    }

    let work = async {
        if engine
            .agents
            .is_some_and(|svc| svc.other_interactive_active())
        {
            return Err(FailReason::Busy);
        }
        let roles = model_kind::roles_beside(engine.library.src.presets.as_deref());
        let models_timeout = remaining();
        if models_timeout.is_zero() {
            return Err(FailReason::Timeout);
        }
        let reply = engine
            .router
            .get("/models", None, models_timeout)
            .await
            .map_err(|_| FailReason::NoModel)?;
        if !reply.ok {
            return Err(FailReason::NoModel);
        }
        let Some(rows) = router::rows(&reply.body) else {
            return Err(FailReason::NoModel);
        };

        let model = match mode {
            DrawMode::Tiny => {
                let lib_models =
                    if engine.library.src.local.is_some() || engine.library.src.archive.is_some() {
                        let h = engine.library.clone();
                        tokio::task::spawn_blocking(move || h.lib.get(&h.src).0.models.clone())
                            .await
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                select_tiny_loaded_model(&lib_models, &roles, rows)
            }
            DrawMode::Novie => {
                select_novie_loaded_model(&roles, rows, engine.preferred_novie_model)
            }
        }
        .ok_or(FailReason::NoModel)?;

        let call_timeout = remaining();
        if call_timeout.is_zero() {
            return Err(FailReason::Timeout);
        }
        let payload = build_completion_body(mode, &model, words);
        let raw_reply = engine
            .router
            .send_raw(
                reqwest::Method::POST,
                COMPLETION_PATH,
                Some(&payload),
                None,
                engine.lane_headers,
                call_timeout,
            )
            .await
            .map_err(|_| {
                if remaining().is_zero() {
                    FailReason::Timeout
                } else {
                    FailReason::Error
                }
            })?;
        if !raw_reply.ok {
            return Err(match raw_reply.status {
                503 => FailReason::NoModel,
                _ => FailReason::Error,
            });
        }
        let bytes = raw_reply.bytes.ok_or(FailReason::BadAnswer)?;
        if bytes.len() > MAX_UPSTREAM_BYTES {
            return Err(FailReason::BadAnswer);
        }
        let resp: Value = serde_json::from_slice(&bytes).map_err(|_| FailReason::BadAnswer)?;
        let actual_model = resp
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(model.as_str())
            .to_owned();
        let content = resp
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .ok_or(FailReason::Empty)?;
        if content.trim().is_empty() {
            return Err(FailReason::Empty);
        }
        let drawing = validate_drawing(mode, content).map_err(|_| FailReason::BadAnswer)?;
        Ok(GeneratedDrawing {
            model: actual_model,
            drawing,
        })
    };

    let chat_arrives = async {
        match engine.agents {
            Some(svc) => {
                while !svc.other_interactive_active() {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
            }
            None => std::future::pending::<()>().await,
        }
    };

    tokio::select! {
        res = tokio::time::timeout(total, work) => res.unwrap_or(Err(FailReason::Timeout)),
        () = chat_arrives => Err(FailReason::Busy),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn synthetic_model(
        name: &str,
        size_bytes: u64,
        type_name: &str,
        specialty: &str,
        location: Location,
    ) -> model_library::Model {
        model_library::Model {
            name: name.to_owned(),
            path: name.to_owned(),
            folder: name.to_owned(),
            size_bytes,
            quant: None,
            location,
            held: false,
            on_archive: false,
            ini_section: Some(name.to_owned()),
            files: 1,
            modified_ms: 0,
            type_name: type_name.to_owned(),
            specialty: specialty.to_owned(),
        }
    }

    fn loaded_row(id: &str, args: &[&str]) -> Value {
        json!({
            "id": id,
            "status": { "value": "loaded", "args": args }
        })
    }

    fn unloaded_row(id: &str) -> Value {
        json!({
            "id": id,
            "status": { "value": "unloaded", "args": [] }
        })
    }

    #[test]
    fn switch_parses_strictly_without_echoing_bad_value() {
        assert!(!parse_switch(None).unwrap());
        assert!(!parse_switch(Some("")).unwrap());
        assert!(!parse_switch(Some("  ")).unwrap());
        assert!(!parse_switch(Some("0")).unwrap());
        assert!(parse_switch(Some("1")).unwrap());
        assert!(parse_switch(Some(" 1 ")).unwrap());
        for bad in ["secret-value", "true", "yes", "on", "2", "-1"] {
            let err = parse_switch(Some(bad)).unwrap_err();
            assert!(!err.contains(bad), "error echoed value: {err}");
        }
    }

    #[test]
    fn hand_built_examples_and_strict_boat_minimum() {
        let rocket = r#"{"name":"A toy rocket","turn":"spin","parts":[{"s":"tube","from":[0,-5,0],"to":[0,3,0],"r":[2.6,2.3]},{"s":"tube","from":[0,3,0],"to":[0,8,0],"r":[2.3,0],"tone":"mid"},{"s":"ring","at":[0,1.4,2.3],"r":[1,0.3],"face":"front"},{"s":"ball","at":[0,1.4,2],"size":[0.8,0.8,0.6],"tone":"dark"},{"s":"tube","from":[0,-5,0],"to":[0,-6.4,0],"r":[1.3,1.9],"tone":"dark"},{"s":"box","at":[3.6,-4.6,0],"size":[2.6,3.2,0.5],"lean":-28},{"s":"box","at":[-3.6,-4.6,0],"size":[2.6,3.2,0.5],"lean":28},{"s":"box","at":[0,-4.6,3.2],"size":[0.5,3.2,2.2]}]}"#;
        let robot = r#"{"name":"A small robot","turn":"sway","parts":[{"s":"box","at":[0,-1,0],"size":[5.4,5.4,3.6]},{"s":"box","at":[0,4.4,0],"size":[6.4,4.2,4]},{"s":"ball","at":[-1.5,4.6,2],"size":[0.85,0.85,0.5],"tone":"glow"},{"s":"ball","at":[1.5,4.6,2],"size":[0.85,0.85,0.5],"tone":"glow"},{"s":"tube","from":[0,6.5,0],"to":[0,8.2,0],"r":[0.18,0.18]},{"s":"ball","at":[0,8.6,0],"size":[0.6,0.6,0.6],"tone":"glow"},{"s":"tube","from":[-3.2,0.6,0],"to":[-5,-2.6,1.2],"r":[0.75,0.7],"tone":"mid"},{"s":"tube","from":[3.2,0.6,0],"to":[5.4,3.4,1],"r":[0.75,0.7],"tone":"mid"},{"s":"tube","from":[-1.4,-3.7,0],"to":[-1.4,-6.6,0],"r":[0.9,1.1],"tone":"mid"},{"s":"tube","from":[1.4,-3.7,0],"to":[1.4,-6.6,0],"r":[0.9,1.1],"tone":"mid"}]}"#;
        let raw_boat_02 = r#"{"name":"A sailing boat","turn":"sway","parts":[{"s":"ball","at":[0,-3.6,0],"size":[7,3.4,2.6],"half":"down"},{"s":"tube","from":[0,-4,0],"to":[0,7,0],"r":[0.25,0.18]},{"s":"tube","from":[2.7,-2,0],"to":[0.4,6.4,0],"r":[2.2,0.1]},{"s":"tube","from":[-2,-2,0],"to":[-0.4,4.6,0],"r":[1.6,0.1],"tone":"mid"},{"s":"box","at":[0.8,7.2,0],"size":[1.6,0.8,0.2],"tone":"dark"}]}"#;
        let strict_boat_03 = r#"{"name":"A sailing boat","turn":"sway","parts":[{"s":"ball","at":[0,-3.6,0],"size":[7,3.4,2.6],"half":"down"},{"s":"tube","from":[0,-4,0],"to":[0,7,0],"r":[0.25,0.18]},{"s":"tube","from":[2.7,-2,0],"to":[0.4,6.4,0],"r":[2.2,0.1]},{"s":"tube","from":[-2,-2,0],"to":[-0.4,4.6,0],"r":[1.6,0.1],"tone":"mid"},{"s":"box","at":[0.8,7.2,0],"size":[1.6,0.8,0.3],"tone":"dark"}]}"#;

        for (label, sample) in [
            ("teapot", TEAPOT_EXAMPLE_JSON),
            ("rocket", rocket),
            ("robot", robot),
            ("boat-0.3", strict_boat_03),
        ] {
            assert!(validate_blocks_drawing(sample).is_ok(), "{label}");
            let fenced = format!("```json\n{sample}\n```");
            assert!(validate_blocks_drawing(&fenced).is_ok(), "{label} fenced");
        }
        assert_eq!(validate_blocks_drawing(raw_boat_02), Err("bad-size"));
    }

    #[test]
    fn rejects_over_260_malformed_and_fuzzed_block_drawings() {
        let mut cases: Vec<String> = vec![
            "".into(),
            "   ".into(),
            "null".into(),
            "[]".into(),
            "\"hello\"".into(),
            "123".into(),
            "Here is your drawing: {\"name\":\"x\",\"turn\":\"sway\",\"parts\":[]}".into(),
            "{not json}".into(),
            r#"{"name":"","turn":"sway","parts":[{"s":"ball","at":[0,0,0],"size":[1,1,1]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            format!(r#"{{"name":"{}","turn":"sway","parts":[{{"s":"ball","at":[0,0,0],"size":[1,1,1]}},{{"s":"ball","at":[1,0,0],"size":[1,1,1]}}]}}"#, "a".repeat(61)),
            r#"{"name":"x","turn":"bounce","parts":[{"s":"ball","at":[0,0,0],"size":[1,1,1]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","extra":true,"parts":[{"s":"ball","at":[0,0,0],"size":[1,1,1]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ball","at":[0,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"pyramid","at":[0,0,0],"size":[1,1,1]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ball","at":[0,0,0],"size":[1,1,1],"extra":1},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ball","at":[0,0,0],"size":[1,1,1],"tone":"neon"},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ball","at":[0,0,0],"size":[1,1,1],"half":"left"},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ball","at":[NaN,0,0],"size":[1,1,1]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ball","at":[Infinity,0,0],"size":[1,1,1]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ball","at":[-Infinity,0,0],"size":[1,1,1]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ball","at":[0,0,0],"size":[0.2,1,1]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ball","at":[0,0,0],"size":[10.1,1,1]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ball","at":[11,0,0],"size":[1,1,1]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"box","at":[0,0,0],"size":[20.5,1,1]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"box","at":[0,0,0],"size":[1,1,1],"lean":91},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"tube","from":[0,0,0],"to":[0,0,0.05],"r":[1,1]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"tube","from":[0,0,0],"to":[0,5,0],"r":[0,0]},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ring","at":[0,0,0],"r":[0.2,0.2],"face":"front"},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ring","at":[0,0,0],"r":[2,0.1],"face":"front"},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
            r#"{"name":"x","turn":"sway","parts":[{"s":"ring","at":[0,0,0],"r":[2,0.5],"face":"diagonal"},{"s":"ball","at":[1,0,0],"size":[1,1,1]}]}"#.into(),
        ];

        let fifteen = (0..15)
            .map(|i| format!(r#"{{"s":"ball","at":[{},0,0],"size":[1,1,1]}}"#, i - 7))
            .collect::<Vec<_>>()
            .join(",");
        cases.push(format!(
            r#"{{"name":"too many","turn":"sway","parts":[{fifteen}]}}"#
        ));

        for i in 0..60 {
            let bad_coord = 10.5 + (i as f64);
            cases.push(format!(
                r#"{{"name":"f{i}","turn":"sway","parts":[{{"s":"ball","at":[{bad_coord},0,0],"size":[1,1,1]}},{{"s":"ball","at":[0,0,0],"size":[1,1,1]}}]}}"#
            ));
            cases.push(format!(
                r#"{{"name":"g{i}","turn":"spin","parts":[{{"s":"box","at":[0,0,0],"size":[1,{},1],"lean":{}}},{{"s":"ball","at":[0,0,0],"size":[1,1,1]}}]}}"#,
                if i % 2 == 0 { 0.0 } else { 21.0 + i as f64 },
                91 + i
            ));
            cases.push(format!(
                r#"{{"name":"h{i}","turn":"sway","parts":[{{"s":"tube","from":[0,0,0],"to":[0,2,0],"r":[{},1]}},{{"s":"ball","at":[0,0,0],"size":[1,1,1]}}]}}"#,
                -0.1 - (i as f64) * 0.1
            ));
            cases.push(format!(
                r#"{{"name":"k{i}","turn":"sway","parts":[{{"s":"ring","at":[0,0,0],"r":[2,0.5],"face":"bad{i}"}},{{"s":"ball","at":[0,0,0],"size":[1,1,1]}}]}}"#
            ));
        }

        assert!(cases.len() >= 260);
        for (idx, c) in cases.iter().enumerate() {
            assert!(
                validate_blocks_drawing(c).is_err(),
                "case {idx} unexpectedly accepted: {c}"
            );
        }
    }

    #[test]
    fn outline_validator_and_schema_enforce_y_bounds_and_open_strokes() {
        let raw = r#"{"name":"A quiet fox","parts":[{"p":[[-20,20],[0,-20],[20,20]],"curve":true,"close":true,"fill":0.8,"solid":true,"a":0.9},{"o":[0,-30,10,8],"fill":0.5,"solid":true}]}"#;
        let out = validate_outline_drawing(raw).unwrap();
        let parts = out["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        for part in parts {
            assert_eq!(part["close"], json!(false));
            assert_eq!(part["fill"], json!(0));
            assert_eq!(part["solid"], json!(false));
            assert!(part.get("o").is_none());
        }
        let p0 = parts[0]["p"].as_array().unwrap();
        assert_eq!(p0.len(), 4);
        assert_eq!(p0.first(), p0.last());
        let p1 = parts[1]["p"].as_array().unwrap();
        assert_eq!(p1.len(), ELLIPSE_SEGMENTS + 1);
        assert_eq!(p1.first(), p1.last());

        // y = 120 rejected by validator and bounded to ±90 in schema.
        assert_eq!(
            validate_outline_drawing(
                r#"{"name":"Tall","parts":[{"p":[[0,0],[0,120]]},{"p":[[1,1],[2,2]]}]}"#
            ),
            Err("point-y-oob")
        );
        let schema = outline_schema();
        let pt_schema = &schema["properties"]["parts"]["items"]["properties"]["p"]["items"];
        assert_eq!(pt_schema["prefixItems"][0]["minimum"], json!(-150));
        assert_eq!(pt_schema["prefixItems"][0]["maximum"], json!(150));
        assert_eq!(pt_schema["prefixItems"][1]["minimum"], json!(-90));
        assert_eq!(pt_schema["prefixItems"][1]["maximum"], json!(90));
        assert!(pt_schema.get("items").is_none());
        assert!(pt_schema.get("minItems").is_none());
        assert!(pt_schema.get("maxItems").is_none());

        assert!(validate_outline_drawing(r#"{"name":"One","parts":[{"o":[0,0,5,5]}]}"#).is_err());
        assert!(validate_outline_drawing(
            r#"{"name":"Bad","parts":[{"p":[[-151,0],[0,0]]},{"o":[0,0,5,5]}]}"#
        )
        .is_err());
        assert!(validate_outline_drawing(
            r#"{"name":"Zero","parts":[{"o":[0,0,0,5]},{"o":[0,0,5,5]}]}"#
        )
        .is_err());
    }

    #[test]
    fn loaded_model_selection_uses_slug_and_never_picks_disqualified_fallback() {
        let roles = model_kind::roles_of(r#"{"routing-test":"system-routing"}"#);
        let library = vec![
            synthetic_model("routing-test", 100, "Routing", "General", Location::Local),
            synthetic_model(
                "draft-test",
                200,
                "Language Models",
                "draft",
                Location::Local,
            ),
            synthetic_model("embed-test", 300, "Embeddings", "General", Location::Local),
            synthetic_model("image-test", 400, "Image", "General", Location::Local),
            synthetic_model(
                "archive-tiny",
                500,
                "Language Models",
                "General",
                Location::Archive,
            ),
            synthetic_model(
                "tiny-loaded-1b",
                1_000,
                "language models",
                "general",
                Location::Local,
            ),
            synthetic_model(
                "tiny-unloaded",
                600,
                "Language models",
                "General",
                Location::Local,
            ),
            synthetic_model(
                "big-loaded-8b",
                8_000,
                "Language models",
                "General",
                Location::Local,
            ),
        ];
        let rows = vec![
            loaded_row("routing-test", &[]),
            loaded_row("draft-test", &[]),
            loaded_row("embed-live", &["--embedding"]),
            loaded_row("rerank-live", &["--reranking"]),
            unloaded_row("tiny-unloaded"),
            loaded_row("big-loaded-8b", &[]),
            loaded_row("tiny-loaded-1b", &[]),
        ];

        assert_eq!(
            select_tiny_loaded_model(&library, &roles, &rows).as_deref(),
            Some("tiny-loaded-1b")
        );
        assert_eq!(
            select_tiny_loaded_model(&library, &roles, &[unloaded_row("tiny-unloaded")]),
            None
        );
        assert_eq!(
            select_novie_loaded_model(&roles, &rows, Some("big-loaded-8b")).as_deref(),
            Some("big-loaded-8b")
        );
        assert_eq!(select_tiny_loaded_model(&[], &roles, &rows), None);
        assert_eq!(
            select_tiny_loaded_model(&[], &roles, &[loaded_row("only-chat", &[])]).as_deref(),
            Some("only-chat")
        );
        // Single loaded row explicitly identified as Draft or Routing in library MUST be refused.
        assert_eq!(
            select_tiny_loaded_model(&library, &roles, &[loaded_row("draft-test", &[])]),
            None
        );
        assert_eq!(
            select_tiny_loaded_model(&library, &roles, &[loaded_row("routing-test", &[])]),
            None
        );
    }

    #[test]
    fn diary_provenance_covers_projects_headers_and_fails_closed() {
        let clean = Provenance {
            user_id: "u-test",
            ..Default::default()
        };
        assert!(!is_diary_provenance(&clean));
        assert!(is_diary_provenance(&Provenance {
            is_diary: true,
            ..clean.clone()
        }));
        assert!(is_diary_provenance(&Provenance {
            diary_journal: true,
            ..clean.clone()
        }));
        assert!(is_diary_provenance(&Provenance {
            header_space_invalid_utf8: true,
            ..clean.clone()
        }));
        for pid in [
            "diary",
            "diary-main",
            "journal",
            "cowork-diary-extras",
            "cowork-diary-1",
            "cowork-chat-context-diary-1",
            "cowork-chat-context-diary_1",
        ] {
            assert!(
                is_diary_provenance(&Provenance {
                    project_id: Some(pid),
                    ..clean.clone()
                }),
                "project {pid:?}"
            );
        }
        assert!(is_diary_provenance(&Provenance {
            chat_id: Some("c-1"),
            ..clean.clone()
        }));
        assert!(is_diary_provenance(&Provenance {
            project_id: Some("p-1"),
            ..clean.clone()
        }));
        let multi = vec!["free".to_owned(), "\u{200B}Diary".to_owned()];
        assert!(is_diary_provenance(&Provenance {
            header_spaces: &multi,
            ..clean.clone()
        }));
    }

    #[test]
    fn cache_lives_in_user_dir_never_creates_user_dir_and_evicts() {
        let dir = tempfile::tempdir().unwrap();
        let uid = "00000000-0000-4000-8000-0000000000a1";
        let drawing = validate_blocks_drawing(TEAPOT_EXAMPLE_JSON).unwrap();

        assert!(!cache_put(
            dir.path(),
            uid,
            DrawMode::Tiny,
            "a teapot",
            "tiny-test-1b",
            &drawing
        ));
        assert!(!dir.path().join("users").join(uid).exists());

        let user_dir = server_projects::store::user_dir(dir.path(), uid).unwrap();
        std::fs::create_dir_all(&user_dir).unwrap();
        assert!(cache_put(
            dir.path(),
            uid,
            DrawMode::Tiny,
            "  A   Teapot ",
            "tiny-test-1b",
            &drawing
        ));
        let hit = cache_get(dir.path(), uid, DrawMode::Tiny, "a teapot").unwrap();
        assert_eq!(hit.model, "tiny-test-1b");
        assert!(user_cache_dir(dir.path(), uid).unwrap().exists());

        #[cfg(unix)]
        {
            for i in 0..5 {
                let entry = CachedDrawing {
                    version: CACHE_VERSION,
                    mode: DrawMode::Tiny,
                    model: "tiny-test-1b".to_owned(),
                    drawing: drawing.clone(),
                    saved_at_ms: i,
                };
                let key = cache_key_hex(DrawMode::Tiny, &format!("item-{i}"));
                assert!(cache_io::write_entry(dir.path(), uid, &key, &entry, 3));
                std::thread::sleep(Duration::from_millis(1100));
            }
            let remaining = std::fs::read_dir(user_cache_dir(dir.path(), uid).unwrap())
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
                .count();
            assert_eq!(remaining, 3);
        }
    }

    #[test]
    fn small_prompt_and_schema_match_spec() {
        let prompt = small_prompt("a snail");
        assert!(prompt.contains("Build this thing from 4 to 14 simple blocks."));
        assert!(prompt.contains(TEAPOT_EXAMPLE_JSON));
        assert!(prompt.contains("\"a snail\""));
        let clamped_prompt = small_prompt(&"x".repeat(200));
        assert!(clamped_prompt.contains(&format!("\"{}\"", "x".repeat(120))));
        assert!(!clamped_prompt.contains(&"x".repeat(121)));

        let k1 = cache_key_hex(DrawMode::Tiny, &"a".repeat(120));
        let k2 = cache_key_hex(DrawMode::Tiny, &"a".repeat(180));
        assert_eq!(k1, k2);

        let schema = blocks_schema();
        assert_eq!(schema["additionalProperties"], json!(false));
        assert_eq!(schema["properties"]["parts"]["minItems"], json!(2));
        assert_eq!(schema["properties"]["parts"]["maxItems"], json!(14));
        assert_eq!(
            schema["properties"]["parts"]["items"]["anyOf"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
    }
}
