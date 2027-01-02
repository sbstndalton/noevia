//! `POST /v1/chat/completions` of the inbound gateway (plan step C): a stateless OpenAI-shaped chat through the
//! inference gate on the token's lane (`user` only for an admin-issued `inference:owner` token, `agent` for
//! ordinary `inference` tokens; never from client headers), streaming or not.
//!
//! What the caller sends is allow-listed (`ALLOWED`; unknown fields are dropped, `n` other than 1 is refused);
//! `model` is a role id or `auto` (v1: `auto` is the account's `smart` role, else the first role configured, until
//! the router seam lands). Nothing of the caller's is saved to any chat history and no Brain or Diary text is added:
//! the gateway has no chat id, so there is nothing to read. The answer's `model` is always the id the caller sent;
//! `reasoning_content`, llama `timings` and the real model name never reach it. Waiting is not a timeout: a
//! streaming request gets `: keep-alive` comment lines until the first chunk; a request that waits past
//! `NOEVIA_GATEWAY_MAX_WAIT_S` is a 503 `model_busy` with `Retry-After`. Logs are counts only.

use crate::gateway::{error, unavailable};
use crate::App;
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Response, StatusCode};
use bytes::Bytes;
use js_json::JValue;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The most a request body may hold.
pub const MAX_BODY: usize = 4 * 1024 * 1024;
/// The most a non-streaming answer may hold.
const MAX_REPLY: usize = 32 * 1024 * 1024;
/// What a caller may set; everything else is dropped.
const ALLOWED: &[&str] = &[
    "messages",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "response_format",
    "temperature",
    "top_p",
    "max_tokens",
    "max_completion_tokens",
    "stop",
    "seed",
    "presence_penalty",
    "frequency_penalty",
    "stream",
    "stream_options",
    "logprobs",
    "top_logprobs",
];
/// Documented `llama-server` `reasoning_effort` ladder values accepted inside `chat_template_kwargs`
/// before per-model capability mapping and `<= high` clamping.
const ALLOWED_REASONING_EFFORT: &[&str] = chat_template_caps::reasoning_effort::LADDER;
/// Closed lowercase allowlist accepted for top-level `reasoning_effort` on the direct wire.
const TOP_LEVEL_REASONING_EFFORT: &[&str] = &["none", "low", "medium", "high"];
const MAX_REASONING_EFFORT_LEN: usize = 16;
const MAX_NOEVIA_ROLE_LEN: usize = 32;
/// Single-loop mid-thought steering wire contract (`#83` A86 / Goal Item 73).
pub(crate) const STEER_LOOP_HEADER: &str = "x-noevia-steer-loop";
pub(crate) const STEER_MODE_HEADER: &str = "x-noevia-steer-mode";
pub(crate) const STEER_CONTINUE_FIELD: &str = "reasoning_content";
pub(crate) const STEER_SINGLE_LOOP_MAX: u8 = 1;
const MAX_STEER_DECODE_ROUNDS: usize = 8;

/// Allowlisted steering mode selected via `x-noevia-steer-mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SteerMode {
    ContinueFinalMessage,
    InterruptRestart,
}

/// Validated single-loop steering directive extracted from request headers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SteerDirective {
    pub mode: SteerMode,
}

/// `auto` picks the first of these the account has configured.
const AUTO_ORDER: [&str; 4] = ["smart", "fast", "code", "creative"];

/// A checked request: what the caller named, whether it streams, the body to send to the gate.
#[derive(Debug)]
pub struct Plan {
    pub requested: String,
    pub resolved_model: String,
    pub stream: bool,
    pub body: Vec<u8>,
    /// Caller-supplied `chat_template_kwargs.reasoning_effort`, if any, for per-model mapping.
    pub requested_effort: Option<String>,
    /// The model name when the caller PINNED a local model with a `local:` id (a role or `auto` is not a pin).
    pub pinned: Option<String>,
}

fn bad(code: &str, message: &str) -> Response<Body> {
    error(
        StatusCode::BAD_REQUEST,
        "invalid_request_error",
        code,
        message,
    )
}

/// 403 refusal when a request targets Novie's live Hermes runtime without explicit authorization.
pub(crate) fn novie_live_runtime_refused() -> Response<Body> {
    error(
        StatusCode::FORBIDDEN,
        "permission_error",
        "novie_live_runtime_locked",
        "Steering Novie's live Hermes runtime is not permitted.",
    )
}

fn decode_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Strict percent-decoding matching `t3_bridge`: rejects truncated `%`, non-hex escapes,
/// and invalid UTF-8 sequences by returning `None` (callers fail closed).
fn decode_percent_once_strict(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let Some(&b) = bytes.get(i) else {
            return None;
        };
        if b == b'%' {
            let (Some(&hb), Some(&lb)) = (bytes.get(i + 1), bytes.get(i + 2)) else {
                return None;
            };
            let (Some(h), Some(l)) = (decode_hex_nibble(hb), decode_hex_nibble(lb)) else {
                return None;
            };
            out.push((h << 4) | l);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Bounded multi-pass strict percent decoding; returns `None` on malformed escapes, invalid
/// UTF-8, or if decoding does not stabilize within `MAX_STEER_DECODE_ROUNDS` (fail closed).
fn decode_percent_bounded(raw: &str) -> Option<String> {
    let mut cur = raw.to_owned();
    for _ in 0..MAX_STEER_DECODE_ROUNDS {
        let next = decode_percent_once_strict(&cur)?;
        if next == cur {
            return Some(cur);
        }
        cur = next;
    }
    let final_pass = decode_percent_once_strict(&cur)?;
    (final_pass == cur).then_some(cur)
}

/// Normalizes a tag/identifier using `policy_leaves::diary_scope::normalise` (strips invisible
/// chars, folds full-width ASCII, lowercases Unicode) and retains only alphanumeric characters.
/// Returns `None` on malformed/unstabilized percent-encoding (fail closed).
fn normalize_tag_compact(raw: &str) -> Option<String> {
    let decoded = decode_percent_bounded(raw)?;
    let folded = policy_leaves::diary_scope::normalise(&decoded);
    Some(folded.chars().filter(|c| c.is_alphanumeric()).collect())
}

/// Returns `true` if `raw` references `novie_live_hermes` (fail closed on unstabilized percent-encoding).
pub(crate) fn value_targets_novie_live_hermes(raw: &str) -> bool {
    match normalize_tag_compact(raw) {
        Some(compact) => compact.contains("novielivehermes"),
        None => true,
    }
}

/// Returns `true` if `raw` references a Diary target or temporary/ephemeral session scope.
fn value_flags_temp_session(raw: &str) -> bool {
    match normalize_tag_compact(raw) {
        Some(compact) => {
            compact.contains("temporary")
                || compact.contains("tempsession")
                || compact.contains("ephemeral")
        }
        None => true,
    }
}

fn value_flags_diary_or_temp(raw: &str) -> bool {
    crate::t3_bridge::contains_diary_target(raw) || value_flags_temp_session(raw)
}

fn header_name_may_carry_scope(lower: &str) -> bool {
    matches!(
        lower,
        "x-noevia-scope"
            | "x-noevia-session"
            | "x-noevia-session-scope"
            | "x-noevia-session-type"
            | "x-noevia-surface"
            | "x-noevia-room"
            | "x-noevia-room-slug"
            | "x-noevia-origin"
            | "x-noevia-wall-tags"
            | "x-hermes-scope"
            | "x-hermes-session"
            | "x-hermes-session-scope"
            | "x-hermes-session-type"
            | "x-hermes-surface"
            | "x-hermes-room"
            | "x-t3-scope"
            | "x-t3-session"
            | "x-t3-session-scope"
            | "x-t3-session-type"
            | "x-t3-surface"
            | "x-t3-room"
            | "x-t3-room-slug"
            | "x-t3-origin"
            | "x-t3-wall-tags"
            | "x-scope"
            | "x-session-scope"
            | "x-session-type"
            | "x-surface"
            | "x-room"
            | "x-room-slug"
            | "x-origin"
            | "x-caller"
            | "x-profile"
    )
}

fn header_name_may_carry_runtime_tag(lower: &str) -> bool {
    lower.starts_with("x-noevia-")
        || lower.starts_with("x-hermes-")
        || lower.starts_with("x-t3-")
        || matches!(
            lower,
            "user-agent"
                | "x-caller"
                | "x-profile"
                | "x-runtime"
                | "x-target-runtime"
                | "x-agent-profile"
                | "x-model-profile"
        )
}

/// Returns `true` if any header indicates a Diary-tainted request or Diary/temporary-session scope.
pub(crate) fn headers_flag_diary_or_temp_session(headers: &HeaderMap) -> bool {
    if crate::t3_bridge::headers_target_diary(headers) {
        return true;
    }
    for (name, val) in headers.iter() {
        let lower = name.as_str();
        if lower.starts_with("x-noevia-diary")
            || lower.starts_with("x-hermes-diary")
            || lower.starts_with("x-t3-diary")
            || matches!(
                lower,
                "x-noevia-temp-session"
                    | "x-noevia-temporary-session"
                    | "x-hermes-temp-session"
                    | "x-hermes-temporary-session"
                    | "x-t3-temp-session"
                    | "x-t3-temporary-session"
            )
        {
            return true;
        }
        let is_scope = header_name_may_carry_scope(lower);
        if is_scope
            || lower.starts_with("x-noevia-")
            || lower.starts_with("x-hermes-")
            || lower.starts_with("x-t3-")
        {
            let Ok(text) = val.to_str() else {
                return true;
            };
            if crate::t3_bridge::contains_diary_target(text) {
                return true;
            }
            if is_scope && value_flags_temp_session(text) {
                return true;
            }
        }
    }
    false
}

/// Returns `true` if any header/caller/profile/runtime tag targets `novie_live_hermes`.
pub(crate) fn headers_target_novie_live_hermes(headers: &HeaderMap) -> bool {
    for (name, val) in headers.iter() {
        let lower = name.as_str();
        if !header_name_may_carry_runtime_tag(lower) {
            continue;
        }
        let Ok(text) = val.to_str() else {
            return true;
        };
        if value_targets_novie_live_hermes(text) {
            return true;
        }
    }
    false
}

/// Strictly parses optional single-loop steering headers (`x-noevia-steer-loop` and
/// `x-noevia-steer-mode`).
///
/// - Neither header present -> `Ok(None)` (caller behavior unchanged).
/// - `x-noevia-steer-loop` must appear exactly once with strict value `"1"`; rejects `"0"`,
///   `"2"`, duplicates, whitespace, non-digits, or any value `> 1` with `400`.
/// - `x-noevia-steer-mode` must appear exactly once with strict value `"continue_final_message"`
///   or `"interrupt_restart"`; rejects missing, unknown, or duplicate values with `400`.
pub(crate) fn parse_steer_headers(
    headers: &HeaderMap,
) -> Result<Option<SteerDirective>, Box<Response<Body>>> {
    let loop_vals: Vec<&HeaderValue> = headers.get_all(STEER_LOOP_HEADER).iter().collect();
    let mode_vals: Vec<&HeaderValue> = headers.get_all(STEER_MODE_HEADER).iter().collect();
    if loop_vals.is_empty() && mode_vals.is_empty() {
        return Ok(None);
    }
    if loop_vals.len() != 1 {
        return Err(Box::new(bad(
            "invalid_steer_loop",
            "x-noevia-steer-loop must appear exactly once with value \"1\".",
        )));
    }
    let loop_str = loop_vals
        .first()
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            Box::new(bad(
                "invalid_steer_loop",
                "x-noevia-steer-loop must be valid UTF-8 \"1\".",
            ))
        })?;
    if loop_str != "1" || loop_str.parse::<u8>().ok() != Some(STEER_SINGLE_LOOP_MAX) {
        return Err(Box::new(bad(
            "invalid_steer_loop",
            "x-noevia-steer-loop must strictly equal \"1\".",
        )));
    }
    if mode_vals.len() != 1 {
        return Err(Box::new(bad(
            "invalid_steer_mode",
            "x-noevia-steer-mode must appear exactly once with an allowlisted mode.",
        )));
    }
    let mode_str = mode_vals
        .first()
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            Box::new(bad(
                "invalid_steer_mode",
                "x-noevia-steer-mode must be a valid UTF-8 allowlisted mode.",
            ))
        })?;
    let mode = match mode_str {
        "continue_final_message" => SteerMode::ContinueFinalMessage,
        "interrupt_restart" => SteerMode::InterruptRestart,
        _ => {
            return Err(Box::new(bad(
                "invalid_steer_mode",
                "x-noevia-steer-mode must be \"continue_final_message\" or \"interrupt_restart\".",
            )));
        }
    };
    Ok(Some(SteerDirective { mode }))
}

fn check_steer_body_hard_fences(input: &Map<String, Value>) -> Result<(), Box<Response<Body>>> {
    if matches!(
        input.get("diary_tainted"),
        Some(v) if !matches!(v, Value::Bool(false) | Value::Null)
    ) {
        return Err(Box::new(crate::gateway::diary_tainted_refused()));
    }
    for key in [
        "model",
        "noevia_role",
        "surface",
        "room",
        "room_slug",
        "origin",
        "scope",
        "session_scope",
        "session_type",
    ] {
        if let Some(Value::String(s)) = input.get(key) {
            if value_flags_diary_or_temp(s) {
                return Err(Box::new(crate::gateway::diary_tainted_refused()));
            }
        }
    }
    match input.get("wall_tags") {
        Some(Value::Array(tags)) => {
            for tag in tags {
                if let Value::String(s) = tag {
                    if value_flags_diary_or_temp(s) {
                        return Err(Box::new(crate::gateway::diary_tainted_refused()));
                    }
                }
            }
        }
        Some(Value::String(s)) if value_flags_diary_or_temp(s) => {
            return Err(Box::new(crate::gateway::diary_tainted_refused()));
        }
        _ => {}
    }
    for key in [
        "model",
        "noevia_role",
        "target_runtime",
        "runtime",
        "profile",
        "caller",
    ] {
        if let Some(Value::String(s)) = input.get(key) {
            if value_targets_novie_live_hermes(s) {
                return Err(Box::new(novie_live_runtime_refused()));
            }
        }
    }
    Ok(())
}

/// Normalizes exact `noevia/<role>` slugs (sent by the T3 adapter) to their bare role id.
/// Every other string is returned unchanged so unknown, traversal, or prefixed `local:`/`provider:` ids remain rejected.
fn canonical_role_id(id: &str) -> &str {
    match id {
        "noevia/auto" => "auto",
        "noevia/fast" => "fast",
        "noevia/smart" => "smart",
        "noevia/code" => "code",
        "noevia/creative" => "creative",
        "noevia/vision" => "vision",
        _ => id,
    }
}

/// Strictly validates a top-level `noevia_role` value against the closed `NOEVIA_AUTO_ROLES`
/// (`auto` + role ids) and exact `noevia/<role>` slugs. Returns `None` for any unknown,
/// mixed-case, whitespace-padded, path-like, Diary, `local:`, or `provider:` value.
fn canonical_noevia_role(role: &str) -> Option<&'static str> {
    match role {
        "auto" | "noevia/auto" => Some("auto"),
        "fast" | "noevia/fast" => Some("fast"),
        "smart" | "noevia/smart" => Some("smart"),
        "code" | "noevia/code" => Some("code"),
        "creative" | "noevia/creative" => Some("creative"),
        "vision" | "noevia/vision" => Some("vision"),
        _ => None,
    }
}

/// Validates optional top-level `noevia_role` fail-closed and resolves the effective requested
/// model id. `noevia_role` only overrides `model` when `model` is omitted, `"auto"`, or
/// `"noevia/auto"` (keeping an explicit `"auto"` when `noevia_role` is also `"auto"`).
fn resolve_effective_requested_model(
    input: &Map<String, Value>,
) -> Result<String, Box<Response<Body>>> {
    let validated_role = match input.get("noevia_role") {
        None => None,
        Some(Value::String(s)) if s.len() <= MAX_NOEVIA_ROLE_LEN => {
            match canonical_noevia_role(s) {
                Some(role) => Some(role),
                None => return Err(Box::new(bad("invalid_role", "Invalid `noevia_role`."))),
            }
        }
        Some(_) => return Err(Box::new(bad("invalid_role", "Invalid `noevia_role`."))),
    };
    match input.get("model") {
        Some(Value::String(m)) if matches!(m.as_str(), "auto" | "noevia/auto") => {
            if let Some(role) = validated_role.filter(|r| *r != "auto") {
                Ok(format!("noevia/{role}"))
            } else {
                Ok(m.clone())
            }
        }
        Some(Value::String(m)) => Ok(m.clone()),
        Some(_) => Err(Box::new(bad("missing_model", "`model` is required."))),
        None => match validated_role {
            Some(role) => Ok(format!("noevia/{role}")),
            None => Err(Box::new(bad("missing_model", "`model` is required."))),
        },
    }
}

/// The model a role (or `auto`) stands for now, from the account's roles; `None` when it names none.
pub fn resolve(roles: &JValue, id: &str) -> Option<String> {
    let id = canonical_role_id(id);
    let of = |role: &str| {
        roles
            .get(role)
            .as_str()
            .filter(|m| !m.trim().is_empty())
            .map(str::to_owned)
    };
    if id == "auto" {
        return AUTO_ORDER.iter().find_map(|r| of(r));
    }
    // A role id; `vision` takes images, so it is addressed by name like the others.
    ["fast", "smart", "code", "creative", "vision"]
        .contains(&id)
        .then(|| of(id))
        .flatten()
}

/// Whether every URL in the messages is an inline `data:` URI. The engine fetches `http(s)://` and `file://`
/// media URLs itself, so a caller must never be able to name one (SSRF): any string under a key `url` or ending
/// in `_url`, at any depth, that does not start with `data:` makes the request invalid.
pub fn media_is_inline(v: &Value) -> bool {
    match v {
        Value::Object(map) => map.iter().all(|(k, val)| {
            if k == "url" || k.ends_with("_url") {
                match val {
                    Value::String(s) => s.trim_start().to_ascii_lowercase().starts_with("data:"),
                    Value::Object(_) | Value::Array(_) => media_is_inline(val),
                    _ => true,
                }
            } else {
                media_is_inline(val)
            }
        }),
        Value::Array(items) => items.iter().all(media_is_inline),
        _ => true,
    }
}

/// Filters caller-supplied `chat_template_kwargs` down to documented `llama-server` keys with strict primitive types:
/// - `enable_thinking`: boolean only (`llama-server` rejects string values);
/// - `reasoning_effort`: closed lowercase enum (`none|minimal|low|medium|high`).
///
/// Non-objects, unknown keys, wrong types, and nested structures are dropped; returns `None` when nothing survives
/// so an empty object is never forwarded.
pub fn sanitize_chat_template_kwargs(v: &Value) -> Option<Map<String, Value>> {
    let obj = v.as_object()?;
    let mut clean = Map::new();
    if let Some(Value::Bool(b)) = obj.get("enable_thinking") {
        clean.insert("enable_thinking".into(), Value::Bool(*b));
    }
    if let Some(Value::String(s)) = obj.get("reasoning_effort") {
        if ALLOWED_REASONING_EFFORT.contains(&s.as_str()) {
            clean.insert("reasoning_effort".into(), Value::String(s.clone()));
        }
    }
    (!clean.is_empty()).then_some(clean)
}

/// Sanitizes `chat_template_kwargs` and fills unset keys from valid top-level direct-wire fields:
/// - `thinking_off: true` -> `enable_thinking: false`;
/// - `reasoning_effort` in `none|low|medium|high` -> `chat_template_kwargs.reasoning_effort`.
///
/// Explicit values already present in `chat_template_kwargs` win. Note: `NoeviaAdapter` sends
/// `reasoning_effort: "off"` paired with `thinking_off: true`, so `"off"` is intentionally not
/// forwarded as `chat_template_kwargs.reasoning_effort` (llama-server rejects it). Invalid,
/// oversized, or wrong-type values are dropped without forwarding.
pub fn merge_top_level_wire_kwargs(input: &Map<String, Value>) -> Option<Map<String, Value>> {
    let mut clean = input
        .get("chat_template_kwargs")
        .and_then(sanitize_chat_template_kwargs)
        .unwrap_or_default();
    if !clean.contains_key("enable_thinking")
        && input.get("thinking_off") == Some(&Value::Bool(true))
    {
        clean.insert("enable_thinking".into(), Value::Bool(false));
    }
    if let Some(s) = input
        .get("reasoning_effort")
        .and_then(Value::as_str)
        .filter(|s| s.len() <= MAX_REASONING_EFFORT_LEN && TOP_LEVEL_REASONING_EFFORT.contains(s))
        .filter(|_| !clean.contains_key("reasoning_effort"))
    {
        clean.insert("reasoning_effort".into(), Value::String(s.to_owned()));
    }
    (!clean.is_empty()).then_some(clean)
}

/// Checks `raw` and builds what goes to the gate.
pub fn plan(
    roles: &JValue,
    catalog: &crate::gateway::Catalog,
    raw: &[u8],
) -> Result<Plan, Box<Response<Body>>> {
    plan_with_max_body(roles, catalog, raw, MAX_BODY)
}

/// Checks `raw` against an explicit `max_body` cap and builds what goes to the gate.
pub(crate) fn plan_with_max_body(
    roles: &JValue,
    catalog: &crate::gateway::Catalog,
    raw: &[u8],
    max_body: usize,
) -> Result<Plan, Box<Response<Body>>> {
    plan_with_options(roles, catalog, raw, max_body, None)
}

/// Checks `raw` against `max_body` and optional validated single-loop steer directive.
pub(crate) fn plan_with_options(
    roles: &JValue,
    catalog: &crate::gateway::Catalog,
    raw: &[u8],
    max_body: usize,
    steer: Option<SteerDirective>,
) -> Result<Plan, Box<Response<Body>>> {
    if raw.len() > max_body {
        return Err(Box::new(error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "invalid_request_error",
            "request_too_large",
            "The request body is too large.",
        )));
    }
    let Ok(Value::Object(input)) = serde_json::from_slice::<Value>(raw) else {
        return Err(Box::new(bad(
            "invalid_json",
            "The body must be a JSON object.",
        )));
    };
    if steer.is_some() {
        check_steer_body_hard_fences(&input)?;
    }
    let requested = resolve_effective_requested_model(&input)?;
    let has_messages = input
        .get("messages")
        .and_then(Value::as_array)
        .is_some_and(|m| !m.is_empty());
    if !has_messages {
        return Err(Box::new(bad(
            "invalid_messages",
            "`messages` must be a non-empty array.",
        )));
    }
    if let Some(messages) = input.get("messages") {
        if !media_is_inline(messages) {
            return Err(Box::new(bad(
                "unsupported_media_url",
                "Media must be sent inline as data: URIs; URLs are never fetched.",
            )));
        }
    }
    if input.get("n").is_some_and(|n| n.as_u64() != Some(1)) {
        return Err(Box::new(bad("unsupported_value", "Only n=1 is supported.")));
    }
    let refuse_provider = |rest: &str| -> Response<Body> {
        if !catalog.providers_allowed {
            return error(
                StatusCode::NOT_FOUND,
                "invalid_request_error",
                "model_not_found",
                "No such model.",
            );
        }
        match crate::gateway::parse_provider_id(rest) {
            Some((row, model))
                if catalog
                    .providers
                    .iter()
                    .any(|(r, m)| r == row && m == model) =>
            {
                error(
                    StatusCode::NOT_IMPLEMENTED,
                    "server_error",
                    "provider_not_served",
                    "Provider models are not available through this endpoint yet.",
                )
            }
            Some(_) => error(
                StatusCode::NOT_FOUND,
                "invalid_request_error",
                "model_not_found",
                "No such model.",
            ),
            None => bad("invalid_model", "That model id is not valid."),
        }
    };
    // Provider ids are hidden from local-only tokens (consistent with /v1/models hiding them): return 404
    // model_not_found without parsing or touching any provider row or the network. For a full `inference`
    // token, a listed id is not served yet (501), a syntactically valid unlisted id is 404 model_not_found,
    // and a malformed id is 400 invalid_model. Nothing here touches the network.
    if !catalog.providers_allowed && crate::gateway::is_provider_ref(&requested) {
        return Err(Box::new(error(
            StatusCode::NOT_FOUND,
            "invalid_request_error",
            "model_not_found",
            "No such model.",
        )));
    }
    if let Some(rest) = requested.strip_prefix("provider:") {
        return Err(Box::new(refuse_provider(rest)));
    }
    let pinned = requested
        .strip_prefix("local:")
        .filter(|n| catalog.served.iter().any(|l| l == n))
        .map(str::to_owned);
    let Some(model) = resolve(roles, &requested).or_else(|| pinned.clone()) else {
        return Err(Box::new(error(
            StatusCode::NOT_FOUND,
            "invalid_request_error",
            "model_not_found",
            "No such model.",
        )));
    };
    // Also reject any role / `auto` target that resolves to `provider:*` (case-insensitive after trim)
    // before any outbound call, so local-only tokens fail closed with 404 model_not_found and full tokens
    // never forward a provider id to the local chat gate.
    if let Some(rest) = crate::gateway::strip_provider_prefix(&model) {
        return Err(Box::new(refuse_provider(rest)));
    }
    if steer.is_some() {
        if value_flags_diary_or_temp(&model) {
            return Err(Box::new(crate::gateway::diary_tainted_refused()));
        }
        if value_targets_novie_live_hermes(&model) {
            return Err(Box::new(novie_live_runtime_refused()));
        }
    }
    let mut out = Map::new();
    for key in ALLOWED {
        if let Some(v) = input.get(*key) {
            out.insert((*key).to_owned(), v.clone());
        }
    }
    // Single-loop mid-thought steering allowlist: `continue_final_message` is ONLY forwarded
    // when validated steer headers select `continue_final_message` AND the body value is
    // strictly `"reasoning_content"`. Without steer headers it is dropped as before.
    match steer {
        Some(SteerDirective {
            mode: SteerMode::ContinueFinalMessage,
        }) => match input.get("continue_final_message") {
            Some(Value::String(s)) if s == STEER_CONTINUE_FIELD => {
                out.insert(
                    "continue_final_message".into(),
                    Value::String(STEER_CONTINUE_FIELD.to_owned()),
                );
            }
            Some(_) => {
                return Err(Box::new(bad(
                    "invalid_continue_final_message",
                    "continue_final_message must strictly equal \"reasoning_content\".",
                )));
            }
            None => {}
        },
        Some(SteerDirective {
            mode: SteerMode::InterruptRestart,
        }) if input.contains_key("continue_final_message") => {
            return Err(Box::new(bad(
                "steer_mode_mismatch",
                "continue_final_message is not allowed with x-noevia-steer-mode \"interrupt_restart\".",
            )));
        }
        Some(SteerDirective {
            mode: SteerMode::InterruptRestart,
        })
        | None => {}
    }
    let mut requested_effort = None;
    if let Some(clean_kwargs) = merge_top_level_wire_kwargs(&input) {
        requested_effort = clean_kwargs
            .get("reasoning_effort")
            .and_then(Value::as_str)
            .map(str::to_owned);
        out.insert("chat_template_kwargs".into(), Value::Object(clean_kwargs));
    }
    let resolved_model = model.clone();
    out.insert("model".into(), Value::String(model));
    let stream = out.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let body = serde_json::to_vec(&Value::Object(out))
        .map_err(|_| Box::new(bad("invalid_json", "The body could not be read.")))?;
    Ok(Plan {
        requested,
        resolved_model,
        stream,
        body,
        requested_effort,
        pinned,
    })
}

/// What the caller sees of an answer (or one stream chunk): `model` is the id it sent, no hidden reasoning, no
/// engine timings. Trusted-local reasoning is NOT exposed here; public/untrusted gateway routes and the
/// single-account Unix model wire always scrub `reasoning_content`, `reasoning`, `timings`, and `system_fingerprint`.
pub fn scrub(v: &mut Value, requested: &str) {
    let Some(obj) = v.as_object_mut() else {
        return;
    };
    if obj.contains_key("model") {
        obj.insert("model".into(), Value::String(requested.to_owned()));
    }
    if obj.contains_key("error") {
        // Whatever the engine said is never passed on.
        *v = json!({"error": {"message": "The model did not answer.", "type": "server_error", "code": "upstream_error"}});
        return;
    }
    obj.remove("timings");
    obj.remove("system_fingerprint");
    if let Some(choices) = obj.get_mut("choices").and_then(Value::as_array_mut) {
        for choice in choices {
            for part in ["message", "delta"] {
                if let Some(m) = choice.get_mut(part).and_then(Value::as_object_mut) {
                    m.remove("reasoning_content");
                    m.remove("reasoning");
                }
            }
        }
    }
}

/// One complete SSE line from the engine, as the caller gets it; `None` drops it. Only comments, blank lines
/// (event ends), `data: [DONE]` and `data:` lines that are JSON pass; `event:`, `id:`, `retry:` and `data:`
/// text that is not JSON are the engine's own and are dropped.
pub fn scrub_line(line: &str, requested: &str) -> Option<String> {
    if line.is_empty() || line.starts_with(':') {
        return Some(line.to_owned());
    }
    let data = line.strip_prefix("data:")?.trim_start();
    if data == "[DONE]" {
        return Some("data: [DONE]".to_owned());
    }
    let mut v = serde_json::from_str::<Value>(data).ok()?;
    scrub(&mut v, requested);
    Some(format!("data: {v}"))
}

/// `(prompt, completion)` token counts in an answer or a stream's last chunk.
fn usage_of(v: &Value) -> (Option<u64>, Option<u64>) {
    let u = v.get("usage");
    (
        u.and_then(|u| u.get("prompt_tokens"))
            .and_then(Value::as_u64),
        u.and_then(|u| u.get("completion_tokens"))
            .and_then(Value::as_u64),
    )
}

fn log_counts(
    stream: bool,
    lane: crate::inference_queue::Lane,
    status: u16,
    usage: (Option<u64>, Option<u64>),
    started: Instant,
) {
    // Counts and class only: never a prompt, an answer, a model, a key or an account.
    eprintln!(
        "[gateway] chat class={} stream={stream} status={status} prompt_tokens={} completion_tokens={} ms={}",
        lane.as_str(),
        usage.0.map_or_else(|| "-".to_owned(), |n| n.to_string()),
        usage.1.map_or_else(|| "-".to_owned(), |n| n.to_string()),
        started.elapsed().as_millis()
    );
}

/// 503 `model_busy`: a swap or the queue took longer than the caller may wait.
pub fn busy(retry_after: u64) -> Response<Body> {
    let mut res = error(
        StatusCode::SERVICE_UNAVAILABLE,
        "server_error",
        "model_busy",
        "The model is busy; try again shortly.",
    );
    if let Ok(v) = HeaderValue::from_str(&retry_after.to_string()) {
        res.headers_mut().insert(header::RETRY_AFTER, v);
    }
    res
}

/// 503 `gateway_not_configured`: the gate refused our lane secret, or none is set.
pub fn not_configured() -> Response<Body> {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "server_error",
        "gateway_not_configured",
        "The endpoint is not available right now.",
    )
}

/// The models the router has in a slot now, by the router's own ids; empty when it cannot be asked (a pin then needs
/// the allow-swap grant: closed, never open). One short read of the engine's own listing, nothing else.
async fn loaded_models(app: &App) -> std::collections::HashSet<String> {
    let Some(router) = app.config.maint.router.as_ref() else {
        return Default::default();
    };
    let Ok(Ok(reply)) = tokio::time::timeout(Duration::from_secs(5), router.models(None)).await
    else {
        return Default::default();
    };
    let mut out = std::collections::HashSet::new();
    if let Some(rows) = crate::model_maint::router::rows(&reply.body) {
        for row in rows {
            let state = row
                .get("status")
                .and_then(|s| s.get("value"))
                .and_then(Value::as_str);
            if matches!(state, Some("loaded" | "sleeping")) {
                if let Some(id) = row.get("id").and_then(Value::as_str) {
                    out.insert(id.to_owned());
                }
            }
        }
    }
    out
}

/// Fetch and cache `EffortCaps` from `GET /props?model=<id>&autoload=false` ONLY when `model`
/// is already loaded, bounded by `min(1 s, budget)`, with 60 s negative caching on failure.
async fn fetch_effort_caps(
    app: &App,
    model: &str,
    known_loaded: Option<&std::collections::HashSet<String>>,
    budget: Duration,
) -> Option<chat_template_caps::reasoning_effort::EffortCaps> {
    use chat_template_caps::reasoning_effort::{encode_query_component, CacheLookup, EffortCaps};

    match app.gateway.effort_caps.lookup(model) {
        CacheLookup::Hit(cached) => return Some(cached),
        CacheLookup::NegativeHit => return None,
        CacheLookup::Miss => {}
    }
    let cap_budget = budget.min(Duration::from_secs(1));
    if cap_budget.is_zero() {
        return None;
    }
    let started = Instant::now();
    // Check loaded state BEFORE negative-caching so an unloaded model is never negative-cached.
    let is_loaded = match known_loaded {
        Some(set) => set.contains(model),
        None => match tokio::time::timeout(cap_budget, loaded_models(app)).await {
            Ok(set) => set.contains(model),
            Err(_) => return None,
        },
    };
    if !is_loaded {
        return None;
    }
    let remaining = cap_budget.saturating_sub(started.elapsed());
    if remaining.is_zero() {
        return None;
    }
    let probe = async {
        let router = app.config.maint.router.as_ref()?;
        let path = format!(
            "/props?model={}&autoload=false",
            encode_query_component(model)
        );
        let reply = router.get(&path, None, remaining).await.ok()?;
        if !(200..300).contains(&reply.status) {
            return None;
        }
        EffortCaps::from_props_json(reply.body.as_ref()?)
    };
    match tokio::time::timeout(remaining, probe).await {
        Ok(Some(caps)) => {
            app.gateway
                .effort_caps
                .insert(model.to_owned(), caps.clone());
            Some(caps)
        }
        _ => {
            app.gateway.effort_caps.insert_negative(model.to_owned());
            None
        }
    }
}

async fn read_error_prefix(mut response: reqwest::Response) -> Vec<u8> {
    let cap = chat_template_caps::reasoning_effort::MAX_ERROR_SNIFF;
    let mut out = Vec::new();
    while out.len() < cap {
        match response.chunk().await {
            Ok(Some(c)) => {
                let take = (cap - out.len()).min(c.len());
                if let Some(slice) = c.get(..take) {
                    out.extend_from_slice(slice);
                }
            }
            _ => break,
        }
    }
    out
}

fn attach_effort_header(res: &mut Response<Body>, effort_header: Option<&str>) {
    if let Some(val) = effort_header {
        if let Ok(hv) = HeaderValue::from_str(val) {
            res.headers_mut().insert(
                header::HeaderName::from_static(
                    chat_template_caps::reasoning_effort::EFFORT_HEADER,
                ),
                hv,
            );
        }
    }
}

/// 503 `model_not_loaded`: a `local:` pin names a model that is not loaded; the ids that are loaded are listed.
pub fn not_loaded(loaded: &[String]) -> Response<Body> {
    let mut res = crate::reply::json(
        StatusCode::SERVICE_UNAVAILABLE,
        &json!({"error": {
            "message": "That model is not loaded right now. Use a loaded model, or a role.",
            "type": "server_error",
            "code": "model_not_loaded",
            "loaded": loaded,
        }}),
        true,
    );
    if let Ok(v) = HeaderValue::from_str("30") {
        res.headers_mut().insert(header::RETRY_AFTER, v);
    }
    res
}

fn gate_refusal_code(headers: &reqwest::header::HeaderMap) -> Option<&str> {
    headers
        .get("x-noevia-gate-refusal")
        .and_then(|v| v.to_str().ok())
}

fn attach_rerouted_header(res: &mut Response<Body>, rerouted: bool) {
    if rerouted {
        res.headers_mut().insert(
            header::HeaderName::from_static("x-noevia-rerouted"),
            HeaderValue::from_static("true"),
        );
    }
}

/// What an engine refusal becomes for the caller: no engine text, no model name.
fn refused(status: u16, gate_code: Option<&str>) -> Response<Body> {
    if gate_code == Some("automated_load_denied") {
        return not_loaded(&[]);
    }
    match status {
        429 | 503 => busy(30),
        401 | 403 => not_configured(),
        400..=499 => bad("upstream_rejected", "The model rejected the request."),
        _ => error(
            StatusCode::BAD_GATEWAY,
            "server_error",
            "upstream_error",
            "The model did not answer.",
        ),
    }
}

/// Requests each account has in flight (a stream counts until it ends).
#[derive(Default)]
pub struct Live(Mutex<HashMap<String, u32>>);

/// Held for the life of one request; gives the account's slot back when dropped.
pub struct Slot {
    live: Arc<Live>,
    account: String,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut m) = self.live.0.lock() {
            if let Some(n) = m.get_mut(&self.account) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    m.remove(&self.account);
                }
            }
        }
    }
}

/// The account's running-request slot, `None` at its cap (shared by chat and embeddings).
pub(crate) fn acquire_slot(app: &App, account: &str) -> Option<Slot> {
    acquire(&app.gateway.live, account, app.config.gateway_streams)
}

/// An account's slot, or `None` at its cap. A poisoned table also says `None`: closed, never open.
fn acquire(live: &Arc<Live>, account: &str, cap: u32) -> Option<Slot> {
    let mut m = live.0.lock().ok()?;
    let n = m.entry(account.to_owned()).or_insert(0);
    if *n >= cap {
        return None;
    }
    *n += 1;
    Some(Slot {
        live: Arc::clone(live),
        account: account.to_owned(),
    })
}

pub(crate) fn too_many_streams() -> Response<Body> {
    error(
        StatusCode::TOO_MANY_REQUESTS,
        "rate_limit_error",
        "rate_limit_exceeded",
        "Too many requests are running for this account; wait for one to end.",
    )
}

fn json_reply(status: StatusCode, body: &Value) -> Response<Body> {
    crate::reply::json(status, body, true)
}

/// The chat call: `info` is the checked token, `roles` its account's roles, `raw` the request body.
#[allow(clippy::too_many_arguments)]
pub async fn chat(
    app: &Arc<App>,
    account: &str,
    roles: &JValue,
    catalog: &crate::gateway::Catalog,
    swap: bool,
    allow_above_high: bool,
    lane: crate::inference_queue::Lane,
    diary_tainted: bool,
    raw: &Bytes,
) -> Response<Body> {
    chat_with_max_body(
        app,
        account,
        roles,
        catalog,
        swap,
        allow_above_high,
        lane,
        diary_tainted,
        MAX_BODY,
        raw,
    )
    .await
}

/// Internal chat entry point allowing the Unix-domain T3 model wire to specify its 16 MiB cap.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn chat_with_max_body(
    app: &Arc<App>,
    account: &str,
    roles: &JValue,
    catalog: &crate::gateway::Catalog,
    swap: bool,
    allow_above_high: bool,
    lane: crate::inference_queue::Lane,
    diary_tainted: bool,
    max_body: usize,
    raw: &Bytes,
) -> Response<Body> {
    chat_with_max_body_and_steer(
        app,
        account,
        roles,
        catalog,
        swap,
        allow_above_high,
        lane,
        diary_tainted,
        max_body,
        None,
        raw,
    )
    .await
}

/// Internal chat entry point with optional validated single-loop steering directive.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn chat_with_max_body_and_steer(
    app: &Arc<App>,
    account: &str,
    roles: &JValue,
    catalog: &crate::gateway::Catalog,
    swap: bool,
    allow_above_high: bool,
    lane: crate::inference_queue::Lane,
    diary_tainted: bool,
    max_body: usize,
    steer: Option<SteerDirective>,
    raw: &Bytes,
) -> Response<Body> {
    // Hard fence: Diary-tainted requests are Stop-only and can never steer, even on a local gate.
    if diary_tainted && steer.is_some() {
        return crate::gateway::diary_tainted_refused();
    }
    let started = Instant::now();
    let mut plan = match plan_with_options(roles, catalog, raw, max_body, steer) {
        Ok(p) => p,
        Err(refusal) => return *refusal,
    };
    let Some(gate) = app.config.maint.gate.clone() else {
        return unavailable();
    };
    // Dispatch-time credential taint enforcement: classify BOTH the deployment's default row AND
    // the resolved dispatch upstream URL (`gate.base()`) via `provider_egress` op 1 AND op 7.
    if diary_tainted {
        let (ref def_id, ref def_row) = app.config.default_provider_row;
        let resolved_ok = crate::hermes_diary_bridge::verify_upstream_row_local(def_row, def_id)
            .is_ok()
            && crate::hermes_diary_bridge::verify_upstream_url_local(gate.base(), def_id).is_ok();
        if !resolved_ok {
            return crate::gateway::diary_tainted_refused();
        }
    }
    // A pin may not make the engine swap models (it flushes the owner's cache and takes a minute or two): it must
    // name a model that is loaded now, unless the token holds the allow-swap grant (default off).
    let mut known_loaded: Option<std::collections::HashSet<String>> = None;
    if let (Some(model), false) = (plan.pinned.as_deref(), swap) {
        let loaded = loaded_models(app).await;
        if !loaded.contains(model) {
            let mut alt: Vec<String> = catalog
                .served
                .iter()
                .filter(|n| loaded.contains(*n))
                .map(|n| format!("local:{n}"))
                .collect();
            alt.sort();
            log_counts(plan.stream, lane, 503, (None, None), started);
            return not_loaded(&alt);
        }
        known_loaded = Some(loaded);
    }
    // Never go out without the required lane's own secret: the gate would otherwise downgrade the
    // request to its default class (`background`) instead of honouring `user` or `agent`.
    if !gate.has_lane_token(lane) {
        log_counts(plan.stream, lane, 503, (None, None), started);
        return not_configured();
    }
    let Some(slot) = acquire(&app.gateway.live, account, app.config.gateway_streams) else {
        return too_many_streams();
    };
    let max_wait = Duration::from_secs(app.config.gateway_max_wait_s);
    let mut can_retry_400 = true;
    let mut effort_header: Option<String> = None;
    let mut effective_requested = plan.requested_effort.clone();
    if let Some(ref req_effort) = plan.requested_effort {
        if let Ok(mut body_val) = serde_json::from_slice::<Value>(&plan.body) {
            let probe_budget = max_wait.saturating_sub(started.elapsed());
            if let Some(caps) = fetch_effort_caps(
                app,
                &plan.resolved_model,
                known_loaded.as_ref(),
                probe_budget,
            )
            .await
            {
                can_retry_400 = caps.partial;
                if let Some(rw) =
                    chat_template_caps::reasoning_effort::rewrite_chat_template_kwargs_effort(
                        &mut body_val,
                        &caps,
                        allow_above_high,
                    )
                {
                    if rw.mapped.was_changed() {
                        eprintln!(
                            "[gateway] reasoning_effort_remapped model={} requested={} applied={}",
                            plan.resolved_model,
                            rw.requested,
                            rw.mapped.header_value()
                        );
                    }
                    effective_requested = rw.mapped.applied_str().map(str::to_owned);
                    effort_header = Some(rw.mapped.header_value().to_owned());
                    if let Ok(bytes) = serde_json::to_vec(&body_val) {
                        plan.body = bytes;
                    }
                }
            } else {
                let clamped = chat_template_caps::reasoning_effort::clamp_without_caps(
                    req_effort,
                    allow_above_high,
                );
                if let chat_template_caps::reasoning_effort::MappedEffort::Keep(ref norm) = clamped
                {
                    if norm != req_effort {
                        if let Some(kwargs) = body_val
                            .get_mut("chat_template_kwargs")
                            .and_then(Value::as_object_mut)
                        {
                            kwargs
                                .insert("reasoning_effort".to_owned(), Value::String(norm.clone()));
                        }
                        effective_requested = Some(norm.clone());
                        if let Ok(bytes) = serde_json::to_vec(&body_val) {
                            plan.body = bytes;
                        }
                    }
                } else if let chat_template_caps::reasoning_effort::MappedEffort::Remapped(
                    ref new_lvl,
                ) = clamped
                {
                    if let Some(kwargs) = body_val
                        .get_mut("chat_template_kwargs")
                        .and_then(Value::as_object_mut)
                    {
                        kwargs.insert(
                            "reasoning_effort".to_owned(),
                            Value::String(new_lvl.clone()),
                        );
                    }
                    eprintln!(
                        "[gateway] reasoning_effort_remapped model={} requested={} applied={}",
                        plan.resolved_model, req_effort, new_lvl
                    );
                    effective_requested = Some(new_lvl.clone());
                    if let Ok(bytes) = serde_json::to_vec(&body_val) {
                        plan.body = bytes;
                    }
                }
                effort_header = Some(clamped.header_value().to_owned());
            }
        }
    }

    let ticket = crate::inference_queue::new_ticket();
    if plan.stream {
        return stream(
            app,
            gate,
            plan,
            allow_above_high,
            can_retry_400,
            effective_requested,
            effort_header,
            lane,
            ticket,
            slot,
            started,
        );
    }
    let call = gate.chat_completions(plan.body.clone(), lane, &ticket);
    let mut response = match tokio::time::timeout(max_wait, call).await {
        Err(_) => {
            log_counts(false, lane, 503, (None, None), started);
            return busy(30);
        }
        Ok(Err(_)) => return error_after_log(false, lane, 502, started),
        Ok(Ok(r)) => r,
    };
    let mut status = response.status().as_u16();
    // Defensive fallback if an upstream rejects chat_template_kwargs.reasoning_effort with
    // "supported levels:" when /props was unavailable or partial.
    if can_retry_400 && status == StatusCode::BAD_REQUEST.as_u16() {
        if let Some(ref eff_req) = effective_requested {
            let remaining = max_wait.saturating_sub(started.elapsed());
            let err_prefix = tokio::time::timeout(
                remaining.min(Duration::from_secs(5)),
                read_error_prefix(response),
            )
            .await
            .unwrap_or_default();
            if let Some(parsed_caps) =
                chat_template_caps::reasoning_effort::EffortCaps::from_supported_levels_error(
                    &err_prefix,
                    eff_req,
                )
            {
                let parsed_caps = app
                    .gateway
                    .effort_caps
                    .merge_partial(plan.resolved_model.clone(), parsed_caps);
                if let Ok(mut body_val) = serde_json::from_slice::<Value>(&plan.body) {
                    if let Some(rw) =
                        chat_template_caps::reasoning_effort::rewrite_chat_template_kwargs_effort(
                            &mut body_val,
                            &parsed_caps,
                            allow_above_high,
                        )
                    {
                        eprintln!(
                            "[gateway] reasoning_effort_remapped model={} requested={} applied={}",
                            plan.resolved_model,
                            eff_req,
                            rw.mapped.header_value()
                        );
                        effort_header = Some(rw.mapped.header_value().to_owned());
                    }
                    if let Ok(retry_body) = serde_json::to_vec(&body_val) {
                        let retry_ticket = crate::inference_queue::new_ticket();
                        let remaining = max_wait.saturating_sub(started.elapsed());
                        let retry_call = gate.chat_completions(retry_body, lane, &retry_ticket);
                        response = match tokio::time::timeout(remaining, retry_call).await {
                            Err(_) => {
                                log_counts(false, lane, 503, (None, None), started);
                                return busy(30);
                            }
                            Ok(Err(_)) => return error_after_log(false, lane, 502, started),
                            Ok(Ok(r)) => r,
                        };
                        status = response.status().as_u16();
                    } else {
                        log_counts(false, lane, status, (None, None), started);
                        return refused(status, None);
                    }
                } else {
                    log_counts(false, lane, status, (None, None), started);
                    return refused(status, None);
                }
            } else {
                log_counts(false, lane, status, (None, None), started);
                return refused(status, None);
            }
        }
    }
    if !(200..300).contains(&status) {
        let code = gate_refusal_code(response.headers()).map(str::to_owned);
        log_counts(false, lane, status, (None, None), started);
        return refused(status, code.as_deref());
    }
    let rerouted = response
        .headers()
        .get("x-noevia-rerouted")
        .and_then(|v| v.to_str().ok())
        == Some("true");
    let remaining = max_wait.saturating_sub(started.elapsed());
    let bytes = match tokio::time::timeout(remaining, read_all(response)).await {
        Ok(Some(b)) => b,
        Ok(None) => return error_after_log(false, lane, 502, started),
        Err(_) => {
            log_counts(false, lane, 503, (None, None), started);
            return busy(30);
        }
    };
    drop(slot);
    let Ok(mut answer) = serde_json::from_slice::<Value>(&bytes) else {
        return error_after_log(false, lane, 502, started);
    };
    let usage = usage_of(&answer);
    scrub(&mut answer, &plan.requested);
    log_counts(false, lane, 200, usage, started);
    let mut reply = json_reply(StatusCode::OK, &answer);
    attach_effort_header(&mut reply, effort_header.as_deref());
    attach_rerouted_header(&mut reply, rerouted);
    reply
}

fn error_after_log(
    stream: bool,
    lane: crate::inference_queue::Lane,
    status: u16,
    started: Instant,
) -> Response<Body> {
    log_counts(stream, lane, status, (None, None), started);
    error(
        StatusCode::BAD_GATEWAY,
        "server_error",
        "upstream_error",
        "The model did not answer.",
    )
}

async fn read_all(mut response: reqwest::Response) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(c)) => {
                if out.len().saturating_add(c.len()) > MAX_REPLY {
                    return None;
                }
                out.extend_from_slice(&c);
            }
            Ok(None) => return Some(out),
            Err(_) => return None,
        }
    }
}

/// Longest a send to a caller that does not read may block before the stream is dropped.
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest one SSE line (and so one buffered partial line) may be.
const MAX_LINE: usize = 1024 * 1024;

/// Sends `b` to the caller; `false` when the caller is gone or does not read within `limit`.
async fn emit(tx: &tokio::sync::mpsc::Sender<Bytes>, b: Bytes, limit: Duration) -> bool {
    matches!(tokio::time::timeout(limit, tx.send(b)).await, Ok(Ok(())))
}

/// The error event and the end of a stream that failed; every path out of the task goes through here or returns
/// because the caller left.
async fn finish_with(
    tx: &tokio::sync::mpsc::Sender<Bytes>,
    code: &str,
    message: &str,
    retry_after: Option<u64>,
) {
    let _ = emit(tx, error_event(code, message, retry_after), SEND_TIMEOUT).await;
    let _ = emit(tx, Bytes::from_static(b"data: [DONE]\n\n"), SEND_TIMEOUT).await;
}

/// A streaming answer: the 200 and a `: keep-alive` comment every keep-alive period go out at once, so the caller
/// does not time out while the request waits for a swap or the queue; then the engine's chunks follow, scrubbed.
/// Three clocks end it: `max_wait` (until the engine answers), `idle` (silence from the engine) and `total` (the
/// whole stream). The account slot and the gate's place are released on every exit: the task owns them.
#[allow(clippy::too_many_arguments)]
fn stream(
    app: &Arc<App>,
    gate: Arc<crate::model_maint::gate::Gate>,
    plan: Plan,
    allow_above_high: bool,
    can_retry_400: bool,
    effective_requested: Option<String>,
    effort_header: Option<String>,
    lane: crate::inference_queue::Lane,
    ticket: String,
    slot: Slot,
    started: Instant,
) -> Response<Body> {
    let keepalive = Duration::from_millis(app.config.gateway_keepalive_ms);
    let max_wait = Duration::from_secs(app.config.gateway_max_wait_s);
    let idle = Duration::from_secs(app.config.gateway_idle_s);
    let total = Duration::from_secs(app.config.gateway_total_s);
    let app_clone = Arc::clone(app);
    let (tx, rx) = tokio::sync::mpsc::channel::<Bytes>(32);
    crate::egress::spawn_in_context(async move {
        let _slot = slot;
        let end = tokio::time::Instant::now() + total;
        let wait_end = tokio::time::Instant::now() + max_wait.min(total);
        let call = gate.chat_completions(plan.body.clone(), lane, &ticket);
        tokio::pin!(call);
        let mut tick = tokio::time::interval(keepalive);
        tick.tick().await;
        let response = loop {
            tokio::select! {
                r = &mut call => break r,
                _ = tick.tick() => {
                    // The caller left or does not read: dropping the call frees its place in the queue.
                    if !emit(&tx, Bytes::from_static(b": keep-alive\n\n"), SEND_TIMEOUT).await {
                        return;
                    }
                }
                _ = tokio::time::sleep_until(wait_end) => {
                    log_counts(true, lane, 503, (None, None), started);
                    finish_with(&tx, "model_busy", "The model is busy; try again shortly.", Some(30)).await;
                    return;
                }
            }
        };
        let response = match response {
            Ok(r) if can_retry_400 && r.status() == StatusCode::BAD_REQUEST => {
                if let Some(ref eff_req) = effective_requested {
                    let sniff_end =
                        wait_end.min(tokio::time::Instant::now() + Duration::from_secs(5));
                    let sniff = read_error_prefix(r);
                    tokio::pin!(sniff);
                    let err_prefix = loop {
                        tokio::select! {
                            bytes = &mut sniff => break bytes,
                            _ = tick.tick() => {
                                if !emit(&tx, Bytes::from_static(b": keep-alive\n\n"), SEND_TIMEOUT).await {
                                    return;
                                }
                            }
                            _ = tokio::time::sleep_until(sniff_end) => break Vec::new(),
                        }
                    };
                    if let Some(parsed_caps) =
                        chat_template_caps::reasoning_effort::EffortCaps::from_supported_levels_error(
                            &err_prefix,
                            eff_req,
                        )
                    {
                        let parsed_caps = app_clone
                            .gateway
                            .effort_caps
                            .merge_partial(plan.resolved_model.clone(), parsed_caps);
                        if let Ok(mut body_val) = serde_json::from_slice::<Value>(&plan.body) {
                            if let Some(rw) =
                                chat_template_caps::reasoning_effort::rewrite_chat_template_kwargs_effort(
                                    &mut body_val,
                                    &parsed_caps,
                                    allow_above_high,
                                )
                            {
                                eprintln!("[gateway] reasoning_effort_remapped model={} requested={} applied={}", plan.resolved_model, eff_req, rw.mapped.header_value());
                            }
                            if let Ok(retry_body) = serde_json::to_vec(&body_val) {
                                let retry_ticket = crate::inference_queue::new_ticket();
                                let retry_call =
                                    gate.chat_completions(retry_body, lane, &retry_ticket);
                                tokio::pin!(retry_call);
                                loop {
                                    tokio::select! {
                                        r2 = &mut retry_call => break r2,
                                        _ = tick.tick() => {
                                            if !emit(&tx, Bytes::from_static(b": keep-alive\n\n"), SEND_TIMEOUT).await {
                                                return;
                                            }
                                        }
                                        _ = tokio::time::sleep_until(wait_end) => {
                                            log_counts(true, lane, 503, (None, None), started);
                                            finish_with(&tx, "model_busy", "The model is busy; try again shortly.", Some(30)).await;
                                            return;
                                        }
                                    }
                                }
                            } else {
                                log_counts(true, lane, 400, (None, None), started);
                                finish_with(&tx, "upstream_error", "The model did not answer.", None).await;
                                return;
                            }
                        } else {
                            log_counts(true, lane, 400, (None, None), started);
                            finish_with(&tx, "upstream_error", "The model did not answer.", None).await;
                            return;
                        }
                    } else {
                        log_counts(true, lane, 400, (None, None), started);
                        finish_with(&tx, "upstream_error", "The model did not answer.", None).await;
                        return;
                    }
                } else {
                    Ok(r)
                }
            }
            other => other,
        };
        let mut response = match response {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                let status = r.status().as_u16();
                let gate_code = gate_refusal_code(r.headers()).map(str::to_owned);
                log_counts(true, lane, status, (None, None), started);
                if gate_code.as_deref() == Some("automated_load_denied") {
                    finish_with(
                        &tx,
                        "model_not_loaded",
                        "That model is not loaded right now. Use a loaded model, or a role.",
                        Some(30),
                    )
                    .await;
                    return;
                }
                match status {
                    429 | 503 => {
                        finish_with(
                            &tx,
                            "model_busy",
                            "The model is busy; try again shortly.",
                            Some(30),
                        )
                        .await;
                    }
                    401 | 403 => {
                        finish_with(
                            &tx,
                            "gateway_not_configured",
                            "The endpoint is not available right now.",
                            None,
                        )
                        .await;
                    }
                    _ => {
                        finish_with(&tx, "upstream_error", "The model did not answer.", None).await
                    }
                }
                return;
            }
            Err(_) => {
                log_counts(true, lane, 502, (None, None), started);
                finish_with(&tx, "upstream_error", "The model did not answer.", None).await;
                return;
            }
        };
        let mut pending: Vec<u8> = Vec::new();
        let mut usage = (None, None);
        let mut last = tokio::time::Instant::now();
        loop {
            let stop = (last + idle).min(end);
            let chunk = tokio::select! {
                c = response.chunk() => c,
                // Quiet while the model thinks: keep the caller's connection alive.
                _ = tick.tick() => {
                    if !emit(&tx, Bytes::from_static(b": keep-alive\n\n"), SEND_TIMEOUT).await {
                        return;
                    }
                    continue;
                }
                _ = tokio::time::sleep_until(stop) => {
                    log_counts(true, lane, 504, usage, started);
                    finish_with(&tx, "upstream_timeout", "The model stopped answering.", None).await;
                    return;
                }
            };
            match chunk {
                Ok(Some(c)) => {
                    last = tokio::time::Instant::now();
                    pending.extend_from_slice(&c);
                    while let Some(at) = pending.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = pending.drain(..=at).collect();
                        let text = String::from_utf8_lossy(&line);
                        let text = text.trim_end_matches(['\r', '\n']);
                        if let Some(data) = text.strip_prefix("data:") {
                            if let Ok(v) = serde_json::from_str::<Value>(data.trim_start()) {
                                let u = usage_of(&v);
                                if u.0.is_some() || u.1.is_some() {
                                    usage = u;
                                }
                            }
                        }
                        if let Some(out) = scrub_line(text, &plan.requested) {
                            if !emit(&tx, Bytes::from(format!("{out}\n")), SEND_TIMEOUT).await {
                                return;
                            }
                        }
                    }
                    if pending.len() > MAX_LINE {
                        log_counts(true, lane, 502, usage, started);
                        finish_with(&tx, "upstream_error", "The model did not answer.", None).await;
                        return;
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    log_counts(true, lane, 502, usage, started);
                    finish_with(&tx, "upstream_error", "The model stopped answering.", None).await;
                    return;
                }
            }
        }
        log_counts(true, lane, 200, usage, started);
    });
    let body = Body::from_stream(futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|b| (Ok::<Bytes, std::io::Error>(b), rx))
    }));
    let mut res = Response::new(body);
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    attach_effort_header(&mut res, effort_header.as_deref());
    res
}

fn error_event(code: &str, message: &str, retry_after: Option<u64>) -> Bytes {
    let mut e = json!({"message": message, "type": "server_error", "code": code});
    if let (Some(n), Some(o)) = (retry_after, e.as_object_mut()) {
        o.insert("retry_after".into(), json!(n));
    }
    Bytes::from(format!("data: {}\n\n", json!({ "error": e })))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use crate::gateway::Catalog;

    fn roles() -> JValue {
        JValue::Obj(vec![
            ("fast".into(), JValue::from("qa-fast-real")),
            ("smart".into(), JValue::from("qa-smart-real")),
            ("code".into(), JValue::from("")),
        ])
    }

    fn body(v: Value) -> Vec<u8> {
        serde_json::to_vec(&v).unwrap()
    }

    #[test]
    fn noevia_role_slugs_resolve_identically_to_bare_roles() {
        let full_roles = JValue::Obj(vec![
            ("fast".into(), JValue::from("qa-fast-real")),
            ("smart".into(), JValue::from("qa-smart-real")),
            ("code".into(), JValue::from("qa-code-real")),
            ("creative".into(), JValue::from("qa-creative-real")),
            ("vision".into(), JValue::from("qa-vision-real")),
        ]);
        for role in ["auto", "fast", "smart", "code", "creative", "vision"] {
            let slug = format!("noevia/{role}");
            let bare = resolve(&full_roles, role);
            assert!(bare.is_some(), "expected bare role {role} to resolve");
            assert_eq!(
                resolve(&full_roles, &slug),
                bare,
                "expected {slug} to match {role}"
            );
        }
        // `auto` fallback order and empty-roles behavior match bare `auto`.
        let fallback_roles = JValue::Obj(vec![("fast".into(), JValue::from("qa-fast-real"))]);
        assert_eq!(
            resolve(&fallback_roles, "noevia/auto").as_deref(),
            Some("qa-fast-real")
        );
        assert_eq!(resolve(&JValue::Obj(vec![]), "noevia/auto"), None);
    }

    #[test]
    fn unknown_or_malformed_noevia_slugs_are_rejected() {
        let full_roles = JValue::Obj(vec![
            ("fast".into(), JValue::from("qa-fast-real")),
            ("smart".into(), JValue::from("qa-smart-real")),
            ("code".into(), JValue::from("qa-code-real")),
            ("creative".into(), JValue::from("qa-creative-real")),
            ("vision".into(), JValue::from("qa-vision-real")),
        ]);
        for bad in [
            "noevia/unknown",
            "noevia/diary",
            "noevia/",
            "noevia/AUTO",
            "noevia/../fast",
            "noevia/local:qwen",
            "noevia/provider:qa-row/qa-model",
            " noevia/auto",
            "noevia/auto ",
            "NOEVIA/auto",
            "noevia/auto/extra",
        ] {
            assert_eq!(resolve(&full_roles, bad), None, "expected None for {bad:?}");
        }
    }

    #[test]
    fn plan_accepts_noevia_role_slugs_and_rejects_unknown_noevia_slugs() {
        let full_roles = JValue::Obj(vec![
            ("fast".into(), JValue::from("qa-fast-real")),
            ("smart".into(), JValue::from("qa-smart-real")),
            ("code".into(), JValue::from("qa-code-real")),
            ("creative".into(), JValue::from("qa-creative-real")),
            ("vision".into(), JValue::from("qa-vision-real")),
        ]);
        let catalog = Catalog {
            served: vec!["qwen".to_owned()],
            ..Default::default()
        };
        let p_auto = plan(
            &full_roles,
            &catalog,
            &body(json!({
                "model": "noevia/auto",
                "messages": [{"role": "user", "content": "hi"}],
                "chat_template_kwargs": {"reasoning_effort": "low"}
            })),
        )
        .unwrap();
        assert_eq!(p_auto.requested, "noevia/auto");
        assert_eq!(p_auto.resolved_model, "qa-smart-real");
        assert!(p_auto.pinned.is_none());
        assert_eq!(p_auto.requested_effort.as_deref(), Some("low"));
        let sent_auto: Value = serde_json::from_slice(&p_auto.body).unwrap();
        assert_eq!(sent_auto["model"], "qa-smart-real");
        let mut reply = json!({"model": "qa-smart-real", "choices": []});
        scrub(&mut reply, &p_auto.requested);
        assert_eq!(reply["model"], "noevia/auto");

        // `noevia/vision` preserves inline image routing and non-pinned behavior.
        let p_vision = plan(
            &full_roles,
            &catalog,
            &body(json!({
                "model": "noevia/vision",
                "messages": [{"role": "user", "content": [
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}
                ]}]
            })),
        )
        .unwrap();
        assert_eq!(p_vision.requested, "noevia/vision");
        assert_eq!(p_vision.resolved_model, "qa-vision-real");
        assert!(p_vision.pinned.is_none());
        let sent_vision: Value = serde_json::from_slice(&p_vision.body).unwrap();
        assert_eq!(sent_vision["model"], "qa-vision-real");

        // Non-inline image URL is still refused for `noevia/vision`.
        assert_eq!(
            plan(
                &full_roles,
                &catalog,
                &body(json!({
                    "model": "noevia/vision",
                    "messages": [{"role": "user", "content": [
                        {"type": "image_url", "image_url": {"url": "https://qa.example/x.png"}}
                    ]}]
                })),
            )
            .unwrap_err()
            .status()
            .as_u16(),
            400
        );

        // Unknown/malformed `noevia/*` slugs fail closed with 404 model_not_found.
        let m = json!([{"role": "user", "content": "hi"}]);
        for bad in [
            "noevia/unknown",
            "noevia/diary",
            "noevia/",
            "noevia/AUTO",
            "noevia/../fast",
            "noevia/local:qwen",
        ] {
            let err = plan(
                &full_roles,
                &catalog,
                &body(json!({"model": bad, "messages": m})),
            )
            .unwrap_err();
            assert_eq!(err.status().as_u16(), 404, "{bad}");
        }

        // Provider-backed role via `noevia/auto` / `noevia/smart` is still blocked before outbound.
        let provider_roles = JValue::Obj(vec![("smart".into(), JValue::from("provider:qa-row/m"))]);
        let local_catalog = Catalog::default();
        for slug in ["noevia/auto", "noevia/smart"] {
            assert_eq!(
                plan(
                    &provider_roles,
                    &local_catalog,
                    &body(json!({"model": slug, "messages": m})),
                )
                .unwrap_err()
                .status()
                .as_u16(),
                404,
                "{slug}"
            );
        }
        let full_catalog = Catalog {
            providers: vec![("qa-row".into(), "m".into())],
            providers_allowed: true,
            ..Default::default()
        };
        for slug in ["noevia/auto", "noevia/smart"] {
            assert_eq!(
                plan(
                    &provider_roles,
                    &full_catalog,
                    &body(json!({"model": slug, "messages": m})),
                )
                .unwrap_err()
                .status()
                .as_u16(),
                501,
                "{slug}"
            );
        }
    }

    #[test]
    fn auto_and_roles_resolve_to_the_configured_model_only() {
        let r = roles();
        assert_eq!(resolve(&r, "auto").as_deref(), Some("qa-smart-real"));
        assert_eq!(resolve(&r, "fast").as_deref(), Some("qa-fast-real"));
        assert_eq!(resolve(&r, "code"), None);
        assert_eq!(resolve(&r, "creative"), None);
        // A real model name is not an id (the full list comes later).
        assert_eq!(resolve(&r, "qa-fast-real"), None);
        assert_eq!(resolve(&JValue::Obj(vec![]), "auto"), None);
    }

    #[test]
    fn the_body_is_allow_listed_and_the_model_is_swapped() {
        let p = plan(
            &roles(),
            &Catalog::default(),
            &body(json!({
                "model": "auto", "messages": [{"role": "user", "content": "hi"}],
                "user": "someone", "x-evil": 1, "temperature": 0.2, "stream": true,
                "tools": [{"type": "function", "function": {"name": "f"}}],
                "chat_template_kwargs": {"enable_thinking": true, "evil_kwarg": "x"}, "n": 1
            })),
        )
        .unwrap();
        assert_eq!(p.requested, "auto");
        assert!(p.stream);
        let sent: Value = serde_json::from_slice(&p.body).unwrap();
        assert_eq!(sent["model"], "qa-smart-real");
        assert_eq!(sent["temperature"], 0.2);
        assert!(sent["tools"].is_array());
        assert_eq!(
            sent["chat_template_kwargs"],
            json!({"enable_thinking": true})
        );
        for dropped in ["user", "x-evil", "n"] {
            assert!(sent.get(dropped).is_none(), "{dropped}");
        }
    }

    #[test]
    fn bad_requests_are_refused_before_the_gate() {
        let m = json!([{"role": "user", "content": "x"}]);
        let status = |v: Value| {
            plan(&roles(), &Catalog::default(), &body(v))
                .unwrap_err()
                .status()
                .as_u16()
        };
        assert_eq!(status(json!({"messages": m})), 400);
        assert_eq!(status(json!({"model": "auto"})), 400);
        assert_eq!(status(json!({"model": "auto", "messages": []})), 400);
        assert_eq!(status(json!({"model": "auto", "messages": m, "n": 2})), 400);
        assert_eq!(status(json!({"model": "nope", "messages": m})), 404);
        assert_eq!(
            plan(&roles(), &Catalog::default(), b"[1]")
                .unwrap_err()
                .status()
                .as_u16(),
            400
        );
        assert_eq!(
            plan(&roles(), &Catalog::default(), b"not json")
                .unwrap_err()
                .status()
                .as_u16(),
            400
        );
        let big = vec![b' '; MAX_BODY + 1];
        assert_eq!(
            plan(&roles(), &Catalog::default(), &big)
                .unwrap_err()
                .status()
                .as_u16(),
            413
        );
    }

    #[test]
    fn an_answer_shows_the_callers_model_and_no_hidden_reasoning_or_timings() {
        let mut v = json!({
            "model": "qa-smart-real", "system_fingerprint": "b1", "timings": {"cache_n": 1},
            "choices": [{"message": {"content": "ok", "reasoning_content": "hmm"}}],
            "usage": {"prompt_tokens": 3, "completion_tokens": 2}
        });
        scrub(&mut v, "auto");
        assert_eq!(v["model"], "auto");
        assert!(v.get("timings").is_none() && v.get("system_fingerprint").is_none());
        assert!(v["choices"][0]["message"]
            .get("reasoning_content")
            .is_none());
        assert_eq!(usage_of(&v), (Some(3), Some(2)));
        let line = scrub_line(
            r#"data: {"model":"qa-smart-real","choices":[{"delta":{"reasoning_content":"x","content":"a"}}]}"#,
            "fast",
        )
        .unwrap();
        assert!(line.starts_with("data: "));
        assert!(!line.contains("qa-smart-real") && !line.contains("reasoning_content"));
        assert!(line.contains(r#""model":"fast""#) && line.contains(r#""content":"a""#));
        assert_eq!(
            scrub_line("data: [DONE]", "x").as_deref(),
            Some("data: [DONE]")
        );
        assert_eq!(
            scrub_line(": keep-alive", "x").as_deref(),
            Some(": keep-alive")
        );
        assert_eq!(scrub_line("", "x").as_deref(), Some(""));
        // The engine's own words never pass: broken data, other SSE fields, error objects.
        assert_eq!(scrub_line("data: {broken qa-engine-secret", "x"), None);
        assert_eq!(scrub_line("event: error", "x"), None);
        assert_eq!(scrub_line("id: 7", "x"), None);
        let e = scrub_line(
            r#"data: {"error":{"message":"qa-engine-secret","code":"x"}}"#,
            "x",
        )
        .unwrap();
        assert!(
            !e.contains("qa-engine-secret") && e.contains("upstream_error"),
            "{e}"
        );
    }

    #[test]
    fn an_account_has_a_cap_and_gives_its_slot_back() {
        let live = Arc::new(Live::default());
        let a = acquire(&live, "qa-acct-1", 2).unwrap();
        let b = acquire(&live, "qa-acct-1", 2).unwrap();
        assert!(acquire(&live, "qa-acct-1", 2).is_none());
        assert!(acquire(&live, "qa-acct-2", 2).is_some());
        drop(a);
        let c = acquire(&live, "qa-acct-1", 2).unwrap();
        assert!(acquire(&live, "qa-acct-1", 2).is_none());
        drop((b, c));
        assert!(acquire(&live, "qa-acct-1", 1).is_some());
    }

    #[test]
    fn only_inline_media_is_accepted() {
        let ok = json!([{"role":"user","content":[
            {"type":"text","text":"see https://example.com/x.png"},
            {"type":"image_url","image_url":{"url":"data:image/png;base64,AAAA"}},
            {"type":"input_audio","input_audio":{"data":"AAAA","format":"wav"}}]}]);
        assert!(media_is_inline(&ok));
        for bad_url in [
            "http://10.0.0.5/secret",
            "https://qa.example/x.png",
            "file:///etc/passwd",
            "ftp://x",
            "//x",
            " HTTP://x",
        ] {
            for shape in [
                json!([{"role":"user","content":[{"type":"image_url","image_url":{"url": bad_url}}]}]),
                json!([{"role":"user","content":[{"type":"audio_url","audio_url": bad_url}]}]),
                json!([{"role":"user","content":[{"type":"video_url","video_url":{"url": bad_url}}]}]),
                json!([{"role":"user","content":[{"type":"file","file":{"file_url": bad_url}}]}]),
            ] {
                assert!(!media_is_inline(&shape), "{shape}");
                let e = plan(
                    &roles(),
                    &Catalog::default(),
                    &body(json!({"model":"auto","messages": shape})),
                )
                .unwrap_err();
                assert_eq!(e.status().as_u16(), 400);
            }
        }
    }

    #[tokio::test]
    async fn a_caller_that_does_not_read_is_dropped_after_the_limit() {
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Bytes>(1);
        assert!(emit(&tx, Bytes::from_static(b"a"), Duration::from_millis(20)).await);
        // The channel is full and nobody reads: the send gives up instead of blocking the task.
        assert!(!emit(&tx, Bytes::from_static(b"b"), Duration::from_millis(20)).await);
        rx.close();
        assert!(!emit(&tx, Bytes::from_static(b"c"), Duration::from_millis(20)).await);
    }

    #[test]
    fn a_local_id_pins_that_model_and_a_provider_id_is_taken_apart_strictly() {
        let catalog = Catalog {
            served: vec!["qa-local-a".to_owned()],
            providers: vec![("qa-row".into(), "qa-vendor/m-1".into())],
            providers_allowed: true,
            ..Default::default()
        };
        let m = json!([{"role":"user","content":"x"}]);
        let go = |model: &str| {
            plan(
                &roles(),
                &catalog,
                &body(json!({"model": model, "messages": m})),
            )
        };
        let p = go("local:qa-local-a").unwrap();
        let sent: Value = serde_json::from_slice(&p.body).unwrap();
        assert_eq!(sent["model"], "qa-local-a");
        assert_eq!(p.requested, "local:qa-local-a");
        assert_eq!(p.pinned.as_deref(), Some("qa-local-a"));
        // A role is not a pin.
        assert!(go("fast").unwrap().pinned.is_none());
        // Not served: 404, whether or not the bare name exists.
        assert_eq!(go("local:qa-missing").unwrap_err().status().as_u16(), 404);
        assert_eq!(go("qa-local-a").unwrap_err().status().as_u16(), 404);
        // Full inference token: listed provider id -> 501, valid unlisted -> 404, malformed -> 400.
        assert_eq!(
            go("provider:qa-row/qa-vendor/m-1")
                .unwrap_err()
                .status()
                .as_u16(),
            501
        );
        for unknown in ["provider:qa-row/unknown", "provider:other/qa-vendor/m-1"] {
            assert_eq!(go(unknown).unwrap_err().status().as_u16(), 404, "{unknown}");
        }
        for bad in [
            "provider:",
            "provider:qa-row",
            "provider:qa-row/",
            "provider:/m",
            "provider:qa-row/../x",
            "provider:qa-row/http://x",
            "provider:qa row/m",
        ] {
            assert_eq!(go(bad).unwrap_err().status().as_u16(), 400, "{bad}");
        }
        // Local-only token (providers_allowed = false): every provider:* id is hidden as 404 model_not_found.
        let local_catalog = Catalog {
            served: vec!["qa-local-a".to_owned()],
            providers: Vec::new(),
            providers_allowed: false,
            embed: false,
        };
        for hidden in [
            "provider:qa-row/qa-vendor/m-1",
            "provider:none/none",
            "provider:",
            "provider:../x/y",
        ] {
            assert_eq!(
                plan(
                    &roles(),
                    &local_catalog,
                    &body(json!({"model": hidden, "messages": m})),
                )
                .unwrap_err()
                .status()
                .as_u16(),
                404,
                "{hidden}"
            );
        }
    }

    #[test]
    fn role_or_auto_resolving_to_provider_id_is_rejected_before_outbound() {
        let provider_roles = JValue::Obj(
            [
                ("smart".to_owned(), JValue::from("provider:qa-row/qa-model")),
                (
                    "fast".to_owned(),
                    JValue::from("  PROVIDER:qa-row/vendor/model  "),
                ),
                ("code".to_owned(), JValue::from("provider:unlisted/m")),
                ("creative".to_owned(), JValue::from("provider:bad id/m")),
                ("vision".to_owned(), JValue::from("qa-local-vision")),
            ]
            .into_iter()
            .collect(),
        );
        let m = json!([{"role":"user","content":"x"}]);
        let local_catalog = Catalog {
            served: vec!["qa-local-a".to_owned()],
            providers: Vec::new(),
            providers_allowed: false,
            embed: false,
        };
        for target in [
            "smart",
            "auto",
            "fast",
            "code",
            "creative",
            "PROVIDER:qa-row/qa-model",
            " provider:qa-row/qa-model",
            "provider:qa-row/qa-model ",
            "provider: qa-row/qa-model",
            "provider:qa-row/vendor/model",
        ] {
            let err = plan(
                &provider_roles,
                &local_catalog,
                &body(json!({"model": target, "messages": m})),
            )
            .unwrap_err();
            assert_eq!(err.status().as_u16(), 404, "{target}");
        }
        // Local role still succeeds.
        assert!(plan(
            &provider_roles,
            &local_catalog,
            &body(json!({"model": "vision", "messages": m})),
        )
        .is_ok());

        // Full inference token also never forwards provider:* to gate.chat_completions.
        let full_catalog = Catalog {
            served: vec!["qa-local-a".to_owned()],
            providers: vec![
                ("qa-row".into(), "qa-model".into()),
                ("qa-row".into(), "vendor/model".into()),
            ],
            providers_allowed: true,
            embed: false,
        };
        for (target, want) in [
            ("smart", 501),
            ("auto", 501),
            ("fast", 501),
            ("code", 404),
            ("creative", 400),
        ] {
            let err = plan(
                &provider_roles,
                &full_catalog,
                &body(json!({"model": target, "messages": m})),
            )
            .unwrap_err();
            assert_eq!(err.status().as_u16(), want, "{target}");
        }
    }

    #[test]
    fn chat_template_kwargs_forwards_only_allowlisted_typed_keys() {
        let m = json!([{"role":"user","content":"x"}]);
        let run = |extra: Value| -> Value {
            let mut req = json!({"model": "smart", "messages": m});
            if let Some(obj) = extra.as_object() {
                for (k, v) in obj {
                    req[k] = v.clone();
                }
            }
            let cat = Catalog {
                served: vec!["qa-local-a".to_owned()],
                providers: Vec::new(),
                providers_allowed: false,
                embed: false,
            };
            let p = plan(&roles(), &cat, &body(req)).unwrap();
            serde_json::from_slice(&p.body).unwrap()
        };

        // Valid boolean enable_thinking + valid reasoning_effort survive; unknown & nested junk are dropped.
        let sent = run(json!({
            "chat_template_kwargs": {
                "enable_thinking": false,
                "reasoning_effort": "low",
                "add_generation_prompt": true,
                "nested": {"enable_thinking": true, "arr": [1, 2]},
                "prompt": "inject"
            }
        }));
        assert_eq!(
            sent["chat_template_kwargs"],
            json!({"enable_thinking": false, "reasoning_effort": "low"})
        );

        // enable_thinking: true also forwards cleanly.
        let sent_on = run(json!({"chat_template_kwargs": {"enable_thinking": true}}));
        assert_eq!(
            sent_on["chat_template_kwargs"],
            json!({"enable_thinking": true})
        );

        // Wrong types, invalid enum values, unknown keys, and non-objects are dropped completely (no empty object).
        for junk in [
            json!({"enable_thinking": "false"}),
            json!({"enable_thinking": 0}),
            json!({"enable_thinking": null}),
            json!({"reasoning_effort": "HIGH"}),
            json!({"reasoning_effort": "unlimited"}),
            json!({"reasoning_effort": {"level": "low"}}),
            json!({"unknown_key": true, "nested": {"x": 1}}),
            json!({}),
            json!(["enable_thinking"]),
            json!("enable_thinking=false"),
            json!(null),
            json!(42),
        ] {
            let sent_junk = run(json!({"chat_template_kwargs": junk}));
            assert!(
                sent_junk.get("chat_template_kwargs").is_none(),
                "expected chat_template_kwargs to be omitted for junk={junk}, got {sent_junk}"
            );
        }
    }

    #[tokio::test]
    async fn fetch_effort_caps_respects_short_budget_and_skips_negcache_when_unloaded() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::AsyncWriteExt;
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let hc = Arc::clone(&hits_srv);
                tokio::spawn(async move {
                    hc.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(600)).await;
                    let _ = s
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                        )
                        .await;
                });
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let router_url = format!("http://{addr}");
        let config = crate::config::Config::from_lookup(|key| match key {
            "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
            "UI_DATA_DIR" => Some(dir.path().to_string_lossy().into_owned()),
            "NOEVIA_START_ID" => Some("11111111111111111111111111111111".into()),
            "PUBLIC_ORIGIN" => Some("https://noevia.example.test".into()),
            "MODEL_MANAGER_KIND" => Some("llamacpp".into()),
            "MODEL_MANAGER_BASE_URL" => Some(router_url.clone()),
            _ => None,
        })
        .unwrap();
        let app = crate::App::new(config);
        assert!(
            app.config.maint.router.is_some(),
            "maint.router must be configured so /props probe reaches the mock"
        );
        // Unloaded model must return None without inserting a negative cache entry or hitting mock.
        let empty = std::collections::HashSet::new();
        assert!(
            fetch_effort_caps(&app, "qa-model", Some(&empty), Duration::from_millis(200))
                .await
                .is_none()
        );
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        assert_eq!(
            app.gateway.effort_caps.lookup("qa-model"),
            chat_template_caps::reasoning_effort::CacheLookup::Miss
        );
        // Loaded model with slow /props must hit mock once and return within the 80ms budget (kills N8).
        let mut loaded = std::collections::HashSet::new();
        loaded.insert("qa-model".to_owned());
        let t0 = Instant::now();
        assert!(
            fetch_effort_caps(&app, "qa-model", Some(&loaded), Duration::from_millis(80))
                .await
                .is_none()
        );
        assert!(
            t0.elapsed() < Duration::from_millis(300),
            "probe exceeded short budget: {:?}",
            t0.elapsed()
        );
        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "expected slow /props mock to be hit exactly once"
        );
        assert_eq!(
            app.gateway.effort_caps.lookup("qa-model"),
            chat_template_caps::reasoning_effort::CacheLookup::NegativeHit
        );
    }

    #[test]
    fn top_level_wire_kwargs_map_without_overriding_explicit_kwargs() {
        let m = json!([{"role": "user", "content": "hi"}]);
        let cat = Catalog::default();

        // Top-level reasoning_effort + thinking_off map cleanly into chat_template_kwargs
        // and are NOT leaked as top-level keys.
        let p = plan(
            &roles(),
            &cat,
            &body(json!({
                "model": "noevia/smart",
                "messages": m,
                "reasoning_effort": "medium",
                "thinking_off": true,
                "unknown_wire_key": "drop-me"
            })),
        )
        .unwrap();
        assert_eq!(p.requested_effort.as_deref(), Some("medium"));
        let sent: Value = serde_json::from_slice(&p.body).unwrap();
        assert_eq!(
            sent["chat_template_kwargs"],
            json!({"enable_thinking": false, "reasoning_effort": "medium"})
        );
        for leaked in ["reasoning_effort", "thinking_off", "unknown_wire_key"] {
            assert!(sent.get(leaked).is_none(), "leaked top-level {leaked}");
        }

        // All four allowed top-level reasoning_effort values map through.
        for lvl in ["none", "low", "medium", "high"] {
            let pl = plan(
                &roles(),
                &cat,
                &body(json!({"model": "smart", "messages": m, "reasoning_effort": lvl})),
            )
            .unwrap();
            assert_eq!(pl.requested_effort.as_deref(), Some(lvl));
            let sv: Value = serde_json::from_slice(&pl.body).unwrap();
            assert_eq!(sv["chat_template_kwargs"], json!({"reasoning_effort": lvl}));
        }

        // NoeviaAdapter sends effort="off" paired with thinking_off=true: enable_thinking=false
        // is forwarded and invalid "off" is NOT forwarded to llama-server.
        let p_off = plan(
            &roles(),
            &cat,
            &body(json!({
                "model": "noevia/fast",
                "messages": m,
                "reasoning_effort": "off",
                "thinking_off": true
            })),
        )
        .unwrap();
        assert!(p_off.requested_effort.is_none());
        let sent_off: Value = serde_json::from_slice(&p_off.body).unwrap();
        assert_eq!(
            sent_off["chat_template_kwargs"],
            json!({"enable_thinking": false})
        );
        assert!(sent_off.get("reasoning_effort").is_none());
        assert!(sent_off.get("thinking_off").is_none());

        // Explicit chat_template_kwargs take precedence over top-level fields.
        let p_exp = plan(
            &roles(),
            &cat,
            &body(json!({
                "model": "smart",
                "messages": m,
                "reasoning_effort": "low",
                "thinking_off": true,
                "chat_template_kwargs": {
                    "enable_thinking": true,
                    "reasoning_effort": "high"
                }
            })),
        )
        .unwrap();
        assert_eq!(p_exp.requested_effort.as_deref(), Some("high"));
        let sent_exp: Value = serde_json::from_slice(&p_exp.body).unwrap();
        assert_eq!(
            sent_exp["chat_template_kwargs"],
            json!({"enable_thinking": true, "reasoning_effort": "high"})
        );

        // Explicit chat_template_kwargs missing enable_thinking still accepts thinking_off: true.
        let p_mix = plan(
            &roles(),
            &cat,
            &body(json!({
                "model": "smart",
                "messages": m,
                "thinking_off": true,
                "chat_template_kwargs": {"reasoning_effort": "minimal"}
            })),
        )
        .unwrap();
        let sent_mix: Value = serde_json::from_slice(&p_mix.body).unwrap();
        assert_eq!(
            sent_mix["chat_template_kwargs"],
            json!({"enable_thinking": false, "reasoning_effort": "minimal"})
        );

        // Invalid, oversized, or wrong-type top-level values are stripped cleanly.
        let long_effort = "l".repeat(64);
        for bad_effort in [
            json!("off"),
            json!("minimal"),
            json!("xhigh"),
            json!("max"),
            json!("HIGH"),
            json!(" low "),
            json!("unlimited"),
            json!(long_effort),
            json!(123),
            json!(true),
            json!(null),
            json!({"level": "low"}),
        ] {
            let pb = plan(
                &roles(),
                &cat,
                &body(json!({"model": "smart", "messages": m, "reasoning_effort": bad_effort})),
            )
            .unwrap();
            assert!(pb.requested_effort.is_none());
            let sb: Value = serde_json::from_slice(&pb.body).unwrap();
            assert!(
                sb.get("chat_template_kwargs").is_none(),
                "expected stripped kwargs for reasoning_effort={bad_effort}, got {sb}"
            );
        }
        for bad_off in [json!(false), json!("true"), json!(1), json!(null), json!({})] {
            let pb = plan(
                &roles(),
                &cat,
                &body(json!({"model": "smart", "messages": m, "thinking_off": bad_off})),
            )
            .unwrap();
            let sb: Value = serde_json::from_slice(&pb.body).unwrap();
            assert!(
                sb.get("chat_template_kwargs").is_none(),
                "expected stripped kwargs for thinking_off={bad_off}, got {sb}"
            );
        }
    }

    #[test]
    fn noevia_role_field_normalizes_and_rejects_invalid_or_diary_values() {
        let full_roles = JValue::Obj(vec![
            ("fast".into(), JValue::from("qa-fast-real")),
            ("smart".into(), JValue::from("qa-smart-real")),
            ("code".into(), JValue::from("qa-code-real")),
            ("creative".into(), JValue::from("qa-creative-real")),
            ("vision".into(), JValue::from("qa-vision-real")),
        ]);
        let catalog = Catalog {
            served: vec!["qa-local-a".to_owned()],
            ..Default::default()
        };
        let m = json!([{"role": "user", "content": "hi"}]);

        // When `model` is omitted, valid `noevia_role` (bare or `noevia/<role>`) normalizes to `noevia/<role>`.
        for (raw_role, want_req, want_model) in [
            ("auto", "noevia/auto", "qa-smart-real"),
            ("noevia/auto", "noevia/auto", "qa-smart-real"),
            ("code", "noevia/code", "qa-code-real"),
            ("noevia/code", "noevia/code", "qa-code-real"),
            ("vision", "noevia/vision", "qa-vision-real"),
            ("noevia/fast", "noevia/fast", "qa-fast-real"),
        ] {
            let p = plan(
                &full_roles,
                &catalog,
                &body(json!({"noevia_role": raw_role, "messages": m})),
            )
            .unwrap();
            assert_eq!(p.requested, want_req);
            assert_eq!(p.resolved_model, want_model);
            let sent: Value = serde_json::from_slice(&p.body).unwrap();
            assert_eq!(sent["model"], want_model);
            assert!(sent.get("noevia_role").is_none(), "noevia_role leaked");
        }

        // When `model` is "auto" or "noevia/auto", non-auto `noevia_role` overrides it.
        for auto_model in ["auto", "noevia/auto"] {
            let p = plan(
                &full_roles,
                &catalog,
                &body(json!({"model": auto_model, "noevia_role": "code", "messages": m})),
            )
            .unwrap();
            assert_eq!(p.requested, "noevia/code");
            assert_eq!(p.resolved_model, "qa-code-real");
            let sent: Value = serde_json::from_slice(&p.body).unwrap();
            assert_eq!(sent["model"], "qa-code-real");
            assert!(sent.get("noevia_role").is_none());

            // `noevia_role: "auto"` preserves caller's `auto` / `noevia/auto`.
            let pa = plan(
                &full_roles,
                &catalog,
                &body(json!({"model": auto_model, "noevia_role": "auto", "messages": m})),
            )
            .unwrap();
            assert_eq!(pa.requested, auto_model);
            assert_eq!(pa.resolved_model, "qa-smart-real");
        }

        // Explicit non-auto model or local pin is preserved; valid `noevia_role` is stripped.
        let pf = plan(
            &full_roles,
            &catalog,
            &body(json!({"model": "fast", "noevia_role": "code", "messages": m})),
        )
        .unwrap();
        assert_eq!(pf.requested, "fast");
        assert_eq!(pf.resolved_model, "qa-fast-real");
        let sf: Value = serde_json::from_slice(&pf.body).unwrap();
        assert!(sf.get("noevia_role").is_none());

        let pp = plan(
            &full_roles,
            &catalog,
            &body(json!({"model": "local:qa-local-a", "noevia_role": "code", "messages": m})),
        )
        .unwrap();
        assert_eq!(pp.requested, "local:qa-local-a");
        assert_eq!(pp.pinned.as_deref(), Some("qa-local-a"));
        let sp: Value = serde_json::from_slice(&pp.body).unwrap();
        assert!(sp.get("noevia_role").is_none());

        // Invalid, Diary, traversal, provider, oversized, or non-string `noevia_role` fails closed with 400.
        let long_role = "a".repeat(64);
        for bad_role in [
            json!("diary"),
            json!("noevia/diary"),
            json!("../smart"),
            json!("noevia/../fast"),
            json!("provider:qa-row/m"),
            json!("local:qa-local-a"),
            json!("unknown"),
            json!("noevia/unknown"),
            json!("CODE"),
            json!("code "),
            json!(" code"),
            json!(""),
            json!(long_role),
            json!(123),
            json!(true),
            json!(null),
            json!(["code"]),
        ] {
            let err = plan(
                &full_roles,
                &catalog,
                &body(json!({"model": "auto", "noevia_role": bad_role, "messages": m})),
            )
            .unwrap_err();
            assert_eq!(err.status().as_u16(), 400, "expected 400 for {bad_role}");
        }

        // Non-string `model` still fails closed with 400 even when `noevia_role` is valid.
        let err_model = plan(
            &full_roles,
            &catalog,
            &body(json!({"model": 42, "noevia_role": "code", "messages": m})),
        )
        .unwrap_err();
        assert_eq!(err_model.status().as_u16(), 400);
    }

    #[test]
    fn tool_call_fields_survive_allowlist_with_direct_wire_fields() {
        let tools = json!([{
            "type": "function",
            "function": {
                "name": "read_note",
                "description": "Read a scoped note",
                "parameters": {"type": "object", "properties": {"id": {"type": "string"}}}
            }
        }]);
        let tool_choice = json!({"type": "function", "function": {"name": "read_note"}});
        let p = plan(
            &roles(),
            &Catalog::default(),
            &body(json!({
                "model": "noevia/auto",
                "noevia_role": "smart",
                "reasoning_effort": "low",
                "thinking_off": false,
                "messages": [{"role": "user", "content": "check"}],
                "tools": tools,
                "tool_choice": tool_choice,
                "parallel_tool_calls": false,
                "user": "spoofed-user",
                "x-noevia-account": "other"
            })),
        )
        .unwrap();
        assert_eq!(p.requested, "noevia/smart");
        assert_eq!(p.resolved_model, "qa-smart-real");
        let sent: Value = serde_json::from_slice(&p.body).unwrap();
        assert_eq!(sent["tools"], tools);
        assert_eq!(sent["tool_choice"], tool_choice);
        assert_eq!(sent["parallel_tool_calls"], false);
        assert_eq!(sent["chat_template_kwargs"], json!({"reasoning_effort": "low"}));
        for dropped in ["noevia_role", "reasoning_effort", "thinking_off", "user", "x-noevia-account"] {
            assert!(sent.get(dropped).is_none(), "leaked {dropped}");
        }
    }

    #[tokio::test]
    async fn diary_tainted_chat_refuses_non_local_gate_with_direct_wire_fields() {
        let dir = tempfile::tempdir().unwrap();
        let config = crate::config::Config::from_lookup(|key| match key {
            "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
            "UI_DATA_DIR" => Some(dir.path().to_string_lossy().into_owned()),
            "NOEVIA_START_ID" => Some("11111111111111111111111111111111".into()),
            "PUBLIC_ORIGIN" => Some("https://noevia.example.test".into()),
            "MODEL_MANAGER_KIND" => Some("llamacpp".into()),
            "MODEL_MANAGER_BASE_URL" => Some("http://1.1.1.1:8099".into()),
            "INFERENCE_GATE_AGENT_TOKEN" => Some("qa-agent-secret".into()),
            _ => None,
        })
        .unwrap();
        let app = crate::App::new(config);
        let raw = Bytes::from(body(json!({
            "noevia_role": "smart",
            "reasoning_effort": "low",
            "tools": [{"type": "function", "function": {"name": "ping"}}],
            "messages": [{"role": "user", "content": "hi"}]
        })));
        let res = chat_with_max_body(
            &app,
            "qa-acct",
            &roles(),
            &Catalog::default(),
            false,
            false,
            crate::inference_queue::Lane::Agent,
            true,
            MAX_BODY,
            &raw,
        )
        .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let bytes = axum::body::to_bytes(res.into_body(), 4096).await.unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("diary_tainted_external_refused"));
    }

    #[test]
    fn steer_headers_strict_allowlist_and_fail_closed_400() {
        let mut empty = HeaderMap::new();
        assert_eq!(parse_steer_headers(&empty).unwrap(), None);

        // Valid continue_final_message pair.
        let mut cont = HeaderMap::new();
        cont.insert(STEER_LOOP_HEADER, HeaderValue::from_static("1"));
        cont.insert(
            STEER_MODE_HEADER,
            HeaderValue::from_static("continue_final_message"),
        );
        assert_eq!(
            parse_steer_headers(&cont).unwrap(),
            Some(SteerDirective {
                mode: SteerMode::ContinueFinalMessage,
            })
        );

        // Valid interrupt_restart pair.
        let mut restart = HeaderMap::new();
        restart.insert(STEER_LOOP_HEADER, HeaderValue::from_static("1"));
        restart.insert(
            STEER_MODE_HEADER,
            HeaderValue::from_static("interrupt_restart"),
        );
        assert_eq!(
            parse_steer_headers(&restart).unwrap(),
            Some(SteerDirective {
                mode: SteerMode::InterruptRestart,
            })
        );

        // Invalid x-noevia-steer-loop values -> 400.
        for bad_loop in [
            "0", "2", "3", "10", "-1", "+1", "01", " 1", "1 ", "1,1", "abc", "", "true",
        ] {
            let mut h = HeaderMap::new();
            h.insert(STEER_LOOP_HEADER, HeaderValue::from_str(bad_loop).unwrap());
            h.insert(
                STEER_MODE_HEADER,
                HeaderValue::from_static("continue_final_message"),
            );
            let err = parse_steer_headers(&h).unwrap_err();
            assert_eq!(
                err.status(),
                StatusCode::BAD_REQUEST,
                "expected 400 for loop={bad_loop:?}"
            );
        }

        // Duplicate x-noevia-steer-loop headers -> 400.
        let mut dup_loop = HeaderMap::new();
        dup_loop.append(STEER_LOOP_HEADER, HeaderValue::from_static("1"));
        dup_loop.append(STEER_LOOP_HEADER, HeaderValue::from_static("1"));
        dup_loop.insert(
            STEER_MODE_HEADER,
            HeaderValue::from_static("continue_final_message"),
        );
        assert_eq!(
            parse_steer_headers(&dup_loop).unwrap_err().status(),
            StatusCode::BAD_REQUEST
        );

        // Missing paired header -> 400.
        empty.insert(STEER_LOOP_HEADER, HeaderValue::from_static("1"));
        assert_eq!(
            parse_steer_headers(&empty).unwrap_err().status(),
            StatusCode::BAD_REQUEST
        );
        let mut only_mode = HeaderMap::new();
        only_mode.insert(
            STEER_MODE_HEADER,
            HeaderValue::from_static("continue_final_message"),
        );
        assert_eq!(
            parse_steer_headers(&only_mode).unwrap_err().status(),
            StatusCode::BAD_REQUEST
        );

        // Invalid x-noevia-steer-mode values & duplicate -> 400.
        for bad_mode in [
            "",
            "loop_once_local",
            "CONTINUE_FINAL_MESSAGE",
            " continue_final_message",
            "continue_final_message ",
            "auto",
            "stop",
            "continue_final_message,interrupt_restart",
        ] {
            let mut h = HeaderMap::new();
            h.insert(STEER_LOOP_HEADER, HeaderValue::from_static("1"));
            h.insert(STEER_MODE_HEADER, HeaderValue::from_str(bad_mode).unwrap());
            assert_eq!(
                parse_steer_headers(&h).unwrap_err().status(),
                StatusCode::BAD_REQUEST,
                "expected 400 for mode={bad_mode:?}"
            );
        }
        let mut dup_mode = HeaderMap::new();
        dup_mode.insert(STEER_LOOP_HEADER, HeaderValue::from_static("1"));
        dup_mode.append(
            STEER_MODE_HEADER,
            HeaderValue::from_static("continue_final_message"),
        );
        dup_mode.append(
            STEER_MODE_HEADER,
            HeaderValue::from_static("continue_final_message"),
        );
        assert_eq!(
            parse_steer_headers(&dup_mode).unwrap_err().status(),
            StatusCode::BAD_REQUEST
        );

        // Non-UTF-8 steer header values -> 400.
        let mut bad_utf8_loop = HeaderMap::new();
        bad_utf8_loop.insert(
            STEER_LOOP_HEADER,
            HeaderValue::from_bytes(&[0xff, 0xfe]).unwrap(),
        );
        bad_utf8_loop.insert(
            STEER_MODE_HEADER,
            HeaderValue::from_static("continue_final_message"),
        );
        assert_eq!(
            parse_steer_headers(&bad_utf8_loop).unwrap_err().status(),
            StatusCode::BAD_REQUEST
        );
        let mut bad_utf8_mode = HeaderMap::new();
        bad_utf8_mode.insert(STEER_LOOP_HEADER, HeaderValue::from_static("1"));
        bad_utf8_mode.insert(
            STEER_MODE_HEADER,
            HeaderValue::from_bytes(&[0xff, 0xfe]).unwrap(),
        );
        assert_eq!(
            parse_steer_headers(&bad_utf8_mode).unwrap_err().status(),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn steer_plan_allowlists_reasoning_content_and_keeps_default_unchanged() {
        let m = json!([{"role": "user", "content": "hi"}]);
        let cat = Catalog::default();
        let req_valid = body(json!({
            "model": "smart",
            "messages": m,
            "continue_final_message": "reasoning_content",
            "extra_dropped": true
        }));

        // Without steer headers: continue_final_message is silently dropped (unchanged behavior).
        let p_default = plan_with_options(&roles(), &cat, &req_valid, MAX_BODY, None).unwrap();
        let sent_default: Value = serde_json::from_slice(&p_default.body).unwrap();
        assert!(sent_default.get("continue_final_message").is_none());
        assert!(sent_default.get("extra_dropped").is_none());

        // With valid continue_final_message directive: strictly forwarded.
        let cont = Some(SteerDirective {
            mode: SteerMode::ContinueFinalMessage,
        });
        let p_cont = plan_with_options(&roles(), &cat, &req_valid, MAX_BODY, cont).unwrap();
        let sent_cont: Value = serde_json::from_slice(&p_cont.body).unwrap();
        assert_eq!(sent_cont["continue_final_message"], "reasoning_content");
        assert!(sent_cont.get("extra_dropped").is_none());

        // Any other value or type for continue_final_message -> 400.
        for bad_val in [
            json!("content"),
            json!("reasoning"),
            json!("REASONING_CONTENT"),
            json!(" reasoning_content"),
            json!(""),
            json!(true),
            json!(false),
            json!(null),
            json!(1),
            json!(["reasoning_content"]),
            json!({"field": "reasoning_content"}),
        ] {
            let err = plan_with_options(
                &roles(),
                &cat,
                &body(json!({
                    "model": "smart",
                    "messages": m,
                    "continue_final_message": bad_val
                })),
                MAX_BODY,
                cont,
            )
            .unwrap_err();
            assert_eq!(
                err.status(),
                StatusCode::BAD_REQUEST,
                "expected 400 for continue_final_message={bad_val}"
            );
        }

        // interrupt_restart rejects continue_final_message -> 400, allows absence -> Ok.
        let restart = Some(SteerDirective {
            mode: SteerMode::InterruptRestart,
        });
        assert_eq!(
            plan_with_options(&roles(), &cat, &req_valid, MAX_BODY, restart)
                .unwrap_err()
                .status(),
            StatusCode::BAD_REQUEST
        );
        let p_restart = plan_with_options(
            &roles(),
            &cat,
            &body(json!({"model": "smart", "messages": m})),
            MAX_BODY,
            restart,
        )
        .unwrap();
        let sent_restart: Value = serde_json::from_slice(&p_restart.body).unwrap();
        assert!(sent_restart.get("continue_final_message").is_none());
    }

    #[test]
    fn steer_hard_fence_helpers_catch_diary_temp_and_novie_live_hermes() {
        for (name, val) in [
            ("x-noevia-diary", "1"),
            ("x-noevia-diary-tainted", "true"),
            ("x-hermes-diary-scope", "1"),
            ("x-noevia-temp-session", "1"),
            ("x-noevia-temporary-session", "true"),
            ("x-noevia-scope", "diary"),
            ("x-noevia-session-scope", "temporary"),
            ("x-noevia-room", "diary-main"),
            ("x-hermes-surface", "ephemeral"),
            ("x-noevia-surface", "%64iary"),
            ("x-caller", "diary"),
            ("x-session-scope", "temp_session"),
            ("x-t3-diary", "1"),
            ("x-t3-temp-session", "1"),
            ("x-t3-scope", "diary"),
            ("x-t3-session-scope", "temporary"),
            ("x-t3-surface", "temp%E2%80%8Borary"),
            ("x-noevia-scope", "temp--session"),
            ("x-noevia-scope", "%EF%BD%94%EF%BD%85%EF%BD%8D%EF%BD%90%EF%BD%8F%EF%BD%92%EF%BD%81%EF%BD%92%EF%BD%99"),
            ("x-noevia-scope", "bad%ZZescape"),
            ("x-noevia-scope", "trunc%2"),
            ("x-original-url", "/api/diary"),
            ("x-forwarded-uri", "/diary"),
            ("referer", "https://example.test/diary"),
        ] {
            let mut h = HeaderMap::new();
            h.insert(
                axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                HeaderValue::from_str(val).unwrap(),
            );
            assert!(
                headers_flag_diary_or_temp_session(&h),
                "expected diary/temp flag for {name}: {val}"
            );
        }

        for (name, val) in [
            ("x-noevia-profile", "novie_live_hermes"),
            ("x-hermes-profile", "novie-live-hermes"),
            ("x-caller", "novie/live-hermes"),
            ("x-target-runtime", "NOVIE_LIVE_HERMES"),
            ("user-agent", "client novie_live_hermes/1.0"),
            ("x-runtime", "novie%5flive%5fhermes"),
            ("x-noevia-runtime", "novie%255flive%255fhermes"),
            ("x-noevia-profile", "novie%E2%80%8Blive_hermes"),
            ("x-noevia-profile", "%EF%BD%8Eovie_live_hermes"),
            ("x-noevia-profile", "novie:live:hermes"),
            ("x-noevia-profile", "novie\\live\\hermes"),
            ("x-noevia-profile", "novie--live--hermes"),
            ("x-noevia-profile", "novie  live  hermes"),
            ("x-noevia-profile", "novie+live+hermes"),
            ("x-noevia-profile", "bad%ZZescape"),
            ("x-noevia-profile", "trunc%2"),
            ("x-noevia-profile", "bad%FFutf8"),
        ] {
            let mut h = HeaderMap::new();
            h.insert(
                axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                HeaderValue::from_str(val).unwrap(),
            );
            assert!(
                headers_target_novie_live_hermes(&h),
                "expected novie_live_hermes fence for {name}: {val}"
            );
        }

        // Direct Unicode invisible/full-width & separator variants in body strings.
        for sneaky in [
            "novie\u{200b}live_hermes",
            "nov\u{200b}ie_live_hermes",
            "novie_live\u{200b}hermes",
            "ｎｏｖｉｅ_ｌｉｖｅ_ｈｅｒｍｅｓ",
            "novie:live:hermes",
            "novie--live-hermes",
            "novie\\live\\hermes",
            "novie  live  hermes",
            "novie\u{2013}live\u{2014}hermes",
            "novie\u{0000}live_hermes",
        ] {
            assert!(
                value_targets_novie_live_hermes(sneaky),
                "expected sneaky novie_live_hermes blocked: {sneaky:?}"
            );
        }
        for sneaky_temp in [
            "temp\u{200b}session",
            "temp\u{200b}orary",
            "temp--session",
            "temp\u{2013}session",
            "ｔｅｍｐｏｒａｒｙ",
        ] {
            assert!(
                value_flags_temp_session(sneaky_temp),
                "expected sneaky temp session blocked: {sneaky_temp:?}"
            );
        }
        // Deeply nested (9-pass > MAX_STEER_DECODE_ROUNDS=8) percent-encoding fails closed.
        let mut deep = "ok".to_owned();
        for _ in 0..10 {
            deep = format!("%25{}", deep.trim_start_matches('%'));
        }
        assert!(value_targets_novie_live_hermes(&deep));
        assert!(value_flags_temp_session(&deep));

        // Benign headers are never falsely flagged.
        let mut clean = HeaderMap::new();
        clean.insert("x-noevia-account", HeaderValue::from_static("other"));
        clean.insert("x-hermes-session-id", HeaderValue::from_static("spoof"));
        clean.insert("x-noevia-scope", HeaderValue::from_static("chat"));
        clean.insert("user-agent", HeaderValue::from_static("noevia-t3/1.0"));
        assert!(!headers_flag_diary_or_temp_session(&clean));
        assert!(!headers_target_novie_live_hermes(&clean));

        // Body hard fences return 403 when steer directive is present.
        let m = json!([{"role": "user", "content": "hi"}]);
        let cat = Catalog::default();
        let cont = Some(SteerDirective {
            mode: SteerMode::ContinueFinalMessage,
        });
        for diary_body in [
            json!({"model": "smart", "diary_tainted": true, "messages": m}),
            json!({"model": "smart", "diary_tainted": "true", "messages": m}),
            json!({"model": "smart", "diary_tainted": 1, "messages": m}),
            json!({"model": "smart", "surface": "diary", "messages": m}),
            json!({"model": "smart", "surface": "temp\u{200b}orary", "messages": m}),
            json!({"model": "smart", "scope": "temporary", "messages": m}),
            json!({"model": "smart", "wall_tags": ["diary"], "messages": m}),
            json!({"model": "smart", "wall_tags": "diary", "messages": m}),
            json!({"model": "smart", "noevia_role": "diary", "messages": m}),
            json!({"model": "diary", "messages": m}),
        ] {
            assert_eq!(
                plan_with_options(&roles(), &cat, &body(diary_body.clone()), MAX_BODY, cont)
                    .unwrap_err()
                    .status(),
                StatusCode::FORBIDDEN,
                "expected 403 for {diary_body}"
            );
        }
        for novie_body in [
            json!({"model": "novie_live_hermes", "messages": m}),
            json!({"model": "smart", "target_runtime": "novie_live_hermes", "messages": m}),
            json!({"model": "smart", "profile": "novie-live-hermes", "messages": m}),
            json!({"model": "smart", "caller": "novie/live-hermes", "messages": m}),
        ] {
            assert_eq!(
                plan_with_options(&roles(), &cat, &body(novie_body.clone()), MAX_BODY, cont)
                    .unwrap_err()
                    .status(),
                StatusCode::FORBIDDEN,
                "expected 403 for {novie_body}"
            );
        }
        // Resolved role pointing to Diary or novie_live_hermes is also refused 403.
        let fenced_roles = JValue::Obj(vec![
            ("fast".into(), JValue::from("diary-local.gguf")),
            ("smart".into(), JValue::from("novie_live_hermes")),
        ]);
        for role_id in ["fast", "smart"] {
            assert_eq!(
                plan_with_options(
                    &fenced_roles,
                    &cat,
                    &body(json!({"model": role_id, "messages": m})),
                    MAX_BODY,
                    cont,
                )
                .unwrap_err()
                .status(),
                StatusCode::FORBIDDEN,
                "expected 403 for resolved role {role_id}"
            );
        }
    }

    #[tokio::test]
    async fn diary_tainted_local_gate_still_refuses_steer_with_403() {
        let dir = tempfile::tempdir().unwrap();
        let config = crate::config::Config::from_lookup(|key| match key {
            "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
            "UI_DATA_DIR" => Some(dir.path().to_string_lossy().into_owned()),
            "NOEVIA_START_ID" => Some("11111111111111111111111111111111".into()),
            "PUBLIC_ORIGIN" => Some("https://noevia.example.test".into()),
            "MODEL_MANAGER_KIND" => Some("llamacpp".into()),
            "MODEL_MANAGER_BASE_URL" => Some("http://127.0.0.1:8099".into()),
            "INFERENCE_GATE_AGENT_TOKEN" => Some("qa-agent-secret".into()),
            _ => None,
        })
        .unwrap();
        let app = crate::App::new(config);
        let raw = Bytes::from(body(json!({
            "model": "smart",
            "continue_final_message": "reasoning_content",
            "messages": [{"role": "user", "content": "hi"}]
        })));
        let res = chat_with_max_body_and_steer(
            &app,
            "qa-acct",
            &roles(),
            &Catalog::default(),
            false,
            false,
            crate::inference_queue::Lane::Agent,
            true,
            MAX_BODY,
            Some(SteerDirective {
                mode: SteerMode::ContinueFinalMessage,
            }),
            &raw,
        )
        .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let bytes = axum::body::to_bytes(res.into_body(), 4096).await.unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("diary_tainted_external_refused"));
    }
}
