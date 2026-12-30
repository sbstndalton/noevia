//! Part 7 server side ("She draws anything"): turns short words into a validated block or
//! outline-only dot drawing using the server's own smallest local chat model, cached per user.
//!
//! Guarantees:
//! - Opt-in switch [`SWITCH`] defaults OFF (unset/`""`/`"0"` = off, `"1"` = on, else refuse boot).
//! - Diary provenance refusal happens BEFORE any cache lookup or model call, purely by WHERE the
//!   request comes from (`isDiary`, `spaceId`, `x-noevia-space`, `referer`, `chatId` metadata),
//!   never by regex on the user's words.
//! - Model names come strictly from the server's own model library and/or local `/v1/models`; no
//!   model name is hardcoded anywhere.
//! - All upstream calls go through [`crate::egress::Client::this_network`] (local network only,
//!   no redirects, no proxy) with a strict deadline.
//! - Strict server-side validation rejects partial, malformed, non-finite, or out-of-range answers
//!   (never returns a half drawing, never caches bad/late/Diary results).
//! - `mode: "novie"` enforces outline-only drawings (`fill: 0`, `solid: false`) with no shading or
//!   solid fills.
//! - Raw user words are never written to logs or cache payloads (cache filenames use SHA-256).

use crate::model_kind;
use crate::model_library::{self, Location};
use policy_leaves::diary_scope::{
    is_diary_chat_id, is_diary_or_journal_marker, is_diary_space, normalise,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Strict opt-in env flag (`"1"` = on, unset/`""`/`"0"` = off; anything else refuses startup).
pub const SWITCH: &str = "NOEVIA_DRAW_BLOCKS";
/// Exact public HTTP route path.
pub const PATH: &str = "/api/draw/blocks";
/// Maximum request body size (16 KiB).
pub const MAX_BODY_BYTES: usize = 16 * 1024;
/// Per-user rate limit: 12 requests per minute.
pub const RATE_LIMIT: u64 = 12;
pub const RATE_WINDOW_MS: i64 = 60_000;
/// Prompt length clamps (matching `noevia-draw.js`).
pub const MAX_WORDS_TINY: usize = 120;
pub const MAX_WORDS_NOVIE: usize = 200;
/// Default strict deadline for one upstream inference call.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(8);
/// Per-user cache limits.
pub const MAX_CACHE_ENTRIES: usize = 256;
pub const MAX_CACHE_ENTRY_BYTES: usize = 32 * 1024;
/// Upper bound for upstream HTTP response body reading (128 KiB).
const MAX_UPSTREAM_BYTES: usize = 128 * 1024;
/// Maximum number of generation tokens requested from the local model.
const MAX_TOKENS: u32 = 768;
/// Maximum drawing title length in Unicode scalar values.
const MAX_NAME_CHARS: usize = 60;
/// Allowed block part counts.
const MIN_BLOCK_PARTS: usize = 2;
const MAX_BLOCK_PARTS: usize = 14;
/// Allowed outline part counts.
const MIN_OUTLINE_PARTS: usize = 2;
const MAX_OUTLINE_PARTS: usize = 48;
/// Allowed points per polyline in outline mode.
const MIN_OUTLINE_POINTS: usize = 2;
const MAX_OUTLINE_POINTS: usize = 80;
/// Cache subdirectory name under `UI_DATA_DIR`.
const CACHE_ROOT_DIR: &str = "drawings";
const CACHE_VERSION: u32 = 1;

/// Exact teapot example from `noevia-draw.js` `BLOCKS['A teapot']`, used in [`small_prompt`].
const TEAPOT_EXAMPLE_JSON: &str = r#"{"name":"A teapot","turn":"sway","parts":[{"s":"ball","at":[0,0,0],"size":[5,4,5]},{"s":"tube","from":[4,-0.6,0],"to":[8,2.8,0],"r":[1.4,0.7]},{"s":"ring","at":[-5.4,0.4,0],"r":[2.3,0.45],"face":"front","tone":"mid"},{"s":"ball","at":[0,3.7,0],"size":[2.4,0.7,2.4],"tone":"mid"},{"s":"ball","at":[0,4.8,0],"size":[0.7,0.7,0.7]},{"s":"tube","from":[0,-4.2,0],"to":[0,-3.4,0],"r":[3,3.2],"tone":"dark"}]}"#;

/// Parse [`SWITCH`] strictly: unset/`""`/`"0"` = false, `"1"` = true, anything else errors.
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
}

/// Structured fail-open refusal reasons returned inside HTTP 200 `{ ok: false, reason, drawing: null }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailReason {
    Diary,
    NoModel,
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
            FailReason::Timeout => "timeout",
            FailReason::BadAnswer => "bad-answer",
            FailReason::Empty => "empty",
            FailReason::Error => "error",
        }
    }
}

/// Provenance inputs checked before any cache lookup or model call.
#[derive(Debug, Clone, Default)]
pub struct Provenance<'a> {
    pub is_diary: bool,
    pub diary_journal: bool,
    pub space_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub header_space: Option<&'a str>,
    pub referer: Option<&'a str>,
    pub chat_id: Option<&'a str>,
    pub data_dir: Option<&'a Path>,
    pub user_id: &'a str,
}

/// Returns true if a space identifier denotes Diary or the journal space.
/// Uses `policy_leaves::diary_scope` so Unicode whitespace, invisible characters,
/// full-width ASCII, and dotted-I folding all fail closed.
pub fn is_diary_or_exact_journal_space(raw: &str) -> bool {
    is_diary_space(raw) || normalise(raw) == "journal"
}

/// Returns true if a project identifier denotes a Diary or journal project
/// (`diary*`, `journal*`, `cowork-diary*`).
pub fn is_diary_project_id(raw: &str) -> bool {
    is_diary_or_journal_marker(raw) || normalise(raw).starts_with("cowork-diary")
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
    if obj.get("isDiary").as_bool() == Some(true) || obj.get("diary").as_bool() == Some(true) {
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
    false
}

/// Inspects the user's workspace chat lists (`free-chats.json`, `projects.json` as
/// `{"projects":[...]}`), sticky Diary mark, and transcript/archive Diary tool history via
/// [`crate::chat_graph::used_diary`]. Fails closed (returns `true`) on corrupt or unreadable
/// chat/project files.
pub fn chat_metadata_is_diary(data_dir: &Path, user_id: &str, chat_id: &str) -> bool {
    if is_diary_chat_id(chat_id) || is_diary_space(chat_id) {
        return true;
    }
    let Ok(user_dir) = server_projects::store::user_dir(data_dir, user_id) else {
        return true;
    };
    // Catches sticky Diary marks AND Diary tool calls in stored transcripts/archives;
    // fails closed on unreadable or non-intact transcripts.
    if crate::chat_graph::used_diary(data_dir, user_id, chat_id) {
        return true;
    }
    match server_projects::store::read_json(&user_dir.join("free-chats.json")) {
        Ok(None) => {}
        Err(_) => return true,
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
    match server_projects::store::read_json(&user_dir.join("projects.json")) {
        Ok(None) => {}
        Err(_) => return true,
        Ok(Some(projects)) => {
            let js_json::JValue::Arr(list) = projects.get("projects") else {
                return true;
            };
            for proj in list {
                let proj_is_diary = proj
                    .get("id")
                    .as_str()
                    .is_some_and(is_diary_project_id)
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
        }
    }
    false
}

/// Returns `true` when the request originates from the Diary and must be refused with ZERO model
/// call and ZERO cache access. Never inspects `words`.
pub fn is_diary_provenance(prov: &Provenance<'_>) -> bool {
    if prov.is_diary || prov.diary_journal {
        return true;
    }
    if prov
        .space_id
        .is_some_and(is_diary_or_exact_journal_space)
    {
        return true;
    }
    if prov.project_id.is_some_and(is_diary_project_id) {
        return true;
    }
    if prov
        .header_space
        .is_some_and(is_diary_or_exact_journal_space)
    {
        return true;
    }
    if prov.referer.is_some_and(referer_is_diary) {
        return true;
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

/// Normalize cache key words: trim, collapse internal ASCII whitespace to single spaces, lowercase.
pub fn normalize_words(words: &str) -> String {
    let mut out = String::with_capacity(words.len());
    let mut pending_space = false;
    for ch in words.trim().chars() {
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
    let norm = normalize_words(words);
    let material = format!("{}\0{norm}", mode.as_str());
    sha256_hex(material.as_bytes())
}

/// Exact `SCHEMA` from `noevia-draw.js` for constrained JSON-schema decoding.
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

/// Outline-only prompt for `mode: "novie"`, honoring rough lines in the dust (no shading, no solid fills).
pub fn novie_outline_prompt(words: &str) -> String {
    let clamped: String = words.chars().take(MAX_WORDS_NOVIE).collect();
    let quoted = serde_json::to_string(&clamped).unwrap_or_else(|_| "\"\"".to_owned());
    format!(
        "You are drawing rough outlines in the dust for a display made of 1600 small dots. Keep it quiet and honest: outlines only, NO shading and NO solid fills.\n\
\n\
Answer with JSON only:\n\
{{\"name\":\"what it is, 2 to 6 words\",\"parts\":[{{\"p\":[[x,y],...],\"curve\":true,\"close\":true,\"fill\":0,\"solid\":false,\"a\":1,\"move\":\"sway\",\"at\":[x,y]}},{{\"o\":[cx,cy,rx,ry],\"fill\":0,\"solid\":false}}]}}\n\
\n\
- x runs from -150 to 150, y from -90 to 90, y grows DOWNWARDS.\n\
- 2 to 48 parts, 2 to 80 points each. Outline first, then a few spare inner lines.\n\
- \"o\" instead of \"p\" is an ellipse: [cx, cy, rx, ry].\n\
- Always set \"fill\": 0 and \"solid\": false. Rough lines in the dust, never finished or shaded art.\n\
- Optional: \"curve\" (bool), \"close\" (bool), \"a\" (0.25 to 1), \"move\" (\"sway\", \"bob\", or \"spin\"), \"at\" ([x, y]).\n\
- No letters, no words, no frame.\n\
\n\
Subject: {quoted}"
    )
}

/// Extracts a JSON object from model output, rejecting stray prose or non-objects.
/// Accepts either a raw JSON object or a single clean markdown code fence containing one.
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
        let rest = rest.strip_prefix('\n').or_else(|| rest.strip_prefix("\r\n"))?;
        let inner = rest.strip_suffix("```")?.trim();
        inner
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
                let at = parse_vec3(obj.get("at").ok_or("missing-at")?, -10.0, 10.0)
                    .ok_or("bad-at")?;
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
                let at = parse_vec3(obj.get("at").ok_or("missing-at")?, -10.0, 10.0)
                    .ok_or("bad-at")?;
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
                let to = parse_vec3(obj.get("to").ok_or("missing-to")?, -10.0, 10.0)
                    .ok_or("bad-to")?;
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
                if r[0] <= 0.0 && r[1] <= 0.0 {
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
                let at = parse_vec3(obj.get("at").ok_or("missing-at")?, -10.0, 10.0)
                    .ok_or("bad-at")?;
                let r = parse_vec2(obj.get("r").ok_or("missing-r")?, 0.0, 10.0).ok_or("bad-r")?;
                if r[0] < 0.3 || r[1] < 0.12 {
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

/// Strictly validates a `mode: "novie"` outline drawing JSON string.
/// Enforces Novie's wish: strips shading and solid fills (`fill: 0`, `solid: false`).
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
            &["p", "o", "curve", "close", "fill", "solid", "a", "move", "at"],
        ) {
            return Err("extra-outline-field");
        }
        let has_p = obj.contains_key("p");
        let has_o = obj.contains_key("o");
        if has_p == has_o {
            return Err("outline-geometry-required");
        }
        let mut out = serde_json::Map::new();
        if let Some(p_val) = obj.get("p") {
            let pts = p_val.as_array().ok_or("bad-points")?;
            if !(MIN_OUTLINE_POINTS..=MAX_OUTLINE_POINTS).contains(&pts.len()) {
                return Err("points-count");
            }
            let mut clean_pts = Vec::with_capacity(pts.len());
            for pt in pts {
                let pair = pt.as_array().ok_or("bad-point")?;
                if pair.len() != 2 {
                    return Err("bad-point-len");
                }
                let x = finite_in(pair.first().ok_or("bad-point")?, -150.0, 150.0)
                    .ok_or("point-x-oob")?;
                let y = finite_in(pair.get(1).ok_or("bad-point")?, -90.0, 90.0)
                    .ok_or("point-y-oob")?;
                clean_pts.push(vec2_json([x, y]));
            }
            out.insert("p".to_owned(), Value::Array(clean_pts));
        } else if let Some(o_val) = obj.get("o") {
            let arr = o_val.as_array().ok_or("bad-ellipse")?;
            if arr.len() != 4 {
                return Err("bad-ellipse-len");
            }
            let cx = finite_in(arr.first().ok_or("bad-ellipse")?, -150.0, 150.0)
                .ok_or("ellipse-cx-oob")?;
            let cy = finite_in(arr.get(1).ok_or("bad-ellipse")?, -90.0, 90.0)
                .ok_or("ellipse-cy-oob")?;
            let rx = finite_in(arr.get(2).ok_or("bad-ellipse")?, 0.0, 150.0)
                .ok_or("ellipse-rx-oob")?;
            let ry = finite_in(arr.get(3).ok_or("bad-ellipse")?, 0.0, 90.0)
                .ok_or("ellipse-ry-oob")?;
            if rx <= 0.0 || ry <= 0.0 {
                return Err("degenerate-ellipse");
            }
            out.insert(
                "o".to_owned(),
                Value::Array(vec![num_json(cx), num_json(cy), num_json(rx), num_json(ry)]),
            );
        }

        if let Some(curve) = obj.get("curve") {
            out.insert(
                "curve".to_owned(),
                Value::Bool(curve.as_bool().ok_or("bad-curve")?),
            );
        }
        if let Some(close) = obj.get("close") {
            out.insert(
                "close".to_owned(),
                Value::Bool(close.as_bool().ok_or("bad-close")?),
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

        // Honor Novie's wish: always rough outlines in the dust, no shading, no solid fills.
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

fn library_labels(model: &model_library::Model) -> [String; 2] {
    [model.type_name.clone(), model.specialty.clone()]
}

fn candidate_id(model: &model_library::Model) -> &str {
    model
        .ini_section
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&model.name)
}

fn match_live(id: &str, live: Option<&[String]>) -> Option<String> {
    let Some(live_ids) = live.filter(|l| !l.is_empty()) else {
        return Some(id.to_owned());
    };
    if let Some(exact) = live_ids.iter().find(|l| l.as_str() == id) {
        return Some(exact.clone());
    }
    live_ids
        .iter()
        .find(|l| l.eq_ignore_ascii_case(id))
        .cloned()
}

/// Selects the smallest eligible local chat-generation model from the server's model library
/// (optionally intersected with live `/v1/models`). Never hardcodes any model name.
pub fn select_tiny_model(
    library: &[model_library::Model],
    roles: &HashMap<String, String>,
    live_models: Option<&[String]>,
) -> Option<String> {
    let mut candidates: Vec<(u64, String)> = library
        .iter()
        .filter(|m| m.location == Location::Local && m.size_bytes > 0 && !m.held)
        .filter_map(|m| {
            let id = candidate_id(m);
            let labels = library_labels(m);
            if !model_kind::is_chat_generation_model(roles, id, Some(&labels)) {
                return None;
            }
            let resolved = match_live(id, live_models)?;
            Some((m.size_bytes, resolved))
        })
        .collect();
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if let Some((_, id)) = candidates.into_iter().next() {
        return Some(id);
    }
    // Fallback when no local library scan is configured: first eligible live chat model.
    live_models
        .into_iter()
        .flatten()
        .find(|id| model_kind::is_chat_generation_model(roles, id, None))
        .cloned()
}

/// Selects the model for `mode: "novie"` from the server's own list (largest eligible local
/// chat-generation model, or fallback to live `/v1/models`). Never hardcodes any model name.
pub fn select_novie_model(
    library: &[model_library::Model],
    roles: &HashMap<String, String>,
    live_models: Option<&[String]>,
) -> Option<String> {
    let mut candidates: Vec<(u64, String)> = library
        .iter()
        .filter(|m| m.location == Location::Local && m.size_bytes > 0 && !m.held)
        .filter_map(|m| {
            let id = candidate_id(m);
            let labels = library_labels(m);
            if !model_kind::is_chat_generation_model(roles, id, Some(&labels)) {
                return None;
            }
            let resolved = match_live(id, live_models)?;
            Some((m.size_bytes, resolved))
        })
        .collect();
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    if let Some((_, id)) = candidates.into_iter().next() {
        return Some(id);
    }
    live_models
        .into_iter()
        .flatten()
        .rev()
        .find(|id| model_kind::is_chat_generation_model(roles, id, None))
        .cloned()
}

/// Selects the model appropriate for `mode`.
pub fn select_model(
    mode: DrawMode,
    library: &[model_library::Model],
    roles: &HashMap<String, String>,
    live_models: Option<&[String]>,
) -> Option<String> {
    match mode {
        DrawMode::Tiny => select_tiny_model(library, roles, live_models),
        DrawMode::Novie => select_novie_model(library, roles, live_models),
    }
}

/// Cached drawing entry stored on disk without raw user words.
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
    use rustix::fs::{mkdirat, open, openat, renameat, unlinkat, AtFlags, Mode, OFlags};
    use std::io::{Read, Write};
    use std::os::fd::OwnedFd;

    static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

    fn open_user_cache_dir(data_dir: &Path, user_id: &str, create: bool) -> Option<OwnedFd> {
        let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let data_fd = open(data_dir, dir_flags, Mode::empty()).ok()?;
        if create {
            match mkdirat(&data_fd, CACHE_ROOT_DIR, Mode::from_bits_truncate(0o700)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(_) => return None,
            }
        }
        let root_fd = openat(&data_fd, CACHE_ROOT_DIR, dir_flags, Mode::empty()).ok()?;
        let user_hash = sha256_hex(user_id.as_bytes());
        if create {
            match mkdirat(&root_fd, user_hash.as_str(), Mode::from_bits_truncate(0o700)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(_) => return None,
            }
        }
        openat(&root_fd, user_hash.as_str(), dir_flags, Mode::empty()).ok()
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
        // Re-validate cached payload so corrupted files never surface half drawings.
        let encoded = serde_json::to_string(&entry.drawing).ok()?;
        let validated = validate_drawing(expected_mode, &encoded).ok()?;
        Some(CachedDrawing {
            drawing: validated,
            ..entry
        })
    }

    fn evict_oldest(data_dir: &Path, user_id: &str, dir_fd: &OwnedFd, max_entries: usize) {
        let dir_path = data_dir
            .join(CACHE_ROOT_DIR)
            .join(sha256_hex(user_id.as_bytes()));
        let Ok(read_dir) = std::fs::read_dir(&dir_path) else {
            return;
        };
        let mut files: Vec<(SystemTime, String)> = Vec::new();
        for item in read_dir.flatten() {
            let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !name.ends_with(".json") || name.starts_with('.') {
                continue;
            }
            let Ok(meta) = item.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
            files.push((mtime, name));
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
        evict_oldest(data_dir, user_id, &dir_fd, max_entries);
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

/// Writes a validated drawing atomically into the user's cache directory.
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

/// Returns the user's cache directory path (used in tests for inspection).
pub fn user_cache_dir(data_dir: &Path, user_id: &str) -> PathBuf {
    data_dir
        .join(CACHE_ROOT_DIR)
        .join(sha256_hex(user_id.as_bytes()))
}

/// Shared local-network-only HTTP client (`egress::Client::this_network()`).
fn local_client() -> Option<&'static crate::egress::Client> {
    static CLIENT: OnceLock<Option<crate::egress::Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| crate::egress::Client::this_network().ok())
        .as_ref()
}

/// Extracts live model IDs from an OpenAI-compatible `/v1/models` JSON response.
pub fn parse_live_models(body: &[u8]) -> Option<Vec<String>> {
    let val: Value = serde_json::from_slice(body).ok()?;
    let data = val.get("data")?.as_array()?;
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for item in data {
        let Some(id) = item.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if !id.is_empty() && seen.insert(id.to_owned()) {
            ids.push(id.to_owned());
        }
    }
    Some(ids)
}

/// Builds the `/v1/chat/completions` JSON request body for the selected model and mode.
pub fn build_completion_body(mode: DrawMode, model: &str, words: &str) -> Value {
    let prompt = match mode {
        DrawMode::Tiny => small_prompt(words),
        DrawMode::Novie => novie_outline_prompt(words),
    };
    let mut body = json!({
        "model": model,
        "messages": [
            { "role": "user", "content": prompt }
        ],
        "stream": false,
        "max_tokens": MAX_TOKENS,
        "cache_prompt": false,
        "chat_template_kwargs": { "enable_thinking": false }
    });
    if mode == DrawMode::Tiny {
        if let Some(obj) = body.as_object_mut() {
            obj.insert(
                "response_format".to_owned(),
                json!({
                    "type": "json_schema",
                    "json_schema": {
                        "name": "drawing",
                        "strict": true,
                        "schema": blocks_schema()
                    }
                }),
            );
        }
    }
    body
}

async fn read_capped(mut res: reqwest::Response, limit: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    while let Ok(Some(chunk)) = res.chunk().await {
        if out.len().saturating_add(chunk.len()) > limit {
            return None;
        }
        out.extend_from_slice(&chunk);
    }
    Some(out)
}

async fn fetch_live_models(
    client: &crate::egress::Client,
    base: &str,
    timeout: Duration,
) -> Option<Vec<String>> {
    let url = format!("{}/v1/models", base.trim_end_matches('/'));
    let res = tokio::time::timeout(timeout, client.get(&url).send())
        .await
        .ok()?
        .ok()?;
    if !res.status().is_success() {
        return None;
    }
    let bytes = tokio::time::timeout(timeout, read_capped(res, MAX_UPSTREAM_BYTES))
        .await
        .ok()??;
    parse_live_models(&bytes)
}

/// Result of a drawing generation attempt.
#[derive(Debug, Clone)]
pub struct GeneratedDrawing {
    pub model: String,
    pub drawing: Value,
}

/// Discovers the model from `library` + live `/v1/models`, calls local `/v1/chat/completions`,
/// and strictly validates the returned drawing.
pub async fn generate_drawing(
    base_url: &str,
    library: &model_library::Handle,
    mode: DrawMode,
    words: &str,
    timeout: Duration,
) -> Result<GeneratedDrawing, FailReason> {
    let Some(client) = local_client() else {
        return Err(FailReason::Error);
    };
    let roles = model_kind::roles_beside(library.src.presets.as_deref());
    let has_library_dirs = library.src.local.is_some() || library.src.archive.is_some();
    let lib_models = if has_library_dirs {
        let h = library.clone();
        tokio::task::spawn_blocking(move || h.lib.get(&h.src).0.models.clone())
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let models_timeout = timeout.min(Duration::from_secs(2));
    let live_models = fetch_live_models(client, base_url, models_timeout).await;
    let Some(model) = select_model(mode, &lib_models, &roles, live_models.as_deref()) else {
        return Err(FailReason::NoModel);
    };

    let url = format!("{}/v1/chat/completions", base_url.trim_end_matches('/'));
    let payload = build_completion_body(mode, &model, words);
    let body_bytes = serde_json::to_vec(&payload).map_err(|_| FailReason::Error)?;

    let req_fut = async {
        let res = client
            .post(&url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body_bytes)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    FailReason::Timeout
                } else {
                    FailReason::Error
                }
            })?;
        if !res.status().is_success() {
            return Err(FailReason::Error);
        }
        let bytes = read_capped(res, MAX_UPSTREAM_BYTES)
            .await
            .ok_or(FailReason::BadAnswer)?;
        let resp: Value = serde_json::from_slice(&bytes).map_err(|_| FailReason::BadAnswer)?;
        let content = resp
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .ok_or(FailReason::Empty)?;
        if content.trim().is_empty() {
            return Err(FailReason::Empty);
        }
        let drawing = validate_drawing(mode, content).map_err(|_| FailReason::BadAnswer)?;
        Ok(GeneratedDrawing { model, drawing })
    };

    match tokio::time::timeout(timeout, req_fut).await {
        Ok(result) => result,
        Err(_) => Err(FailReason::Timeout),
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
            specialty: "General".to_owned(),
        }
    }

    #[test]
    fn switch_parses_strictly() {
        assert!(!parse_switch(None).unwrap());
        assert!(!parse_switch(Some("")).unwrap());
        assert!(!parse_switch(Some("  ")).unwrap());
        assert!(!parse_switch(Some("0")).unwrap());
        assert!(parse_switch(Some("1")).unwrap());
        assert!(parse_switch(Some(" 1 ")).unwrap());
        for bad in ["true", "yes", "on", "2", "-1"] {
            assert!(parse_switch(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn all_hand_built_examples_pass_strict_blocks_validation() {
        let rocket = r#"{"name":"A toy rocket","turn":"spin","parts":[{"s":"tube","from":[0,-5,0],"to":[0,3,0],"r":[2.6,2.3]},{"s":"tube","from":[0,3,0],"to":[0,8,0],"r":[2.3,0],"tone":"mid"},{"s":"ring","at":[0,1.4,2.3],"r":[1,0.3],"face":"front"},{"s":"ball","at":[0,1.4,2],"size":[0.8,0.8,0.6],"tone":"dark"},{"s":"tube","from":[0,-5,0],"to":[0,-6.4,0],"r":[1.3,1.9],"tone":"dark"},{"s":"box","at":[3.6,-4.6,0],"size":[2.6,3.2,0.5],"lean":-28},{"s":"box","at":[-3.6,-4.6,0],"size":[2.6,3.2,0.5],"lean":28},{"s":"box","at":[0,-4.6,3.2],"size":[0.5,3.2,2.2]}]}"#;
        let robot = r#"{"name":"A small robot","turn":"sway","parts":[{"s":"box","at":[0,-1,0],"size":[5.4,5.4,3.6]},{"s":"box","at":[0,4.4,0],"size":[6.4,4.2,4]},{"s":"ball","at":[-1.5,4.6,2],"size":[0.85,0.85,0.5],"tone":"glow"},{"s":"ball","at":[1.5,4.6,2],"size":[0.85,0.85,0.5],"tone":"glow"},{"s":"tube","from":[0,6.5,0],"to":[0,8.2,0],"r":[0.18,0.18]},{"s":"ball","at":[0,8.6,0],"size":[0.6,0.6,0.6],"tone":"glow"},{"s":"tube","from":[-3.2,0.6,0],"to":[-5,-2.6,1.2],"r":[0.75,0.7],"tone":"mid"},{"s":"tube","from":[3.2,0.6,0],"to":[5.4,3.4,1],"r":[0.75,0.7],"tone":"mid"},{"s":"tube","from":[-1.4,-3.7,0],"to":[-1.4,-6.6,0],"r":[0.9,1.1],"tone":"mid"},{"s":"tube","from":[1.4,-3.7,0],"to":[1.4,-6.6,0],"r":[0.9,1.1],"tone":"mid"}]}"#;
        let boat = r#"{"name":"A sailing boat","turn":"sway","parts":[{"s":"ball","at":[0,-3.6,0],"size":[7,3.4,2.6],"half":"down"},{"s":"tube","from":[0,-4,0],"to":[0,7,0],"r":[0.25,0.18]},{"s":"tube","from":[2.7,-2,0],"to":[0.4,6.4,0],"r":[2.2,0.1]},{"s":"tube","from":[-2,-2,0],"to":[-0.4,4.6,0],"r":[1.6,0.1],"tone":"mid"},{"s":"box","at":[0.8,7.2,0],"size":[1.6,0.8,0.2],"tone":"dark"}]}"#;
        for (label, sample) in [
            ("teapot", TEAPOT_EXAMPLE_JSON),
            ("rocket", rocket),
            ("robot", robot),
            ("boat", boat),
        ] {
            assert!(validate_blocks_drawing(sample).is_ok(), "{label}");
            let fenced = format!("```json\n{sample}\n```");
            assert!(validate_blocks_drawing(&fenced).is_ok(), "{label} fenced");
        }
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

        // 15 parts (above MAX_BLOCK_PARTS = 14)
        let fifteen = (0..15)
            .map(|i| format!(r#"{{"s":"ball","at":[{},0,0],"size":[1,1,1]}}"#, i - 7))
            .collect::<Vec<_>>()
            .join(",");
        cases.push(format!(
            r#"{{"name":"too many","turn":"sway","parts":[{fifteen}]}}"#
        ));

        // 240 deterministic fuzz variations (oob coords, wrong types, invalid half/face/tone)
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

        assert!(
            cases.len() >= 260,
            "expected >=260 cases, got {}",
            cases.len()
        );
        for (idx, c) in cases.iter().enumerate() {
            assert!(
                validate_blocks_drawing(c).is_err(),
                "case {idx} unexpectedly accepted: {c}"
            );
        }
    }

    #[test]
    fn outline_validator_forces_rough_outlines_and_rejects_bad_inputs() {
        let raw = r#"{"name":"A quiet fox","parts":[{"p":[[-20,20],[0,-20],[20,20]],"curve":true,"close":true,"fill":0.8,"solid":true,"a":0.9},{"o":[0,-30,10,8],"fill":0.5,"solid":true}]}"#;
        let out = validate_outline_drawing(raw).unwrap();
        let parts = out["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        for part in parts {
            assert_eq!(part["fill"], json!(0));
            assert_eq!(part["solid"], json!(false));
        }
        // Single part rejected (no half drawing).
        assert!(validate_outline_drawing(r#"{"name":"One","parts":[{"o":[0,0,5,5]}]}"#).is_err());
        // Out-of-bounds point rejected.
        assert!(validate_outline_drawing(
            r#"{"name":"Bad","parts":[{"p":[[-151,0],[0,0]]},{"o":[0,0,5,5]}]}"#
        )
        .is_err());
        // Zero-radius ellipse rejected.
        assert!(validate_outline_drawing(
            r#"{"name":"Zero","parts":[{"o":[0,0,0,5]},{"o":[0,0,5,5]}]}"#
        )
        .is_err());
    }

    #[test]
    fn smallest_model_selection_uses_server_list_only() {
        let roles = model_kind::roles_of(r#"{"routing-test-model":"system-routing"}"#);
        let library = vec![
            synthetic_model("routing-test-model", 500, "Language models", Location::Local),
            synthetic_model("embed-test-model", 600, "Embeddings", Location::Local),
            synthetic_model("rerank-test-model", 700, "Reranking", Location::Local),
            synthetic_model("archive-tiny-1b", 800, "Language models", Location::Archive),
            synthetic_model("tiny-test-1b", 1_000, "Language models", Location::Local),
            synthetic_model("big-test-8b", 8_000, "Language models", Location::Local),
        ];
        assert_eq!(
            select_tiny_model(&library, &roles, None).as_deref(),
            Some("tiny-test-1b")
        );
        assert_eq!(
            select_novie_model(&library, &roles, None).as_deref(),
            Some("big-test-8b")
        );
        // When live /v1/models omits tiny-test-1b, pick the next eligible live local model.
        let live = vec!["big-test-8b".to_owned()];
        assert_eq!(
            select_tiny_model(&library, &roles, Some(&live)).as_deref(),
            Some("big-test-8b")
        );
        // When library is empty, fall back to live /v1/models.
        assert_eq!(
            select_tiny_model(&[], &roles, Some(&["live-only-1b".to_owned()])).as_deref(),
            Some("live-only-1b")
        );
        // When nothing is eligible, return None.
        assert_eq!(select_tiny_model(&[], &roles, Some(&[])), None);
    }

    #[test]
    fn diary_provenance_refuses_by_location_never_by_words() {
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
        for pid in ["diary", "diary-main", "journal", "cowork-diary-extras", "cowork-diary-1"] {
            assert!(
                is_diary_provenance(&Provenance {
                    project_id: Some(pid),
                    ..clean.clone()
                }),
                "project {pid:?}"
            );
        }
        assert!(!is_diary_provenance(&Provenance {
            project_id: Some("normal-project"),
            ..clean.clone()
        }));
        // chatId without data_dir fails closed.
        assert!(is_diary_provenance(&Provenance {
            chat_id: Some("c-1"),
            ..clean.clone()
        }));
        for sp in [
            "diary",
            "Diary",
            "diary-2026-12-30",
            "\u{200B}Diary",
            "journal",
            " JOURNAL ",
        ] {
            assert!(
                is_diary_provenance(&Provenance {
                    space_id: Some(sp),
                    ..clean.clone()
                }),
                "space {sp:?}"
            );
            assert!(
                is_diary_provenance(&Provenance {
                    header_space: Some(sp),
                    ..clean.clone()
                }),
                "header {sp:?}"
            );
        }
        assert!(!is_diary_provenance(&Provenance {
            space_id: Some("journalism-notes"),
            ..clean.clone()
        }));
        for r in [
            "http://localhost/#/diary",
            "http://localhost/#/diary/today",
            "http://localhost/diary",
            "http://localhost/diary?tab=1",
        ] {
            assert!(
                is_diary_provenance(&Provenance {
                    referer: Some(r),
                    ..clean.clone()
                }),
                "referer {r:?}"
            );
        }
        assert!(!is_diary_provenance(&Provenance {
            referer: Some("http://localhost/#/chat"),
            ..clean.clone()
        }));
    }

    #[test]
    fn cache_round_trip_and_eviction_bound() {
        let dir = tempfile::tempdir().unwrap();
        let drawing = validate_blocks_drawing(TEAPOT_EXAMPLE_JSON).unwrap();
        assert!(cache_get(dir.path(), "user-1", DrawMode::Tiny, "a teapot").is_none());
        assert!(cache_put(
            dir.path(),
            "user-1",
            DrawMode::Tiny,
            "  A   Teapot ",
            "tiny-test-1b",
            &drawing
        ));
        let hit = cache_get(dir.path(), "user-1", DrawMode::Tiny, "a teapot").unwrap();
        assert_eq!(hit.model, "tiny-test-1b");
        assert_eq!(hit.drawing, drawing);
        // Different mode misses.
        assert!(cache_get(dir.path(), "user-1", DrawMode::Novie, "a teapot").is_none());
        // Different user misses.
        assert!(cache_get(dir.path(), "user-2", DrawMode::Tiny, "a teapot").is_none());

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
                assert!(cache_io::write_entry(
                    dir.path(),
                    "user-evict",
                    &key,
                    &entry,
                    3
                ));
                std::thread::sleep(Duration::from_millis(5));
            }
            let remaining = std::fs::read_dir(user_cache_dir(dir.path(), "user-evict"))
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
