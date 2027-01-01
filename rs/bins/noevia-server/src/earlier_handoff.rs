//! Server-side clean-only eligibility gate for `Earlier` ("Go on with this") handoff
//! (`POST /api/chats/{chatId}/earlier-handoff`).
//!
//! Inspects the requested chat's full history — active transcript, archived turns
//! (`history-<id>.archive.jsonl`), sticky `diary-touched` mark, project/space scope, and
//! metadata classification — before issuing a signed, expiring clean handoff payload.
//!
//! Fail-closed invariants:
//! - Any Diary-touched, Diary-scoped, sticky-marked, corrupt, missing-transcript, unlisted,
//!   tombstoned, or otherwise unclassified chat is refused with HTTP `403` and
//!   `{"ok":false,"eligible":false,"code":"diary_tainted",...}` with zero bytes sent to T3.
//! - Only proven clean chats listed in the signed-in user's own `free-chats.json` or non-Diary
//!   `projects.json` receive a signed `approved: true` transfer payload.

use crate::identity::{self, Rejection};
use crate::{reply, App};
use axum::body::Body;
use axum::http::{header, HeaderValue, Method, Request, Response, StatusCode};
use axum::response::IntoResponse;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use hmac::{Hmac, Mac};
use js_json::{wtf16, JValue};
use rand_core::RngCore as _;
use serde::{Deserialize, Serialize};
use serde_json::json;
use server_projects::{chats, history, js, store, transcript};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::BufRead as _;
use std::path::Path;
use std::sync::{Arc, LazyLock};

type HmacSha256 = Hmac<Sha256>;

/// Wire contract version matching `apps/web/src/noevia/chat/earlierHandoff.ts`.
pub const CONTRACT_VERSION: u32 = 1;
/// Issuer identifier checked by the thin client helper.
pub const ISSUER: &str = "noevia-server";
/// Approval TTL: 5 minutes.
pub const HANDOFF_TTL_MS: i64 = 5 * 60 * 1000;
/// Largest request body accepted on `POST /api/chats/{chatId}/earlier-handoff`.
const MAX_BODY_BYTES: usize = 4 * 1024;
const DIARY_EXTRAS: &str = "cowork-diary-extras";
const CHAT_CONTEXT_PREFIX: &str = "cowork-chat-context-";

static SIGNING_KEY: LazyLock<Option<[u8; 32]>> = LazyLock::new(|| {
    let mut key = [0u8; 32];
    if rand_core::OsRng.try_fill_bytes(&mut key).is_err() {
        return None;
    }
    Some(key)
});

/// One sanitized user/assistant turn in a proven-clean handoff payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanTurn {
    pub role: String,
    pub content: String,
}

/// Server-approved, signed clean handoff eligibility payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovedHandoffPayload {
    pub version: u32,
    pub approved: bool,
    pub classification: String,
    pub diary_tainted: bool,
    pub chat_id: String,
    pub account_id: String,
    pub title: String,
    pub project_id: Option<String>,
    pub turn_count: usize,
    pub archived_turn_count: usize,
    pub transcript_hash: String,
    pub turns: Vec<CleanTurn>,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
    pub issuer: String,
    pub signature: String,
}

/// Refusal reasons returned by the server-side eligibility evaluator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffRefusal {
    /// Malformed or empty chat ID segment (400).
    InvalidChatId,
    /// Diary-touched, Diary-scoped, unreadable, missing, or unclassified chat (403 `diary_tainted`).
    DiaryTainted,
}

/// Sink abstraction for delivering an approved clean handoff payload to T3.
/// Never invoked on any refusal (`0` bytes written on `403 diary_tainted`).
pub trait T3HandoffSink {
    fn write_clean_handoff(&self, payload_json: &[u8]) -> Result<(), String>;
}

/// Whether `path` matches `POST /api/chats/{chatId}/earlier-handoff`.
pub fn owns(path: &str) -> bool {
    extract_chat_id(path).is_some()
}

fn extract_chat_id(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("/api/chats/")?;
    let mut parts = rest.split('/');
    let chat_id = parts.next()?;
    let tail = parts.next()?;
    if parts.next().is_some() || chat_id.is_empty() || tail != "earlier-handoff" {
        return None;
    }
    Some(chat_id)
}

fn push_len_prefixed(buf: &mut String, field: &str) {
    buf.push_str(&field.len().to_string());
    buf.push(':');
    buf.push_str(field);
    buf.push('|');
}

#[allow(clippy::too_many_arguments)]
fn signing_input(
    account_id: &str,
    chat_id: &str,
    title: &str,
    project_id: Option<&str>,
    transcript_hash: &str,
    issued_at_ms: i64,
    expires_at_ms: i64,
    turn_count: usize,
    archived_turn_count: usize,
) -> String {
    let mut out = format!("noevia:earlier-handoff:v{CONTRACT_VERSION}|");
    push_len_prefixed(&mut out, account_id);
    push_len_prefixed(&mut out, chat_id);
    push_len_prefixed(&mut out, title);
    match project_id {
        Some(pid) => {
            out.push_str("1:");
            push_len_prefixed(&mut out, pid);
        }
        None => {
            out.push_str("0:|");
        }
    }
    push_len_prefixed(&mut out, transcript_hash);
    out.push_str(&format!(
        "{issued_at_ms}|{expires_at_ms}|{turn_count}|{archived_turn_count}"
    ));
    out
}

fn compute_transcript_hash(turns: &[CleanTurn]) -> Option<String> {
    let turns_json = serde_json::to_vec(turns).ok()?;
    Some(
        Sha256::digest(&turns_json)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}

fn ct_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn sign_with_key(key: Option<&[u8; 32]>, message: &str) -> Option<String> {
    let key = key?;
    let mut mac = HmacSha256::new_from_slice(key).ok()?;
    mac.update(message.as_bytes());
    Some(URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
}

fn verify_with_key(key: Option<&[u8; 32]>, message: &str, signature: &str) -> bool {
    let Some(key) = key else {
        return false;
    };
    let Ok(sig_bytes) = URL_SAFE_NO_PAD.decode(signature.as_bytes()) else {
        return false;
    };
    let Ok(mut mac) = HmacSha256::new_from_slice(key) else {
        return false;
    };
    mac.update(message.as_bytes());
    mac.verify_slice(&sig_bytes).is_ok()
}

fn verify_handoff_signature_with_key(
    key: Option<&[u8; 32]>,
    payload: &ApprovedHandoffPayload,
) -> bool {
    if payload.version != CONTRACT_VERSION
        || !payload.approved
        || payload.classification != "clean"
        || payload.diary_tainted
        || payload.issuer != ISSUER
        || payload.turns.is_empty()
        || payload.turn_count != payload.turns.len()
        || payload.archived_turn_count > payload.turn_count
        || !payload
            .turns
            .iter()
            .all(|t| matches!(t.role.as_str(), "user" | "assistant"))
    {
        return false;
    }
    let Some(computed_hash) = compute_transcript_hash(&payload.turns) else {
        return false;
    };
    if !ct_eq_bytes(computed_hash.as_bytes(), payload.transcript_hash.as_bytes()) {
        return false;
    }
    let msg = signing_input(
        &payload.account_id,
        &payload.chat_id,
        &payload.title,
        payload.project_id.as_deref(),
        &computed_hash,
        payload.issued_at_ms,
        payload.expires_at_ms,
        payload.turn_count,
        payload.archived_turn_count,
    );
    verify_with_key(key, &msg, &payload.signature)
}

/// Verifies a signed [`ApprovedHandoffPayload`] against this server's signing key.
pub fn verify_handoff_signature(payload: &ApprovedHandoffPayload) -> bool {
    verify_handoff_signature_with_key(SIGNING_KEY.as_ref(), payload)
}

struct ChatListing {
    meta: JValue,
    project_id: Option<String>,
}

fn read_tombstones(user_dir: &Path) -> Result<HashSet<String>, ()> {
    let stored = store::read_json(&user_dir.join(chats::TOMBSTONES_FILE)).map_err(|_| ())?;
    let mut out = HashSet::new();
    if let Some(JValue::Arr(items)) = stored {
        for item in items {
            if let Some(s) = item.as_str() {
                out.insert(js::id_chars(s));
            }
        }
    }
    Ok(out)
}

fn find_listed_chat(user_dir: &Path, safe_id: &str) -> Result<Option<ChatListing>, ()> {
    let tombstones = read_tombstones(user_dir)?;
    if tombstones.contains(safe_id) {
        return Ok(None);
    }
    if let Some(JValue::Arr(free_list)) =
        store::read_json(&user_dir.join(chats::FREE_CHATS_FILE)).map_err(|_| ())?
    {
        for entry in free_list {
            if entry.truthy() && entry.get("id").as_str() == Some(safe_id) {
                return Ok(Some(ChatListing {
                    meta: entry,
                    project_id: None,
                }));
            }
        }
    }
    let projects = store::read(user_dir).map_err(|_| ())?;
    for project in projects {
        let Some(pid) = project.get("id").as_str() else {
            return Err(());
        };
        if pid == DIARY_EXTRAS
            || pid.starts_with(CHAT_CONTEXT_PREFIX)
            || pid.starts_with(store::SPECIALIST_PREFIX)
            || chat_prepare::retrieval::diary_project(&JValue::from(pid)).unwrap_or(true)
        {
            // If the requested chat sits inside a Diary/internal project, fail closed immediately.
            if let JValue::Arr(list) = project.get("chats") {
                if list
                    .iter()
                    .any(|c| c.truthy() && c.get("id").as_str() == Some(safe_id))
                {
                    return Err(());
                }
            }
            continue;
        }
        if let JValue::Arr(list) = project.get("chats") {
            if let Some(found) = list
                .iter()
                .find(|c| c.truthy() && c.get("id").as_str() == Some(safe_id))
            {
                return Ok(Some(ChatListing {
                    meta: found.clone(),
                    project_id: Some(pid.to_owned()),
                }));
            }
        }
    }
    Ok(None)
}

fn metadata_is_tainted_or_unclassified(meta: &JValue) -> bool {
    if !meta.is_object() {
        return true;
    }
    if meta.get("usedDiary").as_bool() == Some(true)
        || meta.get("diaryTainted").as_bool() == Some(true)
        || meta.get("diary").as_bool() == Some(true)
    {
        return true;
    }
    if meta
        .get("spaceId")
        .as_str()
        .is_some_and(crate::chat_graph::is_diary_space)
    {
        return true;
    }
    match meta.get("classification") {
        JValue::Undefined | JValue::Null => false,
        JValue::Str(s) => s != "clean",
        _ => true,
    }
}

fn read_archive_strict(user_dir: &Path, safe_id: &str) -> Result<Vec<JValue>, ()> {
    let path = history::archive_file(user_dir, safe_id);
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.custom_flags(nix::fcntl::OFlag::O_NOFOLLOW.bits());
    }
    let file = match opts.open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(()),
    };
    let mut entries = Vec::new();
    for line in std::io::BufReader::new(file).lines() {
        let line = line.map_err(|_| ())?;
        if line.trim().is_empty() {
            continue;
        }
        let parsed = wtf16::parse(&line).map_err(|_| ())?;
        entries.push(parsed);
    }
    Ok(entries)
}

fn tool_source_is_private(name: &str, src: &JValue) -> bool {
    if matches!(src, JValue::Undefined | JValue::Null) {
        return false;
    }
    if !src.is_object() {
        return true;
    }
    let directory = match src.get("directory") {
        JValue::Undefined | JValue::Null => false,
        JValue::Bool(b) => *b,
        _ => return true,
    };
    let parsed = crate::diary_place::ToolSource {
        server_id: src.get("serverId").as_str().map(str::to_owned),
        auth: src.get("auth").as_str().map(str::to_owned),
        directory,
        url: src.get("url").as_str().map(str::to_owned),
        file_access: src.get("fileAccess").as_str().map(str::to_owned),
        builtin: src.get("builtin").as_str().map(str::to_owned),
    };
    crate::diary_place::classify_source(name, Some(&parsed), None, None, None)
        != crate::diary_place::FileAccess::Public
}

fn tool_call_touches_private_path(user_dir: &Path, entry: &JValue) -> bool {
    fn check_calls(user_dir: &Path, calls: &JValue) -> bool {
        let JValue::Arr(list) = calls else {
            return false;
        };
        list.iter().any(|call| {
            let name = call
                .get("name")
                .as_str()
                .or_else(|| call.get("toolName").as_str())
                .or_else(|| call.get("function").get("name").as_str())
                .unwrap_or("");
            if tool_source_is_private(name, call.get("source"))
                || tool_source_is_private(name, call.get("function").get("source"))
            {
                return true;
            }
            let args = call.get("args");
            let arguments = call.get("arguments");
            let fn_args = call.get("function").get("arguments");
            crate::brain_path_deny::brain_path_refusal(Some(false), Some(user_dir), args).is_some()
                || crate::brain_path_deny::brain_path_refusal(
                    Some(false),
                    Some(user_dir),
                    arguments,
                )
                .is_some()
                || crate::brain_path_deny::brain_path_refusal(Some(false), Some(user_dir), fn_args)
                    .is_some()
        })
    }
    check_calls(user_dir, entry.get("toolCalls"))
        || check_calls(user_dir, entry.get("tool_calls"))
        || check_calls(user_dir, entry.get("tools"))
        || check_calls(user_dir, entry.get("toolInvocations"))
}

fn entry_is_diary_or_unclassified(user_dir: &Path, entry: &JValue) -> bool {
    if !entry.is_object() {
        return true;
    }
    if crate::chat_graph::diary_tool_in(entry) {
        return true;
    }
    if entry.get("diaryTainted").as_bool() == Some(true)
        || entry.get("usedDiary").as_bool() == Some(true)
        || entry.get("diary").as_bool() == Some(true)
    {
        return true;
    }
    if entry
        .get("spaceId")
        .as_str()
        .is_some_and(crate::chat_graph::is_diary_space)
    {
        return true;
    }
    if entry
        .get("classification")
        .as_str()
        .is_some_and(|c| c != "clean")
    {
        return true;
    }
    if tool_call_touches_private_path(user_dir, entry) {
        return true;
    }
    !matches!(
        entry.get("role").as_str(),
        Some("user" | "assistant" | "system" | "tool" | "function")
    )
}

fn extract_clean_text(content: &JValue) -> Option<String> {
    match content {
        JValue::Str(s) => Some(s.clone()),
        JValue::Arr(parts) => {
            let mut joined = Vec::new();
            for part in parts {
                if let Some(t) = part.get("text").as_str() {
                    joined.push(t.to_owned());
                }
            }
            if joined.is_empty() {
                None
            } else {
                Some(joined.join("\n"))
            }
        }
        _ => None,
    }
}

/// Inspects the chat's sticky mark, full archived turns, and active transcript for any Diary taint
/// or unclassified entries. Returns `true` (fail closed) if ANY turn or mark indicates Diary usage
/// or cannot be classified cleanly.
fn inspect_full_history_diary_taint(
    data_dir: &Path,
    user_dir: &Path,
    user_id: &str,
    safe_id: &str,
    archived: &[JValue],
    active: &[JValue],
) -> bool {
    if crate::tool_runner::diary_mark_seen(user_dir, safe_id) != Some(false) {
        return true;
    }
    if archived
        .iter()
        .any(|entry| entry_is_diary_or_unclassified(user_dir, entry))
    {
        return true;
    }
    if active
        .iter()
        .any(|entry| entry_is_diary_or_unclassified(user_dir, entry))
    {
        return true;
    }
    crate::chat_graph::used_diary(data_dir, user_id, safe_id)
}

/// Evaluates whether `raw_chat_id` is strictly proven clean for `Earlier` handoff into T3.
/// Returns `Ok(ApprovedHandoffPayload)` ONLY for proven clean chats; returns
/// `Err(HandoffRefusal::DiaryTainted)` for any Diary-touched, unreadable, or unclassified chat.
pub fn evaluate_earlier_handoff(
    data_dir: &Path,
    user_id: &str,
    raw_chat_id: &str,
    now_ms: i64,
) -> Result<ApprovedHandoffPayload, HandoffRefusal> {
    let Some(decoded) = js::decode_uri_component(raw_chat_id) else {
        return Err(HandoffRefusal::InvalidChatId);
    };
    let safe_id = js::id_chars(&decoded);
    if safe_id.is_empty() {
        return Err(HandoffRefusal::InvalidChatId);
    }

    if crate::chat_graph::is_diary_space(&decoded)
        || crate::chat_graph::is_diary_space(&safe_id)
        || policy_leaves::diary_scope::is_diary_chat_id(&decoded)
        || policy_leaves::diary_scope::is_diary_chat_id(&safe_id)
    {
        return Err(HandoffRefusal::DiaryTainted);
    }

    let Ok(user_dir) = store::user_dir(data_dir, user_id) else {
        return Err(HandoffRefusal::DiaryTainted);
    };

    let listing = match find_listed_chat(&user_dir, &safe_id) {
        Ok(Some(listing)) => listing,
        Ok(None) | Err(()) => return Err(HandoffRefusal::DiaryTainted),
    };

    if metadata_is_tainted_or_unclassified(&listing.meta) {
        return Err(HandoffRefusal::DiaryTainted);
    }

    if let Some(pid) = listing.project_id.as_deref() {
        if crate::chat_graph::diary_scope(None, Some(&safe_id), Some(pid)) {
            return Err(HandoffRefusal::DiaryTainted);
        }
    }

    // Must have an existing, intact transcript file on disk — a listed title with no transcript
    // cannot be verified clean (unclassified -> fail closed).
    let has_transcript = transcript::stamp(data_dir, user_id, &safe_id)
        .is_ok_and(|[active_stamp, _]| active_stamp.is_some());
    if !has_transcript || !transcript::intact(data_dir, user_id, &safe_id) {
        return Err(HandoffRefusal::DiaryTainted);
    }

    let (archived, active) = match transcript::read_with_archive(&user_dir, &safe_id, || {
        let arch = read_archive_strict(&user_dir, &safe_id)?;
        let cur = transcript::read(data_dir, user_id, &safe_id).map_err(|_| ())?;
        let JValue::Arr(act) = cur.history else {
            return Err(());
        };
        Ok((arch, act))
    }) {
        Ok(Ok(pair)) => pair,
        _ => return Err(HandoffRefusal::DiaryTainted),
    };

    if inspect_full_history_diary_taint(data_dir, &user_dir, user_id, &safe_id, &archived, &active)
    {
        let _ = crate::tool_runner::mark_diary(&user_dir, &safe_id);
        return Err(HandoffRefusal::DiaryTainted);
    }

    let mut clean_turns = Vec::new();
    let mut archived_clean_count = 0usize;
    for entry in &archived {
        if let Some(role) = entry.get("role").as_str() {
            if matches!(role, "user" | "assistant") {
                if let Some(content) = extract_clean_text(entry.get("content")) {
                    clean_turns.push(CleanTurn {
                        role: role.to_owned(),
                        content,
                    });
                    archived_clean_count += 1;
                }
            }
        }
    }
    for entry in &active {
        if let Some(role) = entry.get("role").as_str() {
            if matches!(role, "user" | "assistant") {
                if let Some(content) = extract_clean_text(entry.get("content")) {
                    clean_turns.push(CleanTurn {
                        role: role.to_owned(),
                        content,
                    });
                }
            }
        }
    }

    if clean_turns.is_empty() {
        return Err(HandoffRefusal::DiaryTainted);
    }

    let Some(transcript_hash) = compute_transcript_hash(&clean_turns) else {
        return Err(HandoffRefusal::DiaryTainted);
    };
    let title = listing
        .meta
        .get("title")
        .as_str()
        .unwrap_or("")
        .to_owned();
    let issued_at_ms = now_ms;
    let expires_at_ms = now_ms.saturating_add(HANDOFF_TTL_MS);
    let turn_count = clean_turns.len();
    let msg = signing_input(
        user_id,
        &safe_id,
        &title,
        listing.project_id.as_deref(),
        &transcript_hash,
        issued_at_ms,
        expires_at_ms,
        turn_count,
        archived_clean_count,
    );
    let Some(signature) = sign_with_key(SIGNING_KEY.as_ref(), &msg) else {
        return Err(HandoffRefusal::DiaryTainted);
    };

    Ok(ApprovedHandoffPayload {
        version: CONTRACT_VERSION,
        approved: true,
        classification: "clean".to_owned(),
        diary_tainted: false,
        chat_id: safe_id,
        account_id: user_id.to_owned(),
        title,
        project_id: listing.project_id,
        turn_count,
        archived_turn_count: archived_clean_count,
        transcript_hash,
        turns: clean_turns,
        issued_at_ms,
        expires_at_ms,
        issuer: ISSUER.to_owned(),
        signature,
    })
}

/// Evaluates eligibility and writes the signed clean payload to `sink` ONLY when proven clean.
/// On any refusal, `sink` receives `0` calls and `0` bytes.
pub fn dispatch_earlier_handoff_to_t3(
    data_dir: &Path,
    user_id: &str,
    raw_chat_id: &str,
    now_ms: i64,
    sink: &dyn T3HandoffSink,
) -> Result<ApprovedHandoffPayload, HandoffRefusal> {
    let approved = evaluate_earlier_handoff(data_dir, user_id, raw_chat_id, now_ms)?;
    let Ok(bytes) = serde_json::to_vec(&approved) else {
        return Err(HandoffRefusal::DiaryTainted);
    };
    if sink.write_clean_handoff(&bytes).is_err() {
        return Err(HandoffRefusal::DiaryTainted);
    }
    Ok(approved)
}

fn no_store_json(status: StatusCode, body: &serde_json::Value) -> Response<Body> {
    let mut res = reply::json(status, body, true);
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// HTTP handler for `POST /api/chats/{chatId}/earlier-handoff`.
pub async fn serve(app: &Arc<App>, req: Request<Body>) -> Response<Body> {
    let (parts, body) = req.into_parts();
    let raw_path = parts.uri.path().to_owned();
    let norm_path = identity::whatwg_pathname_of(&parts.uri);
    if norm_path.as_deref() != Some(raw_path.as_str()) {
        return no_store_json(
            StatusCode::BAD_REQUEST,
            &json!({ "ok": false, "eligible": false, "code": "invalid_path", "error": "invalid chat path" }),
        );
    }
    let Some(raw_chat_id) = extract_chat_id(&raw_path).map(str::to_owned) else {
        return no_store_json(
            StatusCode::NOT_FOUND,
            &json!({ "ok": false, "error": "not found" }),
        );
    };
    let Some(data_dir) = app.config.data_dir.clone() else {
        return Rejection::Unavailable.into_response();
    };
    let creds = identity::creds_of(&parts);
    let layer = Arc::clone(&app.identity);
    let now = identity::now_ms();
    let gate_path = raw_path;
    let authn =
        match tokio::task::spawn_blocking(move || layer.gate_blocking(&creds, &gate_path, now))
            .await
        {
            Ok(Ok(id)) => id,
            Ok(Err(rejection)) => return rejection.into_response(),
            Err(_) => return Rejection::Unavailable.into_response(),
        };

    if parts.method != Method::POST {
        return no_store_json(
            StatusCode::METHOD_NOT_ALLOWED,
            &json!({ "ok": false, "error": "method not allowed" }),
        );
    }

    if axum::body::to_bytes(body, MAX_BODY_BYTES).await.is_err() {
        return no_store_json(
            StatusCode::PAYLOAD_TOO_LARGE,
            &json!({ "ok": false, "error": "request body too large" }),
        );
    }

    let user_id = authn.user.id;
    let outcome = tokio::task::spawn_blocking(move || {
        evaluate_earlier_handoff(&data_dir, &user_id, &raw_chat_id, now)
    })
    .await;

    match outcome {
        Ok(Ok(payload)) => match serde_json::to_value(&payload) {
            Ok(val) => no_store_json(StatusCode::OK, &val),
            Err(_) => no_store_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({ "ok": false, "error": "Internal error" }),
            ),
        },
        Ok(Err(HandoffRefusal::InvalidChatId)) => no_store_json(
            StatusCode::BAD_REQUEST,
            &json!({ "ok": false, "eligible": false, "code": "invalid_chat_id", "error": "invalid chat id" }),
        ),
        Ok(Err(HandoffRefusal::DiaryTainted)) => no_store_json(
            StatusCode::FORBIDDEN,
            &json!({
                "ok": false,
                "eligible": false,
                "code": "diary_tainted",
                "error": "This earlier chat cannot be handed off outside Noevia's local path."
            }),
        ),
        Err(_) => no_store_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({ "ok": false, "error": "Internal error" }),
        ),
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const USER: &str = "11111111-2222-4333-8444-555555555555";
    const NOW: i64 = 1_791_600_933_849;

    struct SpySink {
        writes: AtomicUsize,
        bytes: AtomicUsize,
    }

    impl SpySink {
        fn new() -> Self {
            Self {
                writes: AtomicUsize::new(0),
                bytes: AtomicUsize::new(0),
            }
        }
    }

    impl T3HandoffSink for SpySink {
        fn write_clean_handoff(&self, payload_json: &[u8]) -> Result<(), String> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            self.bytes.fetch_add(payload_json.len(), Ordering::SeqCst);
            Ok(())
        }
    }

    fn setup_user(root: &Path) -> std::path::PathBuf {
        let dir = root.join("users").join(USER);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn clean_chat_with_archived_turns_gets_signed_approved_payload() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = setup_user(tmp.path());
        std::fs::write(
            dir.join("free-chats.json"),
            r#"[{"id":"clean-1","title":"Tomatoes"}]"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("history-clean-1.archive.jsonl"),
            "{\"role\":\"user\",\"content\":\"First archived question\"}\n{\"role\":\"assistant\",\"content\":\"First archived answer\"}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("history-clean-1.json"),
            r#"{"history":[{"role":"user","content":"Follow up"},{"role":"assistant","content":"Clean reply"}]}"#,
        )
        .unwrap();

        let sink = SpySink::new();
        let approved = dispatch_earlier_handoff_to_t3(tmp.path(), USER, "clean-1", NOW, &sink)
            .expect("proven clean chat should be approved");
        assert!(approved.approved);
        assert!(!approved.diary_tainted);
        assert_eq!(approved.classification, "clean");
        assert_eq!(approved.archived_turn_count, 2);
        assert_eq!(approved.turn_count, 4);
        assert!(verify_handoff_signature(&approved));
        assert_eq!(sink.writes.load(Ordering::SeqCst), 1);
        assert!(sink.bytes.load(Ordering::SeqCst) > 0);
    }

    #[test]
    fn archived_diary_turn_is_refused_with_zero_t3_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = setup_user(tmp.path());
        std::fs::write(
            dir.join("free-chats.json"),
            r#"[{"id":"archived-diary","title":"Ordinary title"}]"#,
        )
        .unwrap();
        // Archived turn used a Diary tool; active transcript looks completely clean!
        std::fs::write(
            dir.join("history-archived-diary.archive.jsonl"),
            "{\"role\":\"user\",\"content\":\"Check my notes\"}\n{\"role\":\"assistant\",\"content\":\"Done\",\"toolCalls\":[{\"name\":\"diary_read\",\"status\":\"done\"}]}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("history-archived-diary.json"),
            r#"{"history":[{"role":"user","content":"How is the weather?"},{"role":"assistant","content":"Sunny."}]}"#,
        )
        .unwrap();

        let sink = SpySink::new();
        let err = dispatch_earlier_handoff_to_t3(tmp.path(), USER, "archived-diary", NOW, &sink)
            .unwrap_err();
        assert_eq!(err, HandoffRefusal::DiaryTainted);
        assert_eq!(sink.writes.load(Ordering::SeqCst), 0);
        assert_eq!(sink.bytes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn unclassified_and_unlisted_chats_fail_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = setup_user(tmp.path());
        std::fs::write(
            dir.join("free-chats.json"),
            r#"[{"id":"unclassified-meta","title":"Unknown","classification":"unclassified"},{"id":"no-transcript","title":"Missing file"}]"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("history-unclassified-meta.json"),
            r#"{"history":[{"role":"user","content":"Hello"}]}"#,
        )
        .unwrap();

        let sink = SpySink::new();
        assert_eq!(
            dispatch_earlier_handoff_to_t3(tmp.path(), USER, "unclassified-meta", NOW, &sink),
            Err(HandoffRefusal::DiaryTainted)
        );
        assert_eq!(
            dispatch_earlier_handoff_to_t3(tmp.path(), USER, "no-transcript", NOW, &sink),
            Err(HandoffRefusal::DiaryTainted)
        );
        assert_eq!(
            dispatch_earlier_handoff_to_t3(tmp.path(), USER, "ghost-chat", NOW, &sink),
            Err(HandoffRefusal::DiaryTainted)
        );
        assert_eq!(sink.writes.load(Ordering::SeqCst), 0);
        assert_eq!(sink.bytes.load(Ordering::SeqCst), 0);
    }

    fn signed_fixture() -> ApprovedHandoffPayload {
        let tmp = tempfile::tempdir().unwrap();
        let dir = setup_user(tmp.path());
        std::fs::write(
            dir.join("free-chats.json"),
            r#"[{"id":"clean-sig","title":"Tomatoes"}]"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("history-clean-sig.archive.jsonl"),
            "{\"role\":\"user\",\"content\":\"First question\"}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("history-clean-sig.json"),
            r#"{"history":[{"role":"assistant","content":"Clean reply"}]}"#,
        )
        .unwrap();
        evaluate_earlier_handoff(tmp.path(), USER, "clean-sig", NOW).unwrap()
    }

    #[test]
    fn tampered_turns_fail_verification() {
        let base = signed_fixture();
        assert!(verify_handoff_signature(&base));

        let mut mutated_content = base.clone();
        mutated_content.turns[0].content = "Injected transcript".to_owned();
        assert!(!verify_handoff_signature(&mutated_content));

        let mut bad_role = base.clone();
        bad_role.turns[0].role = "tool".to_owned();
        assert!(!verify_handoff_signature(&bad_role));

        let mut empty_turns = base.clone();
        empty_turns.turns.clear();
        empty_turns.turn_count = 0;
        empty_turns.archived_turn_count = 0;
        assert!(!verify_handoff_signature(&empty_turns));

        let mut replaced_with_rehash = base;
        replaced_with_rehash.turns[1].content = "Swapped reply".to_owned();
        replaced_with_rehash.transcript_hash =
            compute_transcript_hash(&replaced_with_rehash.turns).unwrap();
        assert!(!verify_handoff_signature(&replaced_with_rehash));
    }

    #[test]
    fn tampered_turn_count_and_archived_count_fail_verification() {
        let base = signed_fixture();

        let mut wrong_turn_count = base.clone();
        wrong_turn_count.turn_count += 1;
        assert!(!verify_handoff_signature(&wrong_turn_count));

        let mut archived_gt_total = base;
        archived_gt_total.archived_turn_count = archived_gt_total.turn_count + 1;
        assert!(!verify_handoff_signature(&archived_gt_total));
    }

    #[test]
    fn tampered_title_and_project_id_fail_verification() {
        let base = signed_fixture();

        let mut bad_title = base.clone();
        bad_title.title = "Spoofed title".to_owned();
        assert!(!verify_handoff_signature(&bad_title));

        let mut added_project = base.clone();
        added_project.project_id = Some("proj-evil".to_owned());
        assert!(!verify_handoff_signature(&added_project));

        let mut empty_project = base;
        empty_project.project_id = Some(String::new());
        assert!(!verify_handoff_signature(&empty_project));

        let a = signing_input("acct", "c|1", "t", None, "hash", 1, 2, 1, 0);
        let b = signing_input("acct", "c", "1|t", None, "hash", 1, 2, 1, 0);
        assert_ne!(a, b);
    }

    #[test]
    fn non_storage_tool_with_diary_path_or_private_source_fails_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = setup_user(tmp.path());
        std::fs::write(
            dir.join("free-chats.json"),
            r#"[{"id":"non-storage-path","title":"Ordinary"},{"id":"non-storage-fn-args","title":"Ordinary"},{"id":"non-storage-source","title":"Ordinary"},{"id":"clean-tool","title":"Ordinary"}]"#,
        )
        .unwrap();
        // Non-storage-named tool carrying a synthetic Diary path in `arguments`.
        std::fs::write(
            dir.join("history-non-storage-path.json"),
            r#"{"history":[{"role":"user","content":"Check that note"},{"role":"assistant","content":"Done","toolCalls":[{"name":"custom_fetcher","arguments":{"path":"Documents/Diary/2026-01-01.md"}}]}]}"#,
        )
        .unwrap();
        // Non-storage-named tool carrying a synthetic Diary path in `function.arguments` (JSON string).
        std::fs::write(
            dir.join("history-non-storage-fn-args.json"),
            r#"{"history":[{"role":"user","content":"Check that note"},{"role":"assistant","content":"Done","toolCalls":[{"function":{"name":"helper_lookup","arguments":"{\"path\":\"../cowork-diary-extras/note.md\"}"}}]}]}"#,
        )
        .unwrap();
        // Non-storage-named tool with benign args but explicitly non-public source metadata.
        std::fs::write(
            dir.join("history-non-storage-source.json"),
            r#"{"history":[{"role":"user","content":"Read item 42"},{"role":"assistant","content":"Done","toolCalls":[{"name":"custom_reader","source":{"serverId":"custom-files","fileAccess":"sees_files"},"args":{"id":"42"}}]}]}"#,
        )
        .unwrap();
        // Positive control: benign non-storage tool with ordinary query and no private source.
        std::fs::write(
            dir.join("history-clean-tool.json"),
            r#"{"history":[{"role":"user","content":"Basil care"},{"role":"assistant","content":"Needs sun.","toolCalls":[{"name":"web_search","arguments":{"query":"how to grow basil"}}]}]}"#,
        )
        .unwrap();

        let sink = SpySink::new();
        for chat_id in [
            "non-storage-path",
            "non-storage-fn-args",
            "non-storage-source",
        ] {
            assert_eq!(
                dispatch_earlier_handoff_to_t3(tmp.path(), USER, chat_id, NOW, &sink),
                Err(HandoffRefusal::DiaryTainted),
                "{chat_id} must fail closed"
            );
        }
        assert_eq!(sink.writes.load(Ordering::SeqCst), 0);
        assert_eq!(sink.bytes.load(Ordering::SeqCst), 0);

        let approved = dispatch_earlier_handoff_to_t3(tmp.path(), USER, "clean-tool", NOW, &sink)
            .expect("benign tool call without private path or source should pass");
        assert!(approved.approved);
        assert_eq!(sink.writes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn missing_signing_key_fails_closed() {
        let base = signed_fixture();
        assert_eq!(sign_with_key(None, "noevia:earlier-handoff:v1|test"), None);
        assert!(!verify_with_key(
            None,
            "noevia:earlier-handoff:v1|test",
            &base.signature
        ));
        assert!(!verify_handoff_signature_with_key(None, &base));
    }
}
