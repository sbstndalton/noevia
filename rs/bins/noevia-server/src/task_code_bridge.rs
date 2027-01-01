//! H30: Tasks -> Code Agent -> Watched-in-Tasks + Channels per Work Type.
//!
//! Bridges the Tasks surface (`/api/agents/runs`, `/api/agents/feed`, `#channels`) with the real
//! Code harness (`code_routes` + `server_projects::task_journals`):
//! 1. Canonical per-work-type channels (`code`, `research`, `writing`, `ops`, `general` -> `tasks`)
//!    with deterministic classification and explicit `#channel` preservation.
//! 2. Person-auth verified (`started_by_person`) + `CodeHarness`-authorized + Diary-taint-refused
//!    launch of a real Code agent from `POST /api/agents/runs`, linked bidirectionally to its
//!    parent Task run.
//! 3. Live journal projection on `GET /api/agents/runs/{id}` and `GET /api/agents/runs` (progress,
//!    step timeline, waiting approvals, diff summary, result summary), idempotent terminal sync
//!    into the channel feed, and cancel propagation from `POST /api/agents/runs/{id}/cancel`.

use crate::agents_runner::{ChannelContext, Service, TaskSpec};
use crate::{code_routes, identity, reply, task_routes, App};
use axum::{
    body::Body,
    http::{Response, StatusCode},
};
use js_json::JValue;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use server_agents::{Channel, NewFeed, Run, Store};
use server_projects::task_journals::{self as journals, Found, Surface};
use std::sync::Arc;

pub const WORK_TYPE_CHANNEL_CODE: &str = "code";
pub const WORK_TYPE_CHANNEL_RESEARCH: &str = "research";
pub const WORK_TYPE_CHANNEL_WRITING: &str = "writing";
pub const WORK_TYPE_CHANNEL_OPS: &str = "ops";
pub const WORK_TYPE_CHANNEL_GENERAL: &str = "tasks";

const BRIDGE_META_FILE: &str = "bridge.json";
const MAX_SUMMARY_CHARS: usize = 1200;

/// Canonical work types supported by the Tasks surface and per-type channel router.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskWorkType {
    Code,
    Research,
    Writing,
    Ops,
    General,
}

impl TaskWorkType {
    pub const fn as_str(self) -> &'static str {
        match self {
            TaskWorkType::Code => "code",
            TaskWorkType::Research => "research",
            TaskWorkType::Writing => "writing",
            TaskWorkType::Ops => "ops",
            TaskWorkType::General => "general",
        }
    }

    pub const fn default_channel(self) -> &'static str {
        default_channel_for_work_type(self)
    }

    /// Parses an explicit non-auto work type identifier.
    pub fn parse_explicit(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "code" => Some(TaskWorkType::Code),
            "research" => Some(TaskWorkType::Research),
            "writing" => Some(TaskWorkType::Writing),
            "ops" => Some(TaskWorkType::Ops),
            "general" => Some(TaskWorkType::General),
            _ => None,
        }
    }

    /// Maps a canonical typed channel slug back to its work type.
    pub fn from_channel_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            WORK_TYPE_CHANNEL_CODE => Some(TaskWorkType::Code),
            WORK_TYPE_CHANNEL_RESEARCH => Some(TaskWorkType::Research),
            WORK_TYPE_CHANNEL_WRITING => Some(TaskWorkType::Writing),
            WORK_TYPE_CHANNEL_OPS => Some(TaskWorkType::Ops),
            _ => None,
        }
    }

    pub const fn default_persona(self) -> &'static str {
        match self {
            TaskWorkType::Code => "Coding tasks and repository changes.",
            TaskWorkType::Research => "Research, comparisons, and source-backed investigation.",
            TaskWorkType::Writing => "Drafting, editing, and written documents.",
            TaskWorkType::Ops => "Infrastructure, backups, monitoring, and operations.",
            TaskWorkType::General => "",
        }
    }
}

/// Maps each canonical [`TaskWorkType`] to its default `#channel` slug.
pub const fn default_channel_for_work_type(work_type: TaskWorkType) -> &'static str {
    match work_type {
        TaskWorkType::Code => WORK_TYPE_CHANNEL_CODE,
        TaskWorkType::Research => WORK_TYPE_CHANNEL_RESEARCH,
        TaskWorkType::Writing => WORK_TYPE_CHANNEL_WRITING,
        TaskWorkType::Ops => WORK_TYPE_CHANNEL_OPS,
        TaskWorkType::General => WORK_TYPE_CHANNEL_GENERAL,
    }
}

/// Deterministic output of [`classify_task_work_type`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkTypeClassification {
    pub work_type: TaskWorkType,
    pub default_channel: &'static str,
    pub resolved_channel: String,
    pub auto_channel: bool,
}

/// Bidirectional link persisted alongside a Task run (`agents-runs/<run_id>/bridge.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodeTaskLink {
    pub project_id: String,
    pub code_task_id: String,
    pub channel: String,
    pub work_type: TaskWorkType,
}

/// Per-run bridge metadata stored in `agents-runs/<run_id>/bridge.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunBridgeMeta {
    pub work_type: TaskWorkType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_task: Option<CodeTaskLink>,
}

/// Structured rejection produced by security gates in this module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeRejection {
    pub status: StatusCode,
    pub error: &'static str,
    pub code: &'static str,
}

impl BridgeRejection {
    pub const fn new(status: StatusCode, error: &'static str, code: &'static str) -> Self {
        Self {
            status,
            error,
            code,
        }
    }

    pub fn into_response(self) -> Response<Body> {
        reply::json(
            self.status,
            &json!({ "error": self.error, "code": self.code }),
            true,
        )
    }
}

/// Security wall 1: starting a Code agent from Tasks requires a signed-in browser session
/// (`started_by_person`). Device and service tokens are refused with `403`.
pub fn require_person_session_for_code_task(
    authn: &server_auth::Identity,
) -> Result<(), BridgeRejection> {
    if code_routes::started_by_person(authn) {
        Ok(())
    } else {
        Err(BridgeRejection::new(
            StatusCode::FORBIDDEN,
            "Starting a Code agent from Tasks requires a signed-in browser session.",
            "person_session_required",
        ))
    }
}

const DIARY_PROMPT_NEEDLES: &[&str] = &[
    "/var/lib/noevia-diary",
    "noevia-diary",
    "/var/lib/diaryro",
    "diaryro",
    "cowork/state/diary",
    "cowork-diary-extras",
    "cowork-chat-context-diary-",
    "notes to check",
    "diary://",
    "diary:/",
    "/api/diary",
    "/diary/",
    "diary_tainted",
    "diary-tainted",
    "diary_entry",
    "diary-entry",
];

fn decode_percent_once(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes.get(i) == Some(&b'%') {
            if let (Some(&h1), Some(&h2)) = (bytes.get(i + 1), bytes.get(i + 2)) {
                let d1 = (h1 as char).to_digit(16);
                let d2 = (h2 as char).to_digit(16);
                if let (Some(n1), Some(n2)) = (d1, d2) {
                    out.push(((n1 << 4) | n2) as u8);
                    i += 3;
                    continue;
                }
            }
        }
        if let Some(&b) = bytes.get(i) {
            out.push(b);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn collapse_slashes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_slash = false;
    for ch in input.chars() {
        let mapped = if ch == '\\' { '/' } else { ch };
        if mapped == '/' {
            if !prev_slash {
                out.push('/');
            }
            prev_slash = true;
        } else {
            out.push(mapped);
            prev_slash = false;
        }
    }
    out
}

fn diary_text_is_tainted(raw: &str) -> bool {
    let mut current = raw.to_owned();
    for _ in 0..6 {
        let folded = policy_leaves::diary_scope::normalise(&current);
        let slashed = collapse_slashes(&folded);
        for form in [folded.as_str(), slashed.as_str()] {
            if policy_leaves::diary_scope::is_diary_or_journal_marker(form)
                || DIARY_PROMPT_NEEDLES.iter().any(|needle| form.contains(needle))
            {
                return true;
            }
        }
        let decoded = decode_percent_once(&current);
        if decoded == current {
            break;
        }
        current = decoded;
    }
    false
}

/// Pure synchronous check for Diary taint in a Task->Code request's project, channel, prompt,
/// or optional repository identifier.
pub fn is_request_diary_tainted(
    prompt: &str,
    channel: Option<&str>,
    project_id: Option<&str>,
) -> bool {
    if let Some(pid) = project_id {
        let p = pid.trim();
        let norm = policy_leaves::diary_scope::normalise(p);
        if crate::chat_graph::is_diary_space(p)
            || crate::chat_graph::is_diary_space(&norm)
            || diary_text_is_tainted(p)
        {
            return true;
        }
    }
    if let Some(ch) = channel {
        let c = ch.trim();
        let norm = policy_leaves::diary_scope::normalise(c);
        if crate::chat_graph::is_diary_space(c)
            || crate::chat_graph::is_diary_space(&norm)
            || norm == "diary"
            || norm.starts_with("diary-")
            || norm.starts_with("diary_")
            || diary_text_is_tainted(c)
        {
            return true;
        }
    }
    diary_text_is_tainted(prompt)
}

/// Security wall 3: hard-refuses Diary-tainted requests/projects/channels/tenants with
/// `403 {"code":"diary_tainted"}`.
pub async fn refuse_if_diary_tainted(
    app: Option<&Arc<App>>,
    user: &str,
    prompt: &str,
    channel: Option<&str>,
    project_id: Option<&str>,
) -> Option<Response<Body>> {
    if is_request_diary_tainted(prompt, channel, project_id) {
        return Some(
            BridgeRejection::new(
                StatusCode::FORBIDDEN,
                "Diary-tainted tasks cannot start a Code agent.",
                "diary_tainted",
            )
            .into_response(),
        );
    }
    if let Some(app) = app {
        if crate::egress::refuse_if_tenant_tainted(app, user)
            .await
            .is_some()
        {
            return Some(
                BridgeRejection::new(
                    StatusCode::FORBIDDEN,
                    "Diary-tainted tenant cannot start a Code agent.",
                    "diary_tainted",
                )
                .into_response(),
            );
        }
    }
    None
}

fn has_ascii_word(haystack_lower: &str, needle: &str) -> bool {
    let h = haystack_lower.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return false;
    }
    let mut start = 0;
    while let Some(pos) = haystack_lower.get(start..).and_then(|s| s.find(needle)) {
        let abs = start + pos;
        let before_ok = abs == 0
            || h.get(abs.saturating_sub(1))
                .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_');
        let after_idx = abs + n.len();
        let after_ok = after_idx >= h.len()
            || h.get(after_idx)
                .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_');
        if before_ok && after_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn contains_any_phrase(haystack_lower: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| has_ascii_word(haystack_lower, p))
}

const CODE_SIGNALS: &[&str] = &[
    "refactor",
    "bugfix",
    "fix bug",
    "fix the bug",
    "implement",
    "unit test",
    "unit tests",
    "integration test",
    "pull request",
    "git commit",
    "git diff",
    "compile",
    "typescript",
    "rust",
    "cargo",
    "webpack",
    "api endpoint",
    "api route",
    "codebase",
    "repository",
    "debug",
    "stack trace",
    "syntax error",
    "coding",
    "write code",
    "patch",
];

const RESEARCH_SIGNALS: &[&str] = &[
    "research",
    "investigate",
    "compare",
    "benchmark",
    "literature",
    "deep dive",
    "find sources",
    "market analysis",
    "survey",
];

const WRITING_SIGNALS: &[&str] = &[
    "draft",
    "blog post",
    "article",
    "essay",
    "newsletter",
    "documentation",
    "copywriting",
    "proofread",
    "rewrite",
    "write an email",
    "write a letter",
    "write a post",
    "write a report",
];

const OPS_SIGNALS: &[&str] = &[
    "backup",
    "backups",
    "docker",
    "systemd",
    "nginx",
    "deploy",
    "deployment",
    "uptime",
    "cron",
    "log rotation",
    "ssl",
    "certificate",
    "homelab",
    "kubernetes",
    "disk health",
    "smart check",
    "server health",
];

/// Deterministic, pure classifier for Tasks -> WorkType -> Channel routing.
///
/// Precedence:
/// 1. Explicit `harness == "code"` -> `Code`.
/// 2. Explicit `work_type` (non-`"auto"`) -> that [`TaskWorkType`].
/// 3. Explicit `project_id` -> `Code`.
/// 4. Explicit `channel` matching a canonical typed channel (`code`/`research`/`writing`/`ops`).
/// 5. Deterministic prompt intent classification (`code` / `research` / `writing` / `ops`), else `General`.
///
/// Channel resolution: honors any explicit user `#channel` slug; otherwise routes to
/// [`default_channel_for_work_type`].
pub fn classify_task_work_type(
    prompt: &str,
    explicit_harness: Option<&str>,
    explicit_work_type: Option<&str>,
    explicit_channel: Option<&str>,
    project_id: Option<&str>,
) -> WorkTypeClassification {
    let norm_channel = explicit_channel
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let has_project = project_id.map(str::trim).is_some_and(|s| !s.is_empty());

    let work_type = if explicit_harness
        .map(str::trim)
        .is_some_and(|h| h.eq_ignore_ascii_case("code"))
    {
        TaskWorkType::Code
    } else if let Some(wt) = explicit_work_type
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
        .and_then(TaskWorkType::parse_explicit)
    {
        wt
    } else if has_project {
        TaskWorkType::Code
    } else if let Some(wt) = norm_channel
        .as_deref()
        .and_then(TaskWorkType::from_channel_slug)
    {
        wt
    } else {
        let lower = prompt.to_ascii_lowercase();
        if contains_any_phrase(&lower, CODE_SIGNALS) {
            TaskWorkType::Code
        } else if contains_any_phrase(&lower, RESEARCH_SIGNALS) {
            TaskWorkType::Research
        } else if contains_any_phrase(&lower, WRITING_SIGNALS) {
            TaskWorkType::Writing
        } else if contains_any_phrase(&lower, OPS_SIGNALS) {
            TaskWorkType::Ops
        } else {
            TaskWorkType::General
        }
    };

    let default_channel = default_channel_for_work_type(work_type);
    let (resolved_channel, auto_channel) = match norm_channel {
        Some(ch) => (ch, false),
        None => (default_channel.to_owned(), default_channel != WORK_TYPE_CHANNEL_GENERAL),
    };

    WorkTypeClassification {
        work_type,
        default_channel,
        resolved_channel,
        auto_channel,
    }
}

/// Ensures a per-work-type channel (`code`, `research`, `writing`, `ops`) exists in `store` for
/// `user` without colliding with any user-created channel of the same name.
pub fn ensure_work_type_channel(
    store: &Store,
    user: &str,
    work_type: TaskWorkType,
    channel_name: &str,
    now: i64,
) -> Result<Channel, server_agents::Error> {
    if let Some(existing) = store.channel_by_name(user, channel_name)? {
        return Ok(existing);
    }
    match store.create_channel_with(user, channel_name, work_type.default_persona(), now) {
        Ok(created) => Ok(created),
        Err(server_agents::Error::Conflict) => store
            .channel_by_name(user, channel_name)?
            .ok_or(server_agents::Error::Unavailable),
        Err(err) => Err(err),
    }
}

pub fn channel_context_from(ch: &Channel) -> ChannelContext {
    ChannelContext {
        channel_id: ch.id.clone(),
        project_id: ch.project_id.clone(),
        memory_namespace: ch.memory_namespace.clone(),
        worker_lane: ch.worker_lane.clone(),
        persona_prompt: ch.persona_prompt.clone(),
    }
}

/// Atomically persists `bridge.json` inside `agents-runs/<run_id>/` via temp file + rename.
pub fn save_run_bridge_meta(
    svc: &Service,
    run_id: &str,
    meta: &RunBridgeMeta,
) -> std::io::Result<()> {
    if !server_agents::id_shaped(run_id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid run id",
        ));
    }
    let dir = svc.run_dir(run_id);
    std::fs::create_dir_all(&dir)?;
    let bytes = serde_json::to_vec(meta)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tmp = dir.join(format!(".{BRIDGE_META_FILE}.tmp.{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, dir.join(BRIDGE_META_FILE))
}

/// Loads `bridge.json` from `agents-runs/<run_id>/`, if present.
pub fn load_run_bridge_meta(svc: &Service, run_id: &str) -> Option<RunBridgeMeta> {
    if !server_agents::id_shaped(run_id) {
        return None;
    }
    let bytes = std::fs::read(svc.run_dir(run_id).join(BRIDGE_META_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Projected step item matching `GET /api/agents/runs/{id}` `steps[]` format.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectedStep {
    pub id: String,
    pub label: String,
    pub state: String,
}

/// Projected diff/file-change summary from a Code task journal.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectedDiffSummary {
    pub tool_calls: u64,
    pub files_changed: u64,
    pub lines_changed: u64,
    pub changed_files: Vec<String>,
}

/// Live Task-run projection derived purely from a Code task's journal and approval card.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedCodeTask {
    pub code_status: String,
    pub task_state: &'static str,
    pub bucket: &'static str,
    pub stage: Option<String>,
    pub branch: Option<String>,
    pub error_code: Option<String>,
    pub reason: Option<String>,
    pub error_message: Option<String>,
    pub approval_detail: Option<String>,
    pub approval_card: Option<Value>,
    pub steps: Vec<ProjectedStep>,
    pub diff_summary: ProjectedDiffSummary,
    pub result_summary: Option<String>,
}

fn clip_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_owned()
    } else {
        let mut out: String = trimmed.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

fn jvalue_to_serde(v: &JValue) -> Value {
    match v {
        JValue::Undefined | JValue::Null => Value::Null,
        JValue::Bool(b) => Value::Bool(*b),
        JValue::Num(n) => serde_json::Number::from_f64(*n)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        JValue::Str(s) => Value::String(s.clone()),
        JValue::Arr(items) => Value::Array(items.iter().map(jvalue_to_serde).collect()),
        JValue::Obj(pairs) => {
            let mut map = Map::with_capacity(pairs.len());
            for (k, val) in pairs {
                if !matches!(val, JValue::Undefined) {
                    map.insert(k.clone(), jvalue_to_serde(val));
                }
            }
            Value::Object(map)
        }
    }
}

fn extract_result_summary(job: &journals::Job) -> Option<String> {
    if let Some(s) = job.result.as_str() {
        if !s.trim().is_empty() {
            return Some(clip_chars(s, MAX_SUMMARY_CHARS));
        }
    }
    for key in ["summary", "message", "output", "text"] {
        if let Some(s) = job.result.get(key).as_str() {
            if !s.trim().is_empty() {
                return Some(clip_chars(s, MAX_SUMMARY_CHARS));
            }
        }
    }
    if let Some(s) = job.assistant_output.get("text").as_str() {
        if !s.trim().is_empty() {
            return Some(clip_chars(s, MAX_SUMMARY_CHARS));
        }
    }
    if let Some(s) = job.assistant_output.as_str() {
        if !s.trim().is_empty() {
            return Some(clip_chars(s, MAX_SUMMARY_CHARS));
        }
    }
    None
}

fn extract_changed_files(job: &journals::Job) -> Vec<String> {
    let mut files = Vec::new();
    for key in ["changedFiles", "files"] {
        if let JValue::Arr(items) = job.result.get(key) {
            for item in items {
                let candidate = item
                    .as_str()
                    .or_else(|| item.get("path").as_str())
                    .or_else(|| item.get("file").as_str());
                if let Some(path) = candidate {
                    let p = path.trim();
                    if !p.is_empty() && !files.iter().any(|existing: &String| existing == p) {
                        files.push(p.to_owned());
                    }
                }
            }
        }
    }
    files
}

fn extract_diff_summary(job: &journals::Job) -> ProjectedDiffSummary {
    let work = journals::work_view(job);
    let total_calls = work
        .get("total")
        .as_num()
        .filter(|n| *n >= 0.0)
        .map_or(0, |n| n as u64);
    let mut files_changed: u64 = 0;
    let mut lines_changed: u64 = 0;
    if let JValue::Arr(steps) = work.get("steps") {
        for step in steps {
            if let Some(f) = step.get("files").as_num().filter(|n| *n > 0.0) {
                files_changed = files_changed.saturating_add(f as u64);
            }
            if let Some(l) = step.get("lines").as_num().filter(|n| *n > 0.0) {
                lines_changed = lines_changed.saturating_add(l as u64);
            }
        }
    }
    let changed_files = extract_changed_files(job);
    if files_changed == 0 && !changed_files.is_empty() {
        files_changed = changed_files.len() as u64;
    }
    ProjectedDiffSummary {
        tool_calls: total_calls,
        files_changed,
        lines_changed,
        changed_files,
    }
}

fn extract_approval_detail(approval: &JValue) -> Option<String> {
    if approval.is_nullish() {
        return None;
    }
    let action = approval
        .get("action")
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let detail = approval
        .get("detail")
        .as_str()
        .or_else(|| approval.get("reason").as_str())
        .or_else(|| approval.get("summary").as_str())
        .or_else(|| approval.get("title").as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (action, detail) {
        (Some(a), Some(d)) if a != d => Some(clip_chars(&format!("{a}: {d}"), 240)),
        (Some(a), _) => Some(clip_chars(a, 240)),
        (None, Some(d)) => Some(clip_chars(d, 240)),
        (None, None) => Some("Waiting for Code approval".to_owned()),
    }
}

fn project_steps(job: &journals::Job, task_state: &str, stage: Option<&str>) -> Vec<ProjectedStep> {
    if !job.steps.is_empty() {
        return job
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let id = s
                    .get("id")
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("code-step-{}", i + 1));
                let label = s
                    .get("title")
                    .as_str()
                    .or_else(|| s.get("label").as_str())
                    .or_else(|| s.get("name").as_str())
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| id.clone());
                let raw_state = s
                    .get("status")
                    .as_str()
                    .or_else(|| s.get("state").as_str())
                    .unwrap_or("");
                let state = match raw_state {
                    "done" | "completed" | "succeeded" => "done",
                    "failed" | "error" => "failed",
                    "running" | "in_progress" => {
                        if task_state == "done" {
                            "done"
                        } else if task_state == "failed" {
                            "failed"
                        } else {
                            "running"
                        }
                    }
                    _ => "pending",
                };
                ProjectedStep {
                    id,
                    label,
                    state: state.to_owned(),
                }
            })
            .collect();
    }

    let stage_label = stage
        .filter(|s| !s.is_empty())
        .map(|s| format!("Code agent ({s})"))
        .unwrap_or_else(|| "Run Code agent".to_owned());
    let (s1, s2, s3) = match task_state {
        "queued" => ("done", "pending", "pending"),
        "running" | "needs-input" => ("done", "running", "pending"),
        "done" => ("done", "done", "done"),
        "failed" => ("done", "failed", "pending"),
        _ => ("done", "pending", "pending"),
    };
    vec![
        ProjectedStep {
            id: "code-start".to_owned(),
            label: "Start Code agent".to_owned(),
            state: s1.to_owned(),
        },
        ProjectedStep {
            id: "code-work".to_owned(),
            label: stage_label,
            state: s2.to_owned(),
        },
        ProjectedStep {
            id: "code-result".to_owned(),
            label: "Deliver result".to_owned(),
            state: s3.to_owned(),
        },
    ]
}

/// Pure projection from a live Code task journal + approval card into the Tasks run model.
pub fn project_code_job_to_task_state(
    job: &journals::Job,
    approval: &JValue,
) -> ProjectedCodeTask {
    let raw_status = job.status.as_str().unwrap_or("queued");
    let has_approval = !approval.is_nullish() || job.waits().is_some();

    let (code_status, task_state, error_code, reason) = match raw_status {
        "waiting_approval" | "waiting" => (
            "waiting_approval".to_owned(),
            "needs-input",
            None,
            Some("waiting_approval".to_owned()),
        ),
        "done" | "completed" | "succeeded" => ("completed".to_owned(), "done", None, None),
        "failed" | "error" | "unreadable" => (
            raw_status.to_owned(),
            "failed",
            Some(
                job.cause
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("code_failed")
                    .to_owned(),
            ),
            None,
        ),
        "stuck" => (
            "stuck".to_owned(),
            "failed",
            Some("stuck".to_owned()),
            Some("stuck".to_owned()),
        ),
        "cancelled" | "canceled" | "aborted" => (
            "cancelled".to_owned(),
            "cancelled",
            Some("cancelled".to_owned()),
            None,
        ),
        "interrupted" => (
            "interrupted".to_owned(),
            "interrupted",
            Some("interrupted".to_owned()),
            if job.needs_reconcile {
                Some("needs_reconcile".to_owned())
            } else {
                None
            },
        ),
        "running" | "in_progress" | "planning" | "working" => {
            if has_approval {
                (
                    "waiting_approval".to_owned(),
                    "needs-input",
                    None,
                    Some("waiting_approval".to_owned()),
                )
            } else {
                ("running".to_owned(), "running", None, None)
            }
        }
        _ => {
            if has_approval {
                (
                    "waiting_approval".to_owned(),
                    "needs-input",
                    None,
                    Some("waiting_approval".to_owned()),
                )
            } else {
                ("queued".to_owned(), "queued", None, None)
            }
        }
    };

    let bucket = match task_state {
        "needs-input" => "needs-you",
        "queued" | "running" => "active",
        _ => "finished",
    };
    let stage = job
        .stage
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let branch = job
        .checkpoint
        .get("branch")
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let error_message = job
        .error
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clip_chars(s, 400));

    let effective_approval = if !approval.is_nullish() {
        approval.clone()
    } else {
        job.waits()
            .map_or(JValue::Null, journals::Parked::card)
    };
    let approval_detail = if task_state == "needs-input" {
        extract_approval_detail(&effective_approval)
    } else {
        None
    };
    let approval_card = if task_state == "needs-input" && !effective_approval.is_nullish() {
        Some(jvalue_to_serde(&effective_approval))
    } else {
        None
    };
    let steps = project_steps(job, task_state, stage.as_deref());
    let diff_summary = extract_diff_summary(job);
    let result_summary = extract_result_summary(job).or_else(|| {
        if task_state == "failed" {
            error_message.clone()
        } else {
            None
        }
    });

    ProjectedCodeTask {
        code_status,
        task_state,
        bucket,
        stage,
        branch,
        error_code,
        reason,
        error_message,
        approval_detail,
        approval_card,
        steps,
        diff_summary,
        result_summary,
    }
}

/// Applies a [`ProjectedCodeTask`] onto a Task run's JSON payload (`GET /api/agents/runs` or
/// `GET /api/agents/runs/{id}`).
pub fn apply_code_projection_to_run_json(
    run_json: &mut Value,
    link: &CodeTaskLink,
    proj: &ProjectedCodeTask,
    detailed: bool,
) {
    let Some(obj) = run_json.as_object_mut() else {
        return;
    };
    obj.insert("state".into(), json!(proj.task_state));
    obj.insert("bucket".into(), json!(proj.bucket));
    obj.insert("workType".into(), json!(link.work_type.as_str()));
    if let Some(r) = &proj.reason {
        obj.insert("reason".into(), json!(r));
    } else {
        obj.remove("reason");
    }
    if let Some(ec) = &proj.error_code {
        obj.insert("errorCode".into(), json!(ec));
    }
    if detailed {
        obj.insert("steps".into(), json!(proj.steps));
        obj.insert("resultSummary".into(), json!(proj.result_summary));
        obj.insert(
            "codeTask".into(),
            json!({
                "id": link.code_task_id,
                "projectId": link.project_id,
                "channel": link.channel,
                "status": proj.code_status,
                "stage": proj.stage,
                "branch": proj.branch,
                "approval": proj.approval_card,
                "approvalDetail": proj.approval_detail,
                "diffSummary": proj.diff_summary,
                "resultSummary": proj.result_summary,
                "error": proj.error_message,
            }),
        );
    } else {
        obj.insert(
            "codeTask".into(),
            json!({
                "id": link.code_task_id,
                "projectId": link.project_id,
                "channel": link.channel,
                "status": proj.code_status,
                "stage": proj.stage,
                "approvalDetail": proj.approval_detail,
                "resultSummary": proj.result_summary,
                "diffSummary": proj.diff_summary,
            }),
        );
    }
}

/// Syncs a projected Code task state into `server-agents::Store` (idempotently posting terminal
/// completion/failure into the right channel feed).
pub fn sync_projection_to_store(
    store: &Store,
    user: &str,
    run: &Run,
    link: &CodeTaskLink,
    proj: &ProjectedCodeTask,
    now: i64,
) {
    if !run.active() {
        return;
    }
    match proj.task_state {
        "running" | "needs-input" => {
            if run.state != proj.task_state || run.reason != proj.reason {
                let _ = store.set_state(
                    user,
                    &run.id,
                    proj.task_state,
                    proj.reason.as_deref(),
                    now,
                );
            }
        }
        "done" => {
            let body_text = proj
                .result_summary
                .clone()
                .unwrap_or_else(|| "Code task completed.".to_owned());
            let feed_body = json!({
                "body": body_text,
                "workType": link.work_type.as_str(),
                "codeTask": {
                    "id": link.code_task_id,
                    "projectId": link.project_id,
                    "status": proj.code_status,
                    "filesChanged": proj.diff_summary.files_changed,
                    "linesChanged": proj.diff_summary.lines_changed,
                    "changedFiles": proj.diff_summary.changed_files,
                },
            });
            let _ = store.finish_with_feed(
                user,
                &run.id,
                NewFeed {
                    run_id: Some(&run.id),
                    kind: "update",
                    channel: &link.channel,
                    title: &run.title,
                    body: &feed_body,
                },
                now,
            );
        }
        "failed" => {
            let err_text = proj
                .error_message
                .clone()
                .or_else(|| proj.result_summary.clone())
                .unwrap_or_else(|| "Code task failed.".to_owned());
            let feed_body = json!({
                "body": err_text,
                "source": "code",
                "workType": link.work_type.as_str(),
                "codeTask": {
                    "id": link.code_task_id,
                    "projectId": link.project_id,
                    "status": proj.code_status,
                },
            });
            let _ = store.fail_with_notice(
                user,
                &run.id,
                proj.error_code.as_deref().unwrap_or("code_failed"),
                NewFeed {
                    run_id: Some(&run.id),
                    kind: "alert",
                    channel: &link.channel,
                    title: &run.title,
                    body: &feed_body,
                },
                now,
            );
        }
        "cancelled" | "interrupted" => {
            let _ = store.finish(
                user,
                &run.id,
                proj.task_state,
                proj.error_code.as_deref(),
                now,
            );
        }
        _ => {}
    }
}

/// Reads the live Code task journal (and live approval facts when available), syncs SQLite state
/// + terminal channel feed item, and enriches `run_json` in place.
pub async fn enrich_run_json_from_code_journal(
    app: Option<&Arc<App>>,
    svc: &Arc<Service>,
    user: &str,
    run: &Run,
    run_json: &mut Value,
    detailed: bool,
) {
    let svc_io = Arc::clone(svc);
    let rid = run.id.clone();
    let meta = tokio::task::spawn_blocking(move || load_run_bridge_meta(&svc_io, &rid))
        .await
        .ok()
        .flatten();
    let Some(meta) = meta else {
        return;
    };
    if let Some(o) = run_json.as_object_mut() {
        o.insert("workType".into(), json!(meta.work_type.as_str()));
    }
    let Some(link) = meta.code_task else {
        return;
    };
    let data_dir = app
        .and_then(|a| a.config.data_dir.clone())
        .or_else(|| svc.data_dir().cloned());
    let Some(data_dir) = data_dir else {
        // Without a data_dir we still expose the link metadata.
        if let Some(o) = run_json.as_object_mut() {
            o.insert(
                "codeTask".into(),
                json!({
                    "id": link.code_task_id,
                    "projectId": link.project_id,
                    "channel": link.channel,
                }),
            );
        }
        return;
    };

    let approval_from_facts = match app {
        Some(a) => code_routes::facts(a, &data_dir, user)
            .await
            .map(|f| f.get("approvals").get(&link.code_task_id).clone())
            .unwrap_or(JValue::Undefined),
        None => JValue::Undefined,
    };

    let u_read = user.to_owned();
    let p_read = link.project_id.clone();
    let t_read = link.code_task_id.clone();
    let dir_read = data_dir.clone();
    let found = tokio::task::spawn_blocking(move || {
        journals::get(&dir_read, &u_read, Surface::Code, &p_read, &t_read)
    })
    .await
    .ok()
    .and_then(Result::ok);

    if let Some(Found::Task(job)) = found {
        let proj = project_code_job_to_task_state(&job, &approval_from_facts);
        let now = identity::now_ms();
        let store = Arc::clone(&svc.store);
        let u_sync = user.to_owned();
        let run_sync = run.clone();
        let link_sync = link.clone();
        let proj_sync = proj.clone();
        let _ = tokio::task::spawn_blocking(move || {
            sync_projection_to_store(&store, &u_sync, &run_sync, &link_sync, &proj_sync, now);
        })
        .await;
        apply_code_projection_to_run_json(run_json, &link, &proj, detailed);
    } else if let Some(o) = run_json.as_object_mut() {
        o.insert(
            "codeTask".into(),
            json!({
                "id": link.code_task_id,
                "projectId": link.project_id,
                "channel": link.channel,
            }),
        );
    }
}

/// Syncs active Code-linked runs for `user` before a state-filtered `GET /api/agents/runs?state=...`
/// query so newly running/waiting/completed Code tasks match the SQLite state filter immediately.
pub async fn sync_active_code_runs_for_user(
    app: Option<&Arc<App>>,
    svc: &Arc<Service>,
    user: &str,
) {
    let svc_q = Arc::clone(svc);
    let u_q = user.to_owned();
    let active = tokio::task::spawn_blocking(move || {
        svc_q
            .store
            .runs(&u_q, None, Some(false), 50)
            .map(|list| list.into_iter().filter(Run::active).collect::<Vec<_>>())
    })
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();

    for r in active {
        let mut scratch = Value::Object(Map::new());
        enrich_run_json_from_code_journal(app, svc, user, &r, &mut scratch, false).await;
    }
}

/// Input parameters for starting a real Code agent from `POST /api/agents/runs`.
pub struct StartLinkedCodeInput {
    pub prompt: String,
    pub title: String,
    pub project_id: String,
    pub repository: Option<String>,
    pub channel: String,
    pub explicit_channel: Option<String>,
    pub channel_context: Option<ChannelContext>,
    pub effort: String,
    pub approval: String,
    pub client_sent_at: Option<i64>,
    pub time_zone: Option<String>,
    pub trigger: &'static str,
}

/// Outcome returned when `POST /api/agents/runs` launches a Code agent linked to a Task run.
pub struct StartedLinkedCodeRun {
    pub run_id: String,
    pub channel: String,
    pub work_type: TaskWorkType,
    pub code_task_id: String,
    pub project_id: String,
}

/// Full security-gated Tasks -> Code Agent launch:
/// 1. Diary taint hard refusal (`403 diary_tainted`).
/// 2. Person browser-session requirement (`403 person_session_required`).
/// 3. `CodeHarness` enabled + admin/ownership gate (`code_flag` + `project_record`).
/// 4. Pre-checks `server-agents` admission, launches real Code agent (`code_routes::start_for_bridge`
///    with `person = true`), persists parent Task run + `CodeTaskLink` (rolling back the Code task
///    if `server-agents` admission races).
pub async fn start_linked_code_task(
    app: &Arc<App>,
    authn: &server_auth::Identity,
    svc: &Arc<Service>,
    input: StartLinkedCodeInput,
) -> Result<StartedLinkedCodeRun, Box<Response<Body>>> {
    let user = authn.user.id.as_str().to_owned();

    // 1. Diary taint hard refusal (prompt, channel, project_id, AND repository)
    if let Some(refused) = refuse_if_diary_tainted(
        Some(app),
        &user,
        &input.prompt,
        Some(&input.channel),
        Some(&input.project_id),
    )
    .await
    {
        return Err(Box::new(refused));
    }
    if input
        .repository
        .as_deref()
        .is_some_and(diary_text_is_tainted)
    {
        return Err(Box::new(
            BridgeRejection::new(
                StatusCode::FORBIDDEN,
                "Diary content cannot cross into Code mode.",
                "diary_tainted",
            )
            .into_response(),
        ));
    }

    // 2. Person browser-session wall (refuses device & service tokens with 403)
    if let Err(rej) = require_person_session_for_code_task(authn) {
        return Err(Box::new(rej.into_response()));
    }

    // 3. CodeHarness feature & caller authorization (exact code_routes gate)
    let admin = authn.user.role == server_auth::Role::Admin;
    match task_routes::code_flag(app, &user, admin).await {
        None => return Err(Box::new(task_routes::unreachable())),
        Some(task_routes::Facts::Off) => {
            return Err(Box::new(reply::error(
                StatusCode::NOT_FOUND,
                "Code mode is not enabled on this server.",
                true,
            )))
        }
        Some(task_routes::Facts::Member) => {
            return Err(Box::new(reply::error(
                StatusCode::FORBIDDEN,
                "Administrator required",
                true,
            )))
        }
        Some(task_routes::Facts::Admin(_)) => {
            return Err(Box::new(reply::error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Code service unavailable",
                true,
            )))
        }
        Some(task_routes::Facts::Front) => {}
    }

    if task_routes::no_code_for(&input.project_id) {
        return Err(Box::new(reply::error(
            StatusCode::NOT_FOUND,
            "project not found",
            true,
        )));
    }

    let Some(data_dir) = app.config.data_dir.clone() else {
        return Err(Box::new(reply::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Data directory not configured",
            true,
        )));
    };

    let record = {
        let (d, u, pid) = (data_dir.clone(), user.clone(), input.project_id.clone());
        let switch = app.config.rust_projects;
        tokio::task::spawn_blocking(move || task_routes::project_record(&d, &u, switch, &pid))
            .await
    };
    let record = match record {
        Ok(Ok(Some(r))) => r,
        Ok(Ok(None)) => {
            return Err(Box::new(reply::error(
                StatusCode::NOT_FOUND,
                "project not found",
                true,
            )))
        }
        Ok(Err(())) | Err(_) => {
            return Err(Box::new(reply::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Code request failed",
                true,
            )))
        }
    };

    let Ok(user_dir_path) = server_projects::store::user_dir(&data_dir, &user) else {
        return Err(Box::new(reply::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Code request failed",
            true,
        )));
    };
    let Some(dir_str) = user_dir_path.to_str().map(str::to_owned) else {
        return Err(Box::new(reply::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Code request failed",
            true,
        )));
    };

    // Pre-check server-agents admission and resolve/ensure channel AFTER code_flag + project auth
    // so unauthorized callers cannot auto-create `#code` before receiving 403/404.
    let now = identity::now_ms();
    let (resolved_channel_name, resolved_channel_context) = if input.channel_context.is_some() {
        (input.channel.clone(), input.channel_context)
    } else {
        let s_ch = Arc::clone(svc);
        let u_ch = user.clone();
        let lookup_ch = input.channel.clone();
        let explicit_ch = input.explicit_channel.clone();
        let ch_res = tokio::task::spawn_blocking(move || {
            if let Some(existing) = s_ch.store.channel_by_name(&u_ch, &lookup_ch)? {
                return Ok::<_, server_agents::Error>(Some(existing));
            }
            if explicit_ch.is_none() || explicit_ch.as_deref() == Some(WORK_TYPE_CHANNEL_CODE) {
                ensure_work_type_channel(&s_ch.store, &u_ch, TaskWorkType::Code, &lookup_ch, now)
                    .map(Some)
            } else {
                Ok(None)
            }
        })
        .await;
        match ch_res {
            Ok(Ok(Some(ch))) => (ch.name.clone(), Some(channel_context_from(&ch))),
            Ok(Ok(None)) => {
                return Err(Box::new(reply::json(
                    StatusCode::NOT_FOUND,
                    &json!({"error": "Channel not found.", "code": "channel_not_found"}),
                    true,
                )))
            }
            _ => {
                return Err(Box::new(reply::error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Agents are unavailable right now. Try again shortly.",
                    true,
                )))
            }
        }
    };

    {
        let s_adm = Arc::clone(svc);
        let u_adm = user.clone();
        let adm = tokio::task::spawn_blocking(move || {
            s_adm.store.check_run_admission(&u_adm, now, true, false)
        })
        .await;
        match adm {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(server_agents::Refusal::NotAllowed))) => {
                return Err(Box::new(reply::error(
                    StatusCode::NOT_FOUND,
                    "not found",
                    true,
                )))
            }
            Ok(Ok(Err(r))) => {
                return Err(Box::new(reply::json(
                    StatusCode::CONFLICT,
                    &json!({ "error": crate::agents_routes::refusal_text(r), "code": r.code() }),
                    true,
                )))
            }
            _ => {
                return Err(Box::new(reply::error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Agents are unavailable right now. Try again shortly.",
                    true,
                )))
            }
        }
    }

    // Resolve repository: explicit > project record > first registered server repo.
    let repo_id = input
        .repository
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            record
                .get("repository")
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .or_else(|| {
            let repos = code_routes::service(app).repositories();
            if let JValue::Arr(items) = repos {
                items
                    .first()
                    .and_then(|r| r.get("id").as_str())
                    .map(str::to_owned)
            } else {
                None
            }
        });

    let mut start_pairs: Vec<(String, JValue)> = vec![("prompt".into(), JValue::Str(input.prompt.clone()))];
    if let Some(repo) = repo_id {
        start_pairs.push(("repository".into(), JValue::Str(repo)));
    }
    if let Some(ts) = input.client_sent_at {
        start_pairs.push(("clientSentAt".into(), JValue::Num(ts as f64)));
    }
    if let Some(tz) = &input.time_zone {
        start_pairs.push(("clientTimeZone".into(), JValue::Str(tz.clone())));
    }
    let start_body = JValue::Obj(start_pairs);

    // 4. Launch real Code agent (`person = true` verified above!)
    let started = code_routes::start_for_bridge(
        app,
        dir_str.clone(),
        user.clone(),
        input.project_id.clone(),
        record,
        start_body,
        true,
    )
    .await?;

    let code_task_id = started
        .get("taskId")
        .as_str()
        .or_else(|| started.get("id").as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let Some(code_task_id) = code_task_id else {
        return Err(Box::new(reply::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Code task started without an id",
            true,
        )));
    };

    let link = CodeTaskLink {
        project_id: input.project_id.clone(),
        code_task_id: code_task_id.clone(),
        channel: resolved_channel_name.clone(),
        work_type: TaskWorkType::Code,
    };

    let spec = TaskSpec {
        reply_scope: None,
        prompt: input.prompt,
        harness: "code".to_owned(),
        effort: input.effort,
        approval: input.approval,
        client_sent_at: input.client_sent_at,
        time_zone: input.time_zone,
        channel: Some(resolved_channel_name.clone()),
        channel_context: resolved_channel_context,
    };

    let s_create = Arc::clone(svc);
    let u_create = user.clone();
    let ch_create = resolved_channel_name.clone();
    let title_create = input.title;
    let link_create = link.clone();
    let created = tokio::task::spawn_blocking(move || {
        s_create.create_linked_code_run(
            &u_create,
            &ch_create,
            &title_create,
            input.trigger,
            spec,
            link_create,
        )
    })
    .await;

    match created {
        Ok(Ok(Ok(run_id))) => Ok(StartedLinkedCodeRun {
            run_id,
            channel: resolved_channel_name,
            work_type: TaskWorkType::Code,
            code_task_id,
            project_id: input.project_id,
        }),
        Ok(Ok(Err(refusal))) => {
            // Roll back the launched Code task cleanly if server-agents raced.
            let _ = code_routes::cancel_for_bridge(app, dir_str, input.project_id, code_task_id).await;
            if refusal == server_agents::Refusal::NotAllowed {
                Err(Box::new(reply::error(
                    StatusCode::NOT_FOUND,
                    "not found",
                    true,
                )))
            } else {
                Err(Box::new(reply::json(
                    StatusCode::CONFLICT,
                    &json!({ "error": crate::agents_routes::refusal_text(refusal), "code": refusal.code() }),
                    true,
                )))
            }
        }
        _ => {
            let _ = code_routes::cancel_for_bridge(app, dir_str, input.project_id, code_task_id).await;
            Err(Box::new(reply::error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Agents are unavailable right now. Try again shortly.",
                true,
            )))
        }
    }
}

/// Cancels a linked Code task (if the Task run has a `CodeTaskLink`) when `POST /api/agents/runs/{id}/cancel`
/// is invoked. Returns `true` if a linked Code task was targeted.
pub async fn cancel_linked_code_task(
    app: Option<&Arc<App>>,
    svc: &Arc<Service>,
    user: &str,
    run_id: &str,
) -> bool {
    let svc_io = Arc::clone(svc);
    let rid = run_id.to_owned();
    let link = tokio::task::spawn_blocking(move || {
        load_run_bridge_meta(&svc_io, &rid).and_then(|m| m.code_task)
    })
    .await
    .ok()
    .flatten();
    let Some(link) = link else {
        return false;
    };
    let Some(app) = app else {
        return false;
    };
    let Some(data_dir) = app.config.data_dir.clone() else {
        return false;
    };
    let Ok(user_dir_path) = server_projects::store::user_dir(&data_dir, user) else {
        return false;
    };
    let Some(dir_str) = user_dir_path.to_str().map(str::to_owned) else {
        return false;
    };
    let cancel_ok = code_routes::cancel_for_bridge(
        app,
        dir_str,
        link.project_id.clone(),
        link.code_task_id.clone(),
    )
    .await
    .is_ok();

    let store = Arc::clone(&svc.store);
    let u = user.to_owned();
    let rid_audit = run_id.to_owned();
    let ctid = link.code_task_id;
    let now = identity::now_ms();
    let outcome_str = if cancel_ok { "ok" } else { "error" };
    let detail_code = if cancel_ok { None } else { Some("cancel_failed") };
    let _ = tokio::task::spawn_blocking(move || {
        let _ = store.audit(
            &u,
            now,
            &server_agents::Audit {
                run_id: Some(&rid_audit),
                actor: &u,
                action: "code_task.cancel",
                target: Some(&ctid),
                outcome: outcome_str,
                detail_code,
            },
        );
    })
    .await;
    cancel_ok
}

/// Checks whether a parsed journal file in `data_dir` exists for `user` / `project_id` / `code_task_id`.
#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod tests {
    use super::*;
    use crate::agents_routes;
    use axum::http::Request;
    use server_auth::{Credential, Identity, PublicUser, Role};
    use server_store::rusqlite::Connection;
    use sha2::{Digest, Sha256};
    use std::path::Path;

    const QA_ADMIN: &str = "11111111-1111-4111-8111-111111111111";
    const QA_OTHER: &str = "22222222-2222-4222-8222-222222222222";
    const QA_MEMBER: &str = "33333333-3333-4333-8333-333333333333";
    const CODE_TASK_UUID: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const CODE_TASK_CANCEL_UUID: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

    fn hex_sha(s: &str) -> String {
        Sha256::digest(s.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn test_identity(id: &str, role: Role, credential: Credential) -> Identity {
        Identity {
            user: PublicUser {
                id: id.to_owned(),
                username: format!("user-{id}"),
                display_name: "QA User".to_owned(),
                role,
                disabled: false,
                diary_enabled: false,
                onboarded: true,
            },
            account_role: role,
            credential,
        }
    }

    fn session_identity(id: &str, role: Role) -> Identity {
        test_identity(
            id,
            role,
            Credential::Session {
                id_hash: "h".into(),
                csrf_hash: "c".into(),
                credential_epoch: Some(1),
            },
        )
    }

    fn device_identity(id: &str, role: Role, client_name: &str) -> Identity {
        test_identity(
            id,
            role,
            Credential::Device {
                grant_id: "g1".into(),
                client_name: client_name.into(),
                expires_at: i64::MAX,
            },
        )
    }

    fn seed_test_app(extra_env: &[(&str, &str)]) -> (tempfile::TempDir, Arc<App>) {
        let dir = tempfile::tempdir().unwrap();
        let db = Connection::open(dir.path().join("cowork.db")).unwrap();
        db.execute_batch(include_str!(
            "../../../crates/server-store/tests/fixtures/node-schema.sql"
        ))
        .unwrap();
        let now = identity::now_ms();
        let csrf_hash = hex_sha("csrf-h30");
        for (uid, uname, role, sess_tok) in [
            (QA_ADMIN, "qa_admin", "admin", "sess-admin"),
            (QA_OTHER, "qa_other", "admin", "sess-other"),
            (QA_MEMBER, "qa_member", "member", "sess-member"),
        ] {
            db.execute(
                "INSERT INTO users(id, username, username_norm, display_name, role, password_hash, webauthn_user_id, created_at, updated_at) \
                 VALUES(?1, ?2, ?2, ?2, ?3, 'hash', ?1, ?4, ?4)",
                server_store::rusqlite::params![uid, uname, role, now],
            )
            .unwrap();
            db.execute(
                "INSERT INTO sessions(id_hash, user_id, csrf_hash, created_at, last_seen_at, expires_at, user_agent, ip) \
                 VALUES(?1, ?2, ?3, ?4, ?4, ?5, 'qa-browser', '127.0.0.1')",
                server_store::rusqlite::params![
                    hex_sha(sess_tok),
                    uid,
                    csrf_hash,
                    now,
                    now + 86_400_000
                ],
            )
            .unwrap();
        }
        // Device token (non-browser) for QA_ADMIN
        db.execute(
            "INSERT INTO device_grants(id, user_id, client_name, created_at, last_used_at, expires_at, ip, user_agent) \
             VALUES('dg-1', ?1, 'desktop-cli', ?2, ?2, ?3, '127.0.0.1', 'qa-cli')",
            server_store::rusqlite::params![QA_ADMIN, now, now + 86_400_000],
        )
        .unwrap();
        db.execute(
            "INSERT INTO device_tokens(token_hash, grant_id, kind, created_at, expires_at, used_at, replaced_by) \
             VALUES(?1, 'dg-1', 'access', ?2, ?3, NULL, NULL)",
            server_store::rusqlite::params![
                hex_sha("nva_device_token_h30"),
                now,
                now + 86_400_000
            ],
        )
        .unwrap();
        // Service token with `agent` scope (non-browser) for QA_ADMIN
        db.execute(
            "INSERT INTO device_grants(id, user_id, client_name, created_at, last_used_at, expires_at, ip, user_agent) \
             VALUES('sg-1', ?1, 'service:n8n:agent', ?2, ?2, ?3, '127.0.0.1', 'qa-svc')",
            server_store::rusqlite::params![QA_ADMIN, now, now + 86_400_000],
        )
        .unwrap();
        db.execute(
            "INSERT INTO device_tokens(token_hash, grant_id, kind, created_at, expires_at, used_at, replaced_by) \
             VALUES(?1, 'sg-1', 'access', ?2, ?3, NULL, NULL)",
            server_store::rusqlite::params![
                hex_sha("nvs_service_token_h30"),
                now,
                now + 86_400_000
            ],
        )
        .unwrap();
        db.execute(
            "INSERT INTO settings(key, value) VALUES('feature:codeHarness', 'true')",
            [],
        )
        .unwrap();
        drop(db);

        // Create user project directories and projects.json
        for uid in [QA_ADMIN, QA_OTHER, QA_MEMBER] {
            let udir = server_projects::store::user_dir(dir.path(), uid).unwrap();
            std::fs::create_dir_all(udir.join("jobs")).unwrap();
            std::fs::write(
                udir.join("projects.json"),
                json!({
                    "projects": [
                        {
                            "id": "proj-h30",
                            "name": "H30 Synthetic App",
                            "repository": "repo-h30"
                        }
                    ]
                })
                .to_string(),
            )
            .unwrap();
        }

        let data = dir.path().to_string_lossy().into_owned();
        let config = crate::config::Config::from_lookup(|k| match k {
            "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
            "UI_DATA_DIR" => Some(data.clone()),
            "NOEVIA_AGENTS_FEED" => Some("1".into()),
            "NOEVIA_FEATURE_NATIVE_CLIENT_AUTH" => Some("1".into()),
            "TRUST_PROXY" => Some("true".into()),
            "PUBLIC_ORIGIN" => Some("http://127.0.0.1:8080".into()),
            _ => extra_env
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_string()),
        })
        .unwrap();
        let app = App::new(config);
        // Allow both QA users in server-agents admin config
        let svc = app.agents.as_ref().expect("agents enabled");
        svc.store
            .put_admin(&server_agents::Admin {
                enabled: true,
                global_token_cap: server_agents::DEFAULT_GLOBAL_TOKEN_CAP,
                allowed_users: vec![
                    QA_ADMIN.to_owned(),
                    QA_OTHER.to_owned(),
                    QA_MEMBER.to_owned(),
                ],
                task_tools_enabled: true,
            })
            .unwrap();
        (dir, app)
    }

    /// Initializes the tenant's Code service store once (running startup crash-recovery on an
    /// empty `jobs/` directory) before tests seed synthetic live Code journals on disk.
    async fn warm_code_tenant(app: &Arc<App>, data_dir: &Path, user: &str) {
        let _ = code_routes::facts(app, data_dir, user).await;
    }

    fn write_journal(data_dir: &Path, user: &str, job_id: &str, events: &[Value]) {
        let path = server_projects::store::user_dir(data_dir, user)
            .unwrap()
            .join("jobs")
            .join(format!("{job_id}.jsonl"));
        let mut buf = String::new();
        for ev in events {
            buf.push_str(&ev.to_string());
            buf.push('\n');
        }
        std::fs::write(path, buf).unwrap();
    }

    async fn decode_resp(resp: Response<Body>) -> (u16, Value) {
        let status = resp.status().as_u16();
        let bytes = axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap();
        let v = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, v)
    }

    async fn serve_cookie(
        app: &Arc<App>,
        method: &str,
        uri: &str,
        session_token: &str,
        body: Value,
    ) -> (u16, Value) {
        let path = uri.split('?').next().unwrap_or(uri).to_owned();
        let raw = if method == "GET" {
            String::new()
        } else {
            body.to_string()
        };
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "127.0.0.1:8080")
            .header("origin", "http://127.0.0.1:8080")
            .header(
                "cookie",
                format!("cowork_session={session_token}; cowork_csrf=csrf-h30"),
            )
            .header("x-csrf-token", "csrf-h30")
            .header("content-type", "application/json")
            .body(Body::from(raw))
            .unwrap();
        decode_resp(agents_routes::serve(app, req, path).await).await
    }

    async fn serve_bearer(
        app: &Arc<App>,
        method: &str,
        uri: &str,
        bearer: &str,
        body: Value,
    ) -> (u16, Value) {
        let path = uri.split('?').next().unwrap_or(uri).to_owned();
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", crate::bearer::bearer(bearer).unwrap())
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        decode_resp(agents_routes::serve(app, req, path).await).await
    }

    #[test]
    fn channels_per_work_type_classification_and_explicit_channel_preservation() {
        // Explicit workType -> canonical channels
        let c_code = classify_task_work_type("Do task", None, Some("code"), None, None);
        assert_eq!(c_code.work_type, TaskWorkType::Code);
        assert_eq!(c_code.resolved_channel, "code");

        let c_research = classify_task_work_type("Do task", None, Some("research"), None, None);
        assert_eq!(c_research.work_type, TaskWorkType::Research);
        assert_eq!(c_research.resolved_channel, "research");

        let c_writing = classify_task_work_type("Do task", None, Some("writing"), None, None);
        assert_eq!(c_writing.work_type, TaskWorkType::Writing);
        assert_eq!(c_writing.resolved_channel, "writing");

        let c_ops = classify_task_work_type("Do task", None, Some("ops"), None, None);
        assert_eq!(c_ops.work_type, TaskWorkType::Ops);
        assert_eq!(c_ops.resolved_channel, "ops");

        let c_general = classify_task_work_type("Check priorities", None, Some("auto"), None, None);
        assert_eq!(c_general.work_type, TaskWorkType::General);
        assert_eq!(c_general.resolved_channel, "tasks");

        // Prompt intent classification
        let c_prompt_code = classify_task_work_type(
            "Refactor the Rust API endpoint and add unit tests",
            None,
            None,
            None,
            None,
        );
        assert_eq!(c_prompt_code.work_type, TaskWorkType::Code);
        assert_eq!(c_prompt_code.resolved_channel, "code");

        let c_prompt_research =
            classify_task_work_type("Research and compare local inference engines", None, None, None, None);
        assert_eq!(c_prompt_research.work_type, TaskWorkType::Research);
        assert_eq!(c_prompt_research.resolved_channel, "research");

        let c_prompt_writing =
            classify_task_work_type("Draft a newsletter for the homelab release", None, None, None, None);
        assert_eq!(c_prompt_writing.work_type, TaskWorkType::Writing);
        assert_eq!(c_prompt_writing.resolved_channel, "writing");

        let c_prompt_ops =
            classify_task_work_type("Verify docker backup cron and SSL certificate", None, None, None, None);
        assert_eq!(c_prompt_ops.work_type, TaskWorkType::Ops);
        assert_eq!(c_prompt_ops.resolved_channel, "ops");

        // Project ID implies Code -> #code
        let c_proj = classify_task_work_type("Ship the fix", None, None, None, Some("proj-h30"));
        assert_eq!(c_proj.work_type, TaskWorkType::Code);
        assert_eq!(c_proj.resolved_channel, "code");

        // Explicit user channel is always preserved even for code tasks
        let c_custom = classify_task_work_type(
            "Fix bug in router",
            Some("code"),
            None,
            Some("frontend-sprint"),
            Some("proj-h30"),
        );
        assert_eq!(c_custom.work_type, TaskWorkType::Code);
        assert_eq!(c_custom.default_channel, "code");
        assert_eq!(c_custom.resolved_channel, "frontend-sprint");
        assert!(!c_custom.auto_channel);
    }

    #[test]
    fn person_session_wall_rejects_device_and_service_tokens() {
        let browser = session_identity(QA_ADMIN, Role::Admin);
        assert!(require_person_session_for_code_task(&browser).is_ok());

        let device = device_identity(QA_ADMIN, Role::Member, "desktop-cli");
        let err_dev = require_person_session_for_code_task(&device).unwrap_err();
        assert_eq!(err_dev.status, StatusCode::FORBIDDEN);
        assert_eq!(err_dev.code, "person_session_required");

        let service = device_identity(QA_ADMIN, Role::Member, "service:n8n:agents.run");
        let err_svc = require_person_session_for_code_task(&service).unwrap_err();
        assert_eq!(err_svc.status, StatusCode::FORBIDDEN);
        assert_eq!(err_svc.code, "person_session_required");

        let legacy = test_identity(QA_ADMIN, Role::Admin, Credential::Legacy);
        let err_leg = require_person_session_for_code_task(&legacy).unwrap_err();
        assert_eq!(err_leg.status, StatusCode::FORBIDDEN);
    }

    #[test]
    fn diary_taint_detector_blocks_project_channel_and_prompt_paths() {
        assert!(is_request_diary_tainted("fix bug", None, Some("diary")));
        assert!(is_request_diary_tainted(
            "fix bug",
            None,
            Some("cowork-diary-extras")
        ));
        assert!(is_request_diary_tainted("fix bug", Some("diary"), Some("proj-h30")));
        assert!(is_request_diary_tainted(
            "fix bug",
            Some("diary-private"),
            Some("proj-h30")
        ));
        assert!(is_request_diary_tainted(
            "Read /var/lib/noevia-diary/entries.json and patch it",
            Some("code"),
            Some("proj-h30")
        ));
        assert!(!is_request_diary_tainted(
            "Refactor the Rust route handler",
            Some("code"),
            Some("proj-h30")
        ));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn end_to_end_tasks_to_code_watched_in_tasks_progress_approval_result_and_feed() {
        let (dir, app) = seed_test_app(&[]);
        warm_code_tenant(&app, dir.path(), QA_ADMIN).await;
        let svc = app.agents.as_ref().unwrap().clone();
        let now = identity::now_ms();

        // 1. Ensure #code channel via ensure_work_type_channel (reusable, no collision)
        let ch = ensure_work_type_channel(&svc.store, QA_ADMIN, TaskWorkType::Code, "code", now)
            .unwrap();
        assert_eq!(ch.name, "code");
        let ch_again =
            ensure_work_type_channel(&svc.store, QA_ADMIN, TaskWorkType::Code, "code", now)
                .unwrap();
        assert_eq!(ch.id, ch_again.id);

        // 2. Create linked Task run backed by a real Code task journal in #code
        let link = CodeTaskLink {
            project_id: "proj-h30".to_owned(),
            code_task_id: CODE_TASK_UUID.to_owned(),
            channel: "code".to_owned(),
            work_type: TaskWorkType::Code,
        };
        let spec = TaskSpec {
            reply_scope: None,
            prompt: "Implement H30 bridge handler".to_owned(),
            harness: "code".to_owned(),
            effort: "medium".to_owned(),
            approval: "ask".to_owned(),
            client_sent_at: None,
            time_zone: None,
            channel: Some("code".to_owned()),
            channel_context: Some(channel_context_from(&ch)),
        };
        let run_id = svc
            .create_linked_code_run(
                QA_ADMIN,
                "code",
                "Implement H30 bridge handler",
                "manual",
                spec,
                link,
            )
            .unwrap()
            .unwrap();

        // Stage A: queued
        write_journal(
            dir.path(),
            QA_ADMIN,
            CODE_TASK_UUID,
            &[json!({
                "job": CODE_TASK_UUID,
                "seq": 1,
                "at": now,
                "type": "job.created",
                "data": { "kind": "code", "projectId": "proj-h30", "capabilities": ["read", "edit"] }
            })],
        );
        let (st, v) = serve_cookie(
            &app,
            "GET",
            &format!("/api/agents/runs/{run_id}"),
            "sess-admin",
            Value::Null,
        )
        .await;
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["state"], "queued");
        assert_eq!(v["channel"], "code");
        assert_eq!(v["workType"], "code");
        assert_eq!(v["codeTask"]["id"], CODE_TASK_UUID);
        assert_eq!(v["codeTask"]["projectId"], "proj-h30");
        assert_eq!(v["codeTask"]["status"], "queued");

        // Cross-user isolation: QA_OTHER gets 404 on GET and POST cancel
        let (st_other, _) = serve_cookie(
            &app,
            "GET",
            &format!("/api/agents/runs/{run_id}"),
            "sess-other",
            Value::Null,
        )
        .await;
        assert_eq!(st_other, 404, "cross-user read must return 404");

        let (st_other_cancel, _) = serve_cookie(
            &app,
            "POST",
            &format!("/api/agents/runs/{run_id}/cancel"),
            "sess-other",
            json!({}),
        )
        .await;
        assert_eq!(st_other_cancel, 404, "cross-user cancel must return 404");

        // Stage B: running with steps & tool calls
        write_journal(
            dir.path(),
            QA_ADMIN,
            CODE_TASK_UUID,
            &[
                json!({
                    "job": CODE_TASK_UUID, "seq": 1, "at": now,
                    "type": "job.created",
                    "data": { "kind": "code", "projectId": "proj-h30", "capabilities": ["read", "edit"] }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 2, "at": now + 100,
                    "type": "job.started",
                    "data": { "request": "Implement H30 bridge handler" }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 3, "at": now + 200,
                    "type": "progress",
                    "data": { "stage": "edit" }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 4, "at": now + 300,
                    "type": "step.started",
                    "data": { "id": "s1", "title": "Inspect routes" }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 5, "at": now + 400,
                    "type": "step.completed",
                    "data": { "id": "s1", "failed": false }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 6, "at": now + 500,
                    "type": "step.started",
                    "data": { "id": "s2", "title": "Patch task_code_bridge.rs" }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 7, "at": now + 600,
                    "type": "tool.started",
                    "data": { "id": "t1" }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 8, "at": now + 700,
                    "type": "tool.completed",
                    "data": { "id": "t1", "files": 2, "lines": 48, "failed": false }
                }),
            ],
        );
        let (st, v) = serve_cookie(
            &app,
            "GET",
            &format!("/api/agents/runs/{run_id}"),
            "sess-admin",
            Value::Null,
        )
        .await;
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["state"], "running");
        assert_eq!(v["bucket"], "active");
        assert_eq!(v["codeTask"]["status"], "running");
        assert_eq!(v["codeTask"]["stage"], "edit");
        assert_eq!(v["codeTask"]["diffSummary"]["filesChanged"], 2);
        assert_eq!(v["codeTask"]["diffSummary"]["linesChanged"], 48);
        let steps = v["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0]["label"], "Inspect routes");
        assert_eq!(steps[0]["state"], "done");
        assert_eq!(steps[1]["label"], "Patch task_code_bridge.rs");
        assert_eq!(steps[1]["state"], "running");

        // Stage C: waiting_approval -> needs-input in Tasks
        write_journal(
            dir.path(),
            QA_ADMIN,
            CODE_TASK_UUID,
            &[
                json!({
                    "job": CODE_TASK_UUID, "seq": 1, "at": now,
                    "type": "job.created",
                    "data": { "kind": "code", "projectId": "proj-h30", "capabilities": ["read", "edit"] }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 2, "at": now + 100,
                    "type": "job.started",
                    "data": { "request": "Implement H30 bridge handler" }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 3, "at": now + 800,
                    "type": "approval.requested",
                    "data": {
                        "action": "edit_file",
                        "detail": "Modify src/bridge.rs",
                        "parked": { "id": "appr-h30", "kind": "asleep" }
                    }
                }),
            ],
        );
        let (st, v) = serve_cookie(
            &app,
            "GET",
            &format!("/api/agents/runs/{run_id}"),
            "sess-admin",
            Value::Null,
        )
        .await;
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["state"], "needs-input");
        assert_eq!(v["bucket"], "needs-you");
        assert_eq!(v["codeTask"]["status"], "waiting_approval");
        assert_eq!(
            v["codeTask"]["approvalDetail"],
            "edit_file: Modify src/bridge.rs"
        );

        // Also visible via GET /api/agents/runs?state=needs-input
        let (st_list, list_v) = serve_cookie(
            &app,
            "GET",
            "/api/agents/runs?state=needs-input",
            "sess-admin",
            Value::Null,
        )
        .await;
        assert_eq!(st_list, 200, "{list_v}");
        assert_eq!(list_v["runs"].as_array().unwrap().len(), 1);
        assert_eq!(list_v["runs"][0]["id"], run_id);
        assert_eq!(list_v["runs"][0]["codeTask"]["status"], "waiting_approval");

        // Stage D: completed -> done + resultSummary + synced ONCE into #code feed
        write_journal(
            dir.path(),
            QA_ADMIN,
            CODE_TASK_UUID,
            &[
                json!({
                    "job": CODE_TASK_UUID, "seq": 1, "at": now,
                    "type": "job.created",
                    "data": { "kind": "code", "projectId": "proj-h30", "capabilities": ["read", "edit"] }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 2, "at": now + 100,
                    "type": "job.started",
                    "data": { "request": "Implement H30 bridge handler" }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 3, "at": now + 200,
                    "type": "step.started",
                    "data": { "id": "s1", "title": "Implement bridge" }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 4, "at": now + 300,
                    "type": "step.completed",
                    "data": { "id": "s1", "failed": false }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 5, "at": now + 400,
                    "type": "tool.started",
                    "data": { "id": "t1" }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 6, "at": now + 500,
                    "type": "tool.completed",
                    "data": { "id": "t1", "files": 2, "lines": 64, "failed": false }
                }),
                json!({
                    "job": CODE_TASK_UUID, "seq": 7, "at": now + 900,
                    "type": "job.completed",
                    "data": {
                        "result": {
                            "summary": "H30 bridge implemented with passing tests.",
                            "files": ["src/task_code_bridge.rs", "src/agents_routes.rs"]
                        }
                    }
                }),
            ],
        );

        let (st, v) = serve_cookie(
            &app,
            "GET",
            &format!("/api/agents/runs/{run_id}"),
            "sess-admin",
            Value::Null,
        )
        .await;
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["state"], "done");
        assert_eq!(v["bucket"], "finished");
        assert_eq!(v["resultSummary"], "H30 bridge implemented with passing tests.");
        assert_eq!(
            v["codeTask"]["resultSummary"],
            "H30 bridge implemented with passing tests."
        );
        assert_eq!(v["codeTask"]["diffSummary"]["filesChanged"], 2);
        assert_eq!(v["codeTask"]["diffSummary"]["linesChanged"], 64);
        assert_eq!(
            v["codeTask"]["diffSummary"]["changedFiles"],
            json!(["src/task_code_bridge.rs", "src/agents_routes.rs"])
        );

        // Polling a second time must be idempotent (no duplicate feed items!)
        let (st2, _) = serve_cookie(
            &app,
            "GET",
            &format!("/api/agents/runs/{run_id}"),
            "sess-admin",
            Value::Null,
        )
        .await;
        assert_eq!(st2, 200);

        let (st_feed, feed_v) = serve_cookie(
            &app,
            "GET",
            "/api/agents/feed?channel=code",
            "sess-admin",
            Value::Null,
        )
        .await;
        assert_eq!(st_feed, 200, "{feed_v}");
        let items = feed_v["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "exactly one terminal feed item in #code");
        assert_eq!(items[0]["channel"], "code");
        assert_eq!(items[0]["runId"], run_id);
        assert_eq!(
            items[0]["body"],
            "H30 bridge implemented with passing tests."
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn http_security_walls_and_channel_routing_on_post_runs() {
        let (_dir, app) = seed_test_app(&[]);

        // 1. Non-browser device token refused (403) when starting a Code task
        let (st, v) = serve_bearer(
            &app,
            "POST",
            "/api/agents/runs",
            "nva_device_token_h30",
            json!({
                "kind": "task",
                "prompt": "Fix bug in handler",
                "workType": "code",
                "projectId": "proj-h30"
            }),
        )
        .await;
        assert_eq!(st, 403, "device token must be refused for Code task: {v}");
        assert_eq!(v["code"], "person_session_required");

        // 2. Service token refused (403) when starting a Code task
        let (st, v) = serve_bearer(
            &app,
            "POST",
            "/api/agents/runs",
            "nvs_service_token_h30",
            json!({
                "kind": "task",
                "prompt": "Fix bug in handler",
                "harness": "code",
                "projectId": "proj-h30"
            }),
        )
        .await;
        assert_eq!(st, 403, "service token must be refused for Code task: {v}");
        assert_eq!(v["code"], "person_session_required");

        // 3. Diary-tainted request/project/channel refused (403 diary_tainted)
        let (st, v) = serve_cookie(
            &app,
            "POST",
            "/api/agents/runs",
            "sess-admin",
            json!({
                "kind": "task",
                "prompt": "Inspect /var/lib/noevia-diary/secret.json",
                "workType": "code",
                "projectId": "proj-h30"
            }),
        )
        .await;
        assert_eq!(st, 403, "Diary-tainted prompt must be refused: {v}");
        assert_eq!(v["code"], "diary_tainted");

        let (st, v) = serve_cookie(
            &app,
            "POST",
            "/api/agents/runs",
            "sess-admin",
            json!({
                "kind": "task",
                "prompt": "Fix code",
                "workType": "code",
                "projectId": "cowork-diary-extras"
            }),
        )
        .await;
        assert_eq!(st, 403, "Diary project must be refused: {v}");
        assert_eq!(v["code"], "diary_tainted");

        // 3b. Non-admin member browser session refused (403 Administrator required via code_routes gate)
        let (st, _v) = serve_cookie(
            &app,
            "POST",
            "/api/agents/runs",
            "sess-member",
            json!({
                "kind": "task",
                "prompt": "Fix bug in handler",
                "workType": "code",
                "projectId": "proj-h30"
            }),
        )
        .await;
        assert_eq!(st, 403, "member must not start Code agent from Tasks");

        // 3c. harness="code" without projectId rejected with 400 project_required
        let (st, v) = serve_cookie(
            &app,
            "POST",
            "/api/agents/runs",
            "sess-admin",
            json!({
                "kind": "task",
                "prompt": "Fix bug in handler",
                "harness": "code"
            }),
        )
        .await;
        assert_eq!(st, 400, "harness=code without projectId must be 400: {v}");
        assert_eq!(v["code"], "project_required");

        // 4. Unknown harness still rejected with 400 harness_unsupported (backward compatibility)
        let (st, v) = serve_cookie(
            &app,
            "POST",
            "/api/agents/runs",
            "sess-admin",
            json!({
                "kind": "task",
                "prompt": "Run task",
                "harness": "unknown-harness"
            }),
        )
        .await;
        assert_eq!(st, 400, "unknown harness must remain 400: {v}");
        assert_eq!(v["code"], "harness_unsupported");

        // 5. Typed channel routing on POST /api/agents/runs (research -> #research)
        let (st, v) = serve_cookie(
            &app,
            "POST",
            "/api/agents/runs",
            "sess-admin",
            json!({
                "kind": "task",
                "prompt": "Research and compare local inference routers",
                "workType": "research"
            }),
        )
        .await;
        assert_eq!(st, 202, "research task should be accepted: {v}");
        assert_eq!(v["channel"], "research");
        assert_eq!(v["workType"], "research");
        let run_id = v["runId"].as_str().unwrap().to_owned();

        // Cancel that research run cleanly so slot frees up
        let (st_c, vc) = serve_cookie(
            &app,
            "POST",
            &format!("/api/agents/runs/{run_id}/cancel"),
            "sess-admin",
            json!({}),
        )
        .await;
        assert_eq!(st_c, 200, "{vc}");
        assert_eq!(vc["state"], "cancelled");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancel_propagates_from_task_run_to_linked_code_task() {
        let (dir, app) = seed_test_app(&[]);
        warm_code_tenant(&app, dir.path(), QA_ADMIN).await;
        let svc = app.agents.as_ref().unwrap().clone();
        let now = identity::now_ms();

        let ch = ensure_work_type_channel(&svc.store, QA_ADMIN, TaskWorkType::Code, "code", now)
            .unwrap();
        // Seed an active Code task journal on disk for QA_ADMIN
        write_journal(
            dir.path(),
            QA_ADMIN,
            CODE_TASK_CANCEL_UUID,
            &[
                json!({
                    "job": CODE_TASK_CANCEL_UUID, "seq": 1, "at": now,
                    "type": "job.created",
                    "data": { "kind": "code", "projectId": "proj-h30", "capabilities": ["read"] }
                }),
                json!({
                    "job": CODE_TASK_CANCEL_UUID, "seq": 2, "at": now + 10,
                    "type": "job.started",
                    "data": { "request": "Long running code change" }
                }),
            ],
        );

        let link = CodeTaskLink {
            project_id: "proj-h30".to_owned(),
            code_task_id: CODE_TASK_CANCEL_UUID.to_owned(),
            channel: "code".to_owned(),
            work_type: TaskWorkType::Code,
        };
        let spec = TaskSpec {
            reply_scope: None,
            prompt: "Long running code change".to_owned(),
            harness: "code".to_owned(),
            effort: "medium".to_owned(),
            approval: "ask".to_owned(),
            client_sent_at: None,
            time_zone: None,
            channel: Some("code".to_owned()),
            channel_context: Some(channel_context_from(&ch)),
        };
        let run_id = svc
            .create_linked_code_run(
                QA_ADMIN,
                "code",
                "Long running code change",
                "manual",
                spec,
                link,
            )
            .unwrap()
            .unwrap();

        // Cancel via POST /api/agents/runs/{id}/cancel
        let (st, v) = serve_cookie(
            &app,
            "POST",
            &format!("/api/agents/runs/{run_id}/cancel"),
            "sess-admin",
            json!({}),
        )
        .await;
        assert_eq!(st, 200, "{v}");
        assert_eq!(v["state"], "cancelled");
        assert_eq!(v["codeTaskCancelled"], true);

        // Verify the Code task journal itself recorded job.cancelled!
        let found = journals::get(
            dir.path(),
            QA_ADMIN,
            Surface::Code,
            "proj-h30",
            CODE_TASK_CANCEL_UUID,
        )
        .unwrap();
        match found {
            Found::Task(job) => {
                assert_eq!(
                    job.status.as_str(),
                    Some("cancelled"),
                    "linked Code journal must be cancelled"
                );
            }
            _ => panic!("expected Code task journal to remain readable"),
        }
    }

    #[test]
    fn diary_taint_blocks_encoded_backslash_zero_width_and_fullwidth_variants() {
        let bypass_probes = [
            "%2fvar%2flib%2fnoevia-diary%2fentry.md",
            "%252fvar%252flib%252fnoevia-diary%252fentry.md",
            "\\var\\lib\\noevia-diary\\entry.md",
            "cowork\\state\\diary\\note.txt",
            "/var/lib//noevia-diary/entry.md",
            "/var/lib/noevia\u{200b}-diary/entry.md",
            "\u{ff0f}var\u{ff0f}lib\u{ff0f}noevia-diary",
            "bare noevia-diary reference",
            "inspect diaryro mount",
            "cowork-chat-context-diary-123",
        ];
        for probe in bypass_probes {
            assert!(
                is_request_diary_tainted(probe, Some("code"), Some("proj-safe")),
                "Diary taint probe MUST be refused: {probe:?}"
            );
        }
        assert!(diary_text_is_tainted("repo/noevia-diary"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn recover_excluding_preserves_live_linked_code_run_and_stop_cancels_code_task() {
        let (dir, app) = seed_test_app(&[]);
        warm_code_tenant(&app, dir.path(), QA_ADMIN).await;
        let svc = app.agents.as_ref().unwrap().clone();
        let now = identity::now_ms();
        let ch =
            ensure_work_type_channel(&svc.store, QA_ADMIN, TaskWorkType::Code, "code", now)
                .unwrap();

        let code_tid = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
        write_journal(
            dir.path(),
            QA_ADMIN,
            code_tid,
            &[
                json!({
                    "job": code_tid, "seq": 1, "at": now - 10_000,
                    "type": "job.created",
                    "data": { "kind": "code", "projectId": "proj-h30", "capabilities": ["read"] }
                }),
                json!({
                    "job": code_tid, "seq": 2, "at": now - 9_000,
                    "type": "job.started",
                    "data": { "request": "Emergency stop test" }
                }),
            ],
        );

        let link = CodeTaskLink {
            project_id: "proj-h30".to_owned(),
            code_task_id: code_tid.to_owned(),
            channel: "code".to_owned(),
            work_type: TaskWorkType::Code,
        };
        let spec = TaskSpec {
            reply_scope: None,
            prompt: "Emergency stop test".to_owned(),
            harness: "code".to_owned(),
            effort: "medium".to_owned(),
            approval: "ask".to_owned(),
            client_sent_at: None,
            time_zone: None,
            channel: Some("code".to_owned()),
            channel_context: Some(channel_context_from(&ch)),
        };
        let run_id = svc
            .create_linked_code_run(QA_ADMIN, "code", "Emergency stop test", "manual", spec, link)
            .unwrap()
            .unwrap();

        // Simulate concurrent brief/task/schedule tick acquiring LOCK_FILE and recovering.
        let excluded = svc.active_linked_code_run_ids();
        assert!(excluded.contains(&run_id));
        let recovered = svc.store.recover_excluding(now + 1000, &excluded).unwrap();
        assert_eq!(recovered, 0, "live linked Code run must NOT be interrupted");
        let after_recover = svc.store.run(QA_ADMIN, &run_id).unwrap().unwrap();
        assert!(after_recover.active(), "linked Code run must stay active after recover_excluding");

        // Emergency stop (POST /api/agents/stop) must cancel BOTH the Task run AND the linked Code task!
        let (st, v) = serve_cookie(&app, "POST", "/api/agents/stop", "sess-admin", json!({})).await;
        assert_eq!(st, 200, "{v}");
        let found = journals::get(dir.path(), QA_ADMIN, Surface::Code, "proj-h30", code_tid).unwrap();
        match found {
            Found::Task(job) => {
                assert_eq!(
                    job.status.as_str(),
                    Some("cancelled"),
                    "emergency stop must propagate cancel to linked Code task"
                );
            }
            _ => panic!("expected Code task journal"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unauthorized_code_task_request_does_not_create_code_channel() {
        let (_dir, app) = seed_test_app(&[]);
        let svc = app.agents.as_ref().unwrap().clone();
        assert!(svc.store.channel_by_name(QA_MEMBER, "code").unwrap().is_none());
        let (st, _v) = serve_cookie(
            &app,
            "POST",
            "/api/agents/runs",
            "sess-member",
            json!({
                "kind": "task",
                "prompt": "Try to start code as non-admin member",
                "workType": "code",
                "projectId": "proj-h30",
            }),
        )
        .await;
        assert_eq!(st, 403);
        assert!(
            svc.store.channel_by_name(QA_MEMBER, "code").unwrap().is_none(),
            "unauthorized caller must NOT create #code channel"
        );
    }
}
