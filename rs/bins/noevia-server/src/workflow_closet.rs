//! Pure workflow-closet template engine, integer accuracy/speed benchmark comparator,
//! opt-in 5-outcome activity audit classifier, and fail-closed Axum handler layer
//! (Goal Item 78 Slices 1–2).
//!
//! Strictly OFF by default (`NOEVIA_WORKFLOW_CLOSET` unset or empty) and NOT wired to any live
//! route. Pure in-memory planning, classification, and handler logic: zero `std::fs`, zero
//! `std::process::Command`, zero network calls, zero `std::net` DNS lookups, zero auto-execution,
//! zero raw secret/protected-path echoing, and zero floating-point arithmetic (integer basis
//! points only).

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use axum::routing::any;
use axum::Router;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use server_auth::{Credential, Identity};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// Environment switch enabling the workflow closet engine (unset or empty = OFF).
pub const WORKFLOW_CLOSET_ENV: &str = "NOEVIA_WORKFLOW_CLOSET";

/// Hard bounds on text blanks, URLs, activity fields, HTTP body, and thinking token budgets.
pub const MAX_TEXT_BLANK_LEN: usize = 160;
pub const MAX_URL_LEN: usize = 512;
pub const MAX_ACTIVITY_LABEL_LEN: usize = 120;
pub const MAX_ACTIVITY_NOTES_LEN: usize = 240;
pub const MAX_BLANKS_PER_REQUEST: usize = 16;
pub const MAX_WORKFLOW_CLOSET_REQUEST_BYTES: usize = 32 * 1024;
pub const DEFAULT_MAX_GAP_THINKING_TOKENS: u32 = 2_048;
pub const MAX_BPS: u16 = 10_000;

/// Security headers stamped on EVERY workflow-closet HTTP response.
pub const WORKFLOW_CLOSET_CACHE_CONTROL: &str = "no-store";
pub const WORKFLOW_CLOSET_X_CONTENT_TYPE_OPTIONS: &str = "nosniff";
pub const WORKFLOW_CLOSET_X_FRAME_OPTIONS: &str = "DENY";
pub const WORKFLOW_CLOSET_CSP: &str = "default-src 'none'; frame-ancestors 'none'";
pub const WORKFLOW_CLOSET_REFERRER_POLICY: &str = "no-referrer";

/// Fail-closed sensitive/Diary/private/secret markers rejected from blanks and activity audits.
const FORBIDDEN_PRIVACY_MARKERS: &[&str] = &[
    "noevia-diary",
    "noevia_diary",
    "diaryro",
    "cowork/state/diary",
    "notes to check",
    "notes-to-check",
    "notes_to_check",
    "diary.db",
    "diary.sqlite",
    "diary-vault",
    "diary_vault",
    "diary-origin",
    "diary/entries",
    "var/lib/diary",
    "novie-home",
    "novie_home",
    "home/novie",
    "novie-memory",
    "novie_memory",
    "novie/dreams",
    "novie-dreams",
    "her-dreams",
    "her_dreams",
    "private-time",
    "private_time",
    "privatetime",
    "opencloud-drive",
    "opencloud_drive",
    "opencloud drive",
    ".ssh",
    "sshd",
    "sudoers",
    ".env",
    "id_rsa",
    "id_ed25519",
    "authorized_keys",
    "password",
    "passwd",
    "credentials",
    "private_key",
    "api_key",
    "apikey",
    "access_token",
    "auth_token",
    "refresh_token",
    "-----begin",
];

/// Secret token prefixes checked strictly on token/delimiter boundaries so benign words like
/// `desk-lamp`, `mask-holder`, `task-list`, or `disk_tray` remain allowed.
const FORBIDDEN_SECRET_PREFIXES: &[&str] = &[
    "sk-",
    "sk_",
    "ghp_",
    "gho_",
    "ghs_",
    "ghr_",
    "ghu_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "nvs_",
    "nva_",
    "aiza",
];

/// Template injection substrings rejected from user-supplied text blanks.
const TEMPLATE_INJECTION_MARKERS: &[&str] = &["{{", "}}", "${", "$(", "<%", "%>", "`"];

/// Parse `NOEVIA_WORKFLOW_CLOSET` strictly from an optional string value.
/// Returns `true` ONLY for `"1"` or `"true"` (case-insensitive, ASCII whitespace trimmed).
pub fn workflow_closet_enabled_from_str(raw: Option<&str>) -> bool {
    let Some(val) = raw else {
        return false;
    };
    let trimmed = val.trim_matches(|c: char| c.is_ascii_whitespace());
    trimmed == "1" || trimmed.eq_ignore_ascii_case("true")
}

/// Parse `NOEVIA_WORKFLOW_CLOSET` from the process environment (non-UTF-8 fails closed to `false`).
pub fn workflow_closet_enabled_from_env() -> bool {
    match std::env::var_os(WORKFLOW_CLOSET_ENV) {
        None => false,
        Some(os_val) => workflow_closet_enabled_from_str(os_val.to_str()),
    }
}

/// Structured fail-closed error returned by the workflow closet engine.
/// Never echoes raw blank values, URLs, or private text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkflowClosetError {
    Disabled,
    UnknownTemplate,
    TooManyBlanks,
    MissingBlank,
    UnknownBlank,
    BlankTypeMismatch,
    InvalidBlankValue,
    UnsafeBlankContent,
    UnsafeUrl,
    InvalidDimension,
    InvalidDuration,
    InvalidChoice,
    InvalidBenchmarkInput,
    OptInRequired,
    SensitiveActivityForbidden,
    InvalidActivityInput,
}

impl WorkflowClosetError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::UnknownTemplate => "unknown_template",
            Self::TooManyBlanks => "too_many_blanks",
            Self::MissingBlank => "missing_blank",
            Self::UnknownBlank => "unknown_blank",
            Self::BlankTypeMismatch => "blank_type_mismatch",
            Self::InvalidBlankValue => "invalid_blank_value",
            Self::UnsafeBlankContent => "unsafe_blank_content",
            Self::UnsafeUrl => "unsafe_url",
            Self::InvalidDimension => "invalid_dimension",
            Self::InvalidDuration => "invalid_duration",
            Self::InvalidChoice => "invalid_choice",
            Self::InvalidBenchmarkInput => "invalid_benchmark_input",
            Self::OptInRequired => "opt_in_required",
            Self::SensitiveActivityForbidden => "sensitive_activity_forbidden",
            Self::InvalidActivityInput => "invalid_activity_input",
        }
    }
}

/// Curated built-in workflow template identifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuiltInWorkflowId {
    #[serde(rename = "make_3d_printed_part")]
    Make3dPrintedPart,
    MakeMould,
    MakeVideo,
    WatchLink,
    #[serde(other)]
    Unknown,
}

impl BuiltInWorkflowId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Make3dPrintedPart => "make_3d_printed_part",
            Self::MakeMould => "make_mould",
            Self::MakeVideo => "make_video",
            Self::WatchLink => "watch_link",
            Self::Unknown => "unknown",
        }
    }
}

/// Typed schema for a single fill-in-the-blank slot inside a workflow sentence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkflowBlankKind {
    Text { max_len: usize },
    DimensionMm { min_mm: u32, max_mm: u32 },
    Material { choices: Vec<String> },
    DurationSec { min_sec: u32, max_sec: u32 },
    SafeUrl,
    Choice { choices: Vec<String> },
}

/// Definition of a single mad-libs blank in a [`WorkflowTemplate`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowBlank {
    pub id: String,
    pub label: String,
    pub kind: WorkflowBlankKind,
    pub required: bool,
}

/// Ordered workflow step separating zero-thinking deterministic tools from bounded model gaps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkflowStep {
    DeterministicCodeOrTool {
        tool_id: String,
        fixed_action: String,
    },
    BoundedModelGap {
        gap_name: String,
        max_thinking_tokens: u32,
    },
    NovelProblem {
        gap_name: String,
        allow_full_thinking: bool,
    },
}

/// Thinking-budget policy selected when rendering a workflow plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowExecutionMode {
    /// Fixed steps strictly enforce their capped thinking budget; novel steps stay capped too.
    FixedStepsOnly,
    /// Fixed steps remain capped; only explicitly marked `NovelProblem` steps allow full thinking.
    AllowFullThinkingForNovel,
}

/// Sentence segment making up a template's mad-libs prompt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SentenceSegment {
    Literal { text: String },
    Blank { blank_id: String },
}

/// Premade workflow template definition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTemplate {
    pub template_id: BuiltInWorkflowId,
    pub title: String,
    pub sentence_segments: Vec<SentenceSegment>,
    pub blanks: Vec<WorkflowBlank>,
    pub steps: Vec<WorkflowStep>,
    pub commercial_licence_check_required: bool,
    pub ram_only_no_disk_download: bool,
    pub uses_real_tools_only: bool,
}

/// Typed value supplied by the user to fill a blank.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case", deny_unknown_fields)]
pub enum BlankValue {
    Text(String),
    DimensionMm(u32),
    Material(String),
    DurationSec(u32),
    SafeUrl(String),
    Choice(String),
}

/// Rendered step carrying its effective thinking-token cap.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderedWorkflowStep {
    pub step_index: u32,
    pub step_kind: &'static str,
    pub tool_or_gap_id: String,
    pub action: String,
    pub max_thinking_tokens: Option<u32>,
    pub full_thinking_allowed: bool,
}

/// Validated, deterministic task plan produced by [`render_workflow_plan`].
/// Never auto-executes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderedWorkflowPlan {
    pub template_id: BuiltInWorkflowId,
    pub title: String,
    pub mode: WorkflowExecutionMode,
    pub rendered_sentence: String,
    pub steps: Vec<RenderedWorkflowStep>,
    pub deterministic_step_count: u32,
    pub total_step_count: u32,
    pub commercial_licence_check_required: bool,
    pub ram_only_no_disk_download: bool,
    pub uses_real_tools_only: bool,
    pub auto_execute_allowed: bool,
    pub requires_user_confirmation: bool,
}

/// Return the curated first-4 built-in workflow templates.
pub fn built_in_workflow_templates() -> Vec<WorkflowTemplate> {
    vec![
        WorkflowTemplate {
            template_id: BuiltInWorkflowId::Make3dPrintedPart,
            title: "Make a 3D-printed part".to_owned(),
            sentence_segments: vec![
                SentenceSegment::Literal {
                    text: "Design a ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "part_name".to_owned(),
                },
                SentenceSegment::Literal {
                    text: " sized ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "width_mm".to_owned(),
                },
                SentenceSegment::Literal {
                    text: " mm in ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "material".to_owned(),
                },
                SentenceSegment::Literal {
                    text: " for ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "use_case".to_owned(),
                },
                SentenceSegment::Literal {
                    text: ".".to_owned(),
                },
            ],
            blanks: vec![
                WorkflowBlank {
                    id: "part_name".to_owned(),
                    label: "Part name".to_owned(),
                    kind: WorkflowBlankKind::Text { max_len: 80 },
                    required: true,
                },
                WorkflowBlank {
                    id: "width_mm".to_owned(),
                    label: "Target width (mm)".to_owned(),
                    kind: WorkflowBlankKind::DimensionMm {
                        min_mm: 5,
                        max_mm: 400,
                    },
                    required: true,
                },
                WorkflowBlank {
                    id: "material".to_owned(),
                    label: "Filament material".to_owned(),
                    kind: WorkflowBlankKind::Material {
                        choices: vec!["pla".to_owned(), "petg".to_owned(), "abs".to_owned(), "tpu".to_owned()],
                    },
                    required: true,
                },
                WorkflowBlank {
                    id: "use_case".to_owned(),
                    label: "Intended use".to_owned(),
                    kind: WorkflowBlankKind::Choice {
                        choices: vec!["personal_home".to_owned(), "workshop_jig".to_owned(), "commercial_check".to_owned()],
                    },
                    required: true,
                },
            ],
            steps: vec![
                WorkflowStep::BoundedModelGap {
                    gap_name: "parametric_feature_sketch".to_owned(),
                    max_thinking_tokens: 1_536,
                },
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "cad_param_model".to_owned(),
                    fixed_action: "generate_parametric_solid_and_export_step".to_owned(),
                },
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "mesh_validator".to_owned(),
                    fixed_action: "check_manifold_thickness_and_overhangs".to_owned(),
                },
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "slicer_profile".to_owned(),
                    fixed_action: "slice_with_material_preset_and_estimate_time".to_owned(),
                },
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "licence_check_reminder".to_owned(),
                    fixed_action: "remind_tool_licence_check_before_commercial_use".to_owned(),
                },
            ],
            commercial_licence_check_required: true,
            ram_only_no_disk_download: false,
            uses_real_tools_only: true,
        },
        WorkflowTemplate {
            template_id: BuiltInWorkflowId::MakeMould,
            title: "Make a mould".to_owned(),
            sentence_segments: vec![
                SentenceSegment::Literal {
                    text: "Build a ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "mould_style".to_owned(),
                },
                SentenceSegment::Literal {
                    text: " mould for ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "part_name".to_owned(),
                },
                SentenceSegment::Literal {
                    text: " with a ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "cavity_mm".to_owned(),
                },
                SentenceSegment::Literal {
                    text: " mm cavity in ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "material".to_owned(),
                },
                SentenceSegment::Literal {
                    text: ".".to_owned(),
                },
            ],
            blanks: vec![
                WorkflowBlank {
                    id: "mould_style".to_owned(),
                    label: "Mould style".to_owned(),
                    kind: WorkflowBlankKind::Choice {
                        choices: vec!["one_part".to_owned(), "two_part_split".to_owned()],
                    },
                    required: true,
                },
                WorkflowBlank {
                    id: "part_name".to_owned(),
                    label: "Part name".to_owned(),
                    kind: WorkflowBlankKind::Text { max_len: 80 },
                    required: true,
                },
                WorkflowBlank {
                    id: "cavity_mm".to_owned(),
                    label: "Cavity span (mm)".to_owned(),
                    kind: WorkflowBlankKind::DimensionMm {
                        min_mm: 10,
                        max_mm: 350,
                    },
                    required: true,
                },
                WorkflowBlank {
                    id: "material".to_owned(),
                    label: "Casting material".to_owned(),
                    kind: WorkflowBlankKind::Material {
                        choices: vec!["silicone".to_owned(), "resin".to_owned(), "plaster".to_owned()],
                    },
                    required: true,
                },
            ],
            steps: vec![
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "cad_cavity_offset".to_owned(),
                    fixed_action: "subtract_master_solid_with_wall_offset".to_owned(),
                },
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "draft_angle_check".to_owned(),
                    fixed_action: "verify_demould_draft_angles_and_undercuts".to_owned(),
                },
                WorkflowStep::NovelProblem {
                    gap_name: "complex_parting_line_layout".to_owned(),
                    allow_full_thinking: true,
                },
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "parting_line_export".to_owned(),
                    fixed_action: "add_registration_keys_sprue_and_export_halves".to_owned(),
                },
            ],
            commercial_licence_check_required: true,
            ram_only_no_disk_download: false,
            uses_real_tools_only: true,
        },
        WorkflowTemplate {
            template_id: BuiltInWorkflowId::MakeVideo,
            title: "Make a video".to_owned(),
            sentence_segments: vec![
                SentenceSegment::Literal {
                    text: "Produce a ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "duration_sec".to_owned(),
                },
                SentenceSegment::Literal {
                    text: " s ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "style".to_owned(),
                },
                SentenceSegment::Literal {
                    text: " video about ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "topic".to_owned(),
                },
                SentenceSegment::Literal {
                    text: " in ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "aspect".to_owned(),
                },
                SentenceSegment::Literal {
                    text: ".".to_owned(),
                },
            ],
            blanks: vec![
                WorkflowBlank {
                    id: "duration_sec".to_owned(),
                    label: "Duration (seconds)".to_owned(),
                    kind: WorkflowBlankKind::DurationSec {
                        min_sec: 5,
                        max_sec: 3_600,
                    },
                    required: true,
                },
                WorkflowBlank {
                    id: "style".to_owned(),
                    label: "Video style".to_owned(),
                    kind: WorkflowBlankKind::Choice {
                        choices: vec!["explainer".to_owned(), "demo".to_owned(), "timelapse".to_owned()],
                    },
                    required: true,
                },
                WorkflowBlank {
                    id: "topic".to_owned(),
                    label: "Topic".to_owned(),
                    kind: WorkflowBlankKind::Text { max_len: 120 },
                    required: true,
                },
                WorkflowBlank {
                    id: "aspect".to_owned(),
                    label: "Aspect ratio".to_owned(),
                    kind: WorkflowBlankKind::Choice {
                        choices: vec!["16x9".to_owned(), "9x16".to_owned(), "1x1".to_owned()],
                    },
                    required: true,
                },
            ],
            steps: vec![
                WorkflowStep::BoundedModelGap {
                    gap_name: "shot_list_outline".to_owned(),
                    max_thinking_tokens: 1_024,
                },
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "timeline_compositor".to_owned(),
                    fixed_action: "assemble_scene_clips_in_real_compositor_tool".to_owned(),
                },
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "audio_level_normalize".to_owned(),
                    fixed_action: "normalize_audio_loudness_and_sync_captions".to_owned(),
                },
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "codec_render_export".to_owned(),
                    fixed_action: "render_final_video_with_real_encoder_no_custom_3d_engine".to_owned(),
                },
            ],
            commercial_licence_check_required: false,
            ram_only_no_disk_download: false,
            uses_real_tools_only: true,
        },
        WorkflowTemplate {
            template_id: BuiltInWorkflowId::WatchLink,
            title: "Watch a link (RAM-only)".to_owned(),
            sentence_segments: vec![
                SentenceSegment::Literal {
                    text: "Watch ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "link_url".to_owned(),
                },
                SentenceSegment::Literal {
                    text: " in RAM-only mode and summarize ".to_owned(),
                },
                SentenceSegment::Blank {
                    blank_id: "focus_note".to_owned(),
                },
                SentenceSegment::Literal {
                    text: ".".to_owned(),
                },
            ],
            blanks: vec![
                WorkflowBlank {
                    id: "link_url".to_owned(),
                    label: "Video URL".to_owned(),
                    kind: WorkflowBlankKind::SafeUrl,
                    required: true,
                },
                WorkflowBlank {
                    id: "focus_note".to_owned(),
                    label: "Focus".to_owned(),
                    kind: WorkflowBlankKind::Text { max_len: 120 },
                    required: true,
                },
            ],
            steps: vec![
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "ram_stream_fetch".to_owned(),
                    fixed_action: "stream_metadata_and_media_into_bounded_ram_zero_disk".to_owned(),
                },
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "caption_extract".to_owned(),
                    fixed_action: "extract_timestamped_captions_in_memory".to_owned(),
                },
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "audio_transcript_slice".to_owned(),
                    fixed_action: "transcribe_missing_audio_segments_in_memory".to_owned(),
                },
                WorkflowStep::DeterministicCodeOrTool {
                    tool_id: "scene_frame_sample".to_owned(),
                    fixed_action: "sample_deduplicated_scene_change_keyframes_in_ram".to_owned(),
                },
                WorkflowStep::BoundedModelGap {
                    gap_name: "timeline_synthesis".to_owned(),
                    max_thinking_tokens: 1_024,
                },
            ],
            commercial_licence_check_required: false,
            ram_only_no_disk_download: true,
            uses_real_tools_only: true,
        },
    ]
}

/// Look up a built-in template by identifier.
pub fn get_workflow_template(id: BuiltInWorkflowId) -> Option<WorkflowTemplate> {
    if matches!(id, BuiltInWorkflowId::Unknown) {
        return None;
    }
    built_in_workflow_templates()
        .into_iter()
        .find(|t| t.template_id == id)
}

fn is_forbidden_control_or_format(ch: char) -> bool {
    if ch == '\0' {
        return true;
    }
    let code = ch as u32;
    if code < 0x20 || code == 0x7F || (0x80..=0x9F).contains(&code) {
        return true;
    }
    matches!(
        code,
        0x00AD
            | 0x034F
            | 0x0600..=0x0605
            | 0x061C
            | 0x070F
            | 0x115F
            | 0x1160
            | 0x180E
            | 0x200B..=0x200F
            | 0x2028
            | 0x2029
            | 0x202A..=0x202E
            | 0x2060..=0x2069
            | 0x2800
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xFFF9..=0xFFFB
            | 0xE0000..=0xE007F
            | 0xE0100..=0xE01EF
    )
}

fn fold_privacy_surface(raw: &str, strip_backslash: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_ws = false;
    for ch in raw.chars() {
        let code = ch as u32;
        if (0xFF01..=0xFF5E).contains(&code) {
            if let Some(ascii) = char::from_u32(code - 0xFEE0) {
                if ascii == '\\' {
                    if !strip_backslash {
                        out.push('/');
                        in_ws = false;
                    }
                    continue;
                }
                if ascii.is_ascii_whitespace() {
                    if !in_ws {
                        out.push(' ');
                        in_ws = true;
                    }
                } else {
                    out.push(ascii.to_ascii_lowercase());
                    in_ws = false;
                }
                continue;
            }
        }
        match ch {
            '\\' => {
                if !strip_backslash {
                    out.push('/');
                    in_ws = false;
                }
            }
            c if c.is_whitespace() => {
                if !in_ws {
                    out.push(' ');
                    in_ws = true;
                }
            }
            _ => {
                for lc in ch.to_lowercase() {
                    if lc != '\u{0307}' {
                        out.push(lc);
                    }
                }
                in_ws = false;
            }
        }
    }
    out
}

fn has_secret_prefix_boundary(view: &str) -> bool {
    for seg in view.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '/' | '\\'
                    | '='
                    | ':'
                    | ';'
                    | '|'
                    | '&'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | ','
                    | '<'
                    | '>'
                    | '.'
                    | '$'
                    | '?'
                    | '"'
                    | '\''
                    | '#'
                    | '@'
                    | '+'
                    | '~'
                    | '!'
            )
    }) {
        if seg.is_empty() {
            continue;
        }
        for &prefix in FORBIDDEN_SECRET_PREFIXES {
            if seg.starts_with(prefix) {
                return true;
            }
        }
        let mut rest = seg;
        while let Some(idx) = rest.find(['_', '-']) {
            if let Some(next) = rest.get(idx + 1..) {
                for &prefix in FORBIDDEN_SECRET_PREFIXES {
                    if next.starts_with(prefix) {
                        return true;
                    }
                }
                rest = next;
            } else {
                break;
            }
        }
    }
    false
}

fn contains_template_injection(raw: &str) -> bool {
    let slash_view = fold_privacy_surface(raw, false);
    let strip_view = fold_privacy_surface(raw, true);
    for view in [raw, slash_view.as_str(), strip_view.as_str()] {
        for &inj in TEMPLATE_INJECTION_MARKERS {
            if view.contains(inj) {
                return true;
            }
        }
    }
    false
}

fn contains_forbidden_privacy_marker(raw: &str) -> bool {
    if raw.chars().any(is_forbidden_control_or_format) {
        return true;
    }
    let slash_view = fold_privacy_surface(raw, false);
    let strip_view = fold_privacy_surface(raw, true);
    for view in [slash_view.as_str(), strip_view.as_str()] {
        for &m in FORBIDDEN_PRIVACY_MARKERS {
            if view.contains(m) {
                return true;
            }
        }
        if has_secret_prefix_boundary(view) {
            return true;
        }
    }
    false
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Decode valid `%XX` escapes up to 4 passes for privacy/injection inspection of URLs.
/// Fails closed (returns `None`) if decoded bytes contain invalid UTF-8 or forbidden control/bidi chars.
fn decode_percent_for_scan(raw: &str) -> Option<String> {
    let mut current = raw.replace('\u{FF05}', "%");
    for _ in 0..4 {
        if !current.contains('%') {
            return Some(current);
        }
        let bytes = current.as_bytes();
        let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
        let mut i = 0;
        let mut changed = false;
        while i < bytes.len() {
            let b = *bytes.get(i)?;
            if b == b'%' {
                if let (Some(&h1), Some(&h2)) = (bytes.get(i + 1), bytes.get(i + 2)) {
                    if let (Some(hi), Some(lo)) = (hex_val(h1), hex_val(h2)) {
                        out.push((hi << 4) | lo);
                        i += 3;
                        changed = true;
                        continue;
                    }
                }
            }
            out.push(b);
            i += 1;
        }
        let mut decoded = String::from_utf8(out).ok()?;
        if decoded.chars().any(is_forbidden_control_or_format) {
            return None;
        }
        if decoded.contains('\u{FF05}') {
            decoded = decoded.replace('\u{FF05}', "%");
            changed = true;
        }
        if !changed {
            return Some(decoded);
        }
        current = decoded;
    }
    if current.contains('%') {
        None
    } else {
        Some(current)
    }
}

fn validate_safe_text(raw: &str, max_len: usize) -> Result<String, WorkflowClosetError> {
    if raw.chars().any(is_forbidden_control_or_format) {
        return Err(WorkflowClosetError::UnsafeBlankContent);
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > max_len {
        return Err(WorkflowClosetError::InvalidBlankValue);
    }
    if contains_template_injection(trimmed) || contains_forbidden_privacy_marker(trimmed) {
        return Err(WorkflowClosetError::UnsafeBlankContent);
    }
    Ok(trimmed.to_owned())
}

fn parse_strict_decimal_octet(s: &str) -> Option<u8> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if s.len() > 1 && s.starts_with('0') {
        return None;
    }
    s.parse::<u8>().ok()
}

fn parse_u8_octets_strict(host: &str) -> Option<[u8; 4]> {
    let mut parts = host.split('.');
    let a = parse_strict_decimal_octet(parts.next()?)?;
    let b = parse_strict_decimal_octet(parts.next()?)?;
    let c = parse_strict_decimal_octet(parts.next()?)?;
    let d = parse_strict_decimal_octet(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some([a, b, c, d])
}

fn is_non_public_ipv4(octets: [u8; 4]) -> bool {
    let [a, b, c, _] = octets;
    a == 0
        || a == 10
        || (a == 100 && (64..=127).contains(&b))
        || a == 127
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 0 && c == 2)
        || (a == 192 && b == 88 && c == 99)
        || (a == 192 && b == 168)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        || (224..=255).contains(&a)
}

fn is_numeric_octal_or_hex_label(label: &str) -> bool {
    if label.is_empty() {
        return false;
    }
    if let Some(hex) = label.strip_prefix("0x").or_else(|| label.strip_prefix("0X")) {
        return !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    label.bytes().all(|b| b.is_ascii_digit())
}

fn looks_like_numeric_ipv4_shorthand(host: &str) -> bool {
    if host.is_empty() {
        return false;
    }
    // Reject decimal, octal, leading-`+`, single-integer, and per-label `0x` hex IPv4 forms.
    host.split('.')
        .all(|p| is_numeric_octal_or_hex_label(p) || p.starts_with('+'))
}

fn is_valid_public_dns_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 || !host.is_ascii() || !host.contains('.') {
        return false;
    }
    let mut last_label = "";
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        let bytes = label.as_bytes();
        let Some(&first) = bytes.first() else {
            return false;
        };
        let Some(&last) = bytes.last() else {
            return false;
        };
        if !first.is_ascii_alphanumeric()
            || !last.is_ascii_alphanumeric()
            || !bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        {
            return false;
        }
        last_label = label;
    }
    // Require at least one ASCII letter in the final label (blocks numeric/hex TLDs like `0x1`).
    last_label.bytes().any(|b| b.is_ascii_lowercase())
}

fn validate_safe_url(raw: &str) -> Result<String, WorkflowClosetError> {
    if raw.chars().any(is_forbidden_control_or_format) {
        return Err(WorkflowClosetError::UnsafeUrl);
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_URL_LEN {
        return Err(WorkflowClosetError::UnsafeUrl);
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c == '\\') {
        return Err(WorkflowClosetError::UnsafeUrl);
    }
    // Scan both raw and percent-decoded views for privacy markers and template injection.
    if contains_template_injection(trimmed) || contains_forbidden_privacy_marker(trimmed) {
        return Err(WorkflowClosetError::UnsafeUrl);
    }
    let decoded = decode_percent_for_scan(trimmed).ok_or(WorkflowClosetError::UnsafeUrl)?;
    if contains_template_injection(&decoded) || contains_forbidden_privacy_marker(&decoded) {
        return Err(WorkflowClosetError::UnsafeUrl);
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        r
    } else {
        return Err(WorkflowClosetError::UnsafeUrl);
    };
    // Reject authority userinfo (`https://user:pass@host`), non-ASCII authority (fullwidth `＠`/`。`),
    // bracketed IPv6/non-IPv6 literals, and empty hosts.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty()
        || !authority.is_ascii()
        || authority.contains(['@', '[', ']'])
    {
        return Err(WorkflowClosetError::UnsafeUrl);
    }
    let host = match authority.split_once(':') {
        Some((h, port)) => {
            if port.is_empty()
                || port.starts_with('0')
                || !port.bytes().all(|b| b.is_ascii_digit())
                || port.parse::<u16>().ok().is_none_or(|p| p == 0)
            {
                return Err(WorkflowClosetError::UnsafeUrl);
            }
            h
        }
        None => authority,
    };
    if host.is_empty() || host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return Err(WorkflowClosetError::UnsafeUrl);
    }
    if let Some(octets) = parse_u8_octets_strict(host) {
        if is_non_public_ipv4(octets) {
            return Err(WorkflowClosetError::UnsafeUrl);
        }
        return Ok(trimmed.to_owned());
    }
    if looks_like_numeric_ipv4_shorthand(host) || !is_valid_public_dns_hostname(host) {
        return Err(WorkflowClosetError::UnsafeUrl);
    }
    // Reject loopback, link-local, internal, and mDNS hostnames.
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.ends_with(".home.arpa")
        || host.ends_with(".ts.net")
        || host == "ip6-localhost"
        || host == "ip6-loopback"
    {
        return Err(WorkflowClosetError::UnsafeUrl);
    }
    Ok(trimmed.to_owned())
}

fn validate_blank_value(
    def: &WorkflowBlank,
    val: &BlankValue,
) -> Result<String, WorkflowClosetError> {
    match (&def.kind, val) {
        (WorkflowBlankKind::Text { max_len }, BlankValue::Text(s)) => {
            validate_safe_text(s, (*max_len).min(MAX_TEXT_BLANK_LEN))
        }
        (WorkflowBlankKind::DimensionMm { min_mm, max_mm }, BlankValue::DimensionMm(v)) => {
            if (*min_mm..=*max_mm).contains(v) {
                Ok(v.to_string())
            } else {
                Err(WorkflowClosetError::InvalidDimension)
            }
        }
        (WorkflowBlankKind::DurationSec { min_sec, max_sec }, BlankValue::DurationSec(v)) => {
            if (*min_sec..=*max_sec).contains(v) {
                Ok(v.to_string())
            } else {
                Err(WorkflowClosetError::InvalidDuration)
            }
        }
        (WorkflowBlankKind::Material { choices }, BlankValue::Material(s))
        | (WorkflowBlankKind::Choice { choices }, BlankValue::Choice(s)) => {
            let trimmed = s.trim();
            if choices.iter().any(|c| c == trimmed) {
                Ok(trimmed.to_owned())
            } else {
                Err(WorkflowClosetError::InvalidChoice)
            }
        }
        (WorkflowBlankKind::SafeUrl, BlankValue::SafeUrl(s)) => validate_safe_url(s),
        _ => Err(WorkflowClosetError::BlankTypeMismatch),
    }
}

/// Deterministically validate blanks and render a task plan for `template_id`.
/// Fails closed when `enabled == false`. Never auto-executes.
pub fn render_workflow_plan(
    enabled: bool,
    template_id: BuiltInWorkflowId,
    filled_blanks: &BTreeMap<String, BlankValue>,
    mode: WorkflowExecutionMode,
) -> Result<RenderedWorkflowPlan, WorkflowClosetError> {
    if !enabled {
        return Err(WorkflowClosetError::Disabled);
    }
    if filled_blanks.len() > MAX_BLANKS_PER_REQUEST {
        return Err(WorkflowClosetError::TooManyBlanks);
    }
    let template =
        get_workflow_template(template_id).ok_or(WorkflowClosetError::UnknownTemplate)?;

    // Reject unknown blank keys before rendering.
    for key in filled_blanks.keys() {
        if !template.blanks.iter().any(|b| b.id == *key) {
            return Err(WorkflowClosetError::UnknownBlank);
        }
    }

    let mut validated: BTreeMap<String, String> = BTreeMap::new();
    for def in &template.blanks {
        match filled_blanks.get(&def.id) {
            Some(val) => {
                let rendered = validate_blank_value(def, val)?;
                validated.insert(def.id.clone(), rendered);
            }
            None if def.required => return Err(WorkflowClosetError::MissingBlank),
            None => {}
        }
    }

    let mut rendered_sentence = String::new();
    for seg in &template.sentence_segments {
        match seg {
            SentenceSegment::Literal { text } => rendered_sentence.push_str(text),
            SentenceSegment::Blank { blank_id } => {
                if let Some(val) = validated.get(blank_id) {
                    rendered_sentence.push_str(val);
                }
            }
        }
    }

    let mut steps: Vec<RenderedWorkflowStep> = Vec::with_capacity(template.steps.len());
    let mut deterministic_step_count: u32 = 0;
    for (idx, step) in template.steps.iter().enumerate() {
        let step_index = u32::try_from(idx).unwrap_or(u32::MAX);
        match step {
            WorkflowStep::DeterministicCodeOrTool {
                tool_id,
                fixed_action,
            } => {
                deterministic_step_count = deterministic_step_count.saturating_add(1);
                steps.push(RenderedWorkflowStep {
                    step_index,
                    step_kind: "deterministic_code_or_tool",
                    tool_or_gap_id: tool_id.clone(),
                    action: fixed_action.clone(),
                    max_thinking_tokens: Some(0),
                    full_thinking_allowed: false,
                });
            }
            WorkflowStep::BoundedModelGap {
                gap_name,
                max_thinking_tokens,
            } => {
                steps.push(RenderedWorkflowStep {
                    step_index,
                    step_kind: "bounded_model_gap",
                    tool_or_gap_id: gap_name.clone(),
                    action: "fill_bounded_model_gap".to_owned(),
                    max_thinking_tokens: Some((*max_thinking_tokens).min(DEFAULT_MAX_GAP_THINKING_TOKENS)),
                    full_thinking_allowed: false,
                });
            }
            WorkflowStep::NovelProblem {
                gap_name,
                allow_full_thinking,
            } => {
                let full_ok = *allow_full_thinking
                    && matches!(mode, WorkflowExecutionMode::AllowFullThinkingForNovel);
                steps.push(RenderedWorkflowStep {
                    step_index,
                    step_kind: "novel_problem",
                    tool_or_gap_id: gap_name.clone(),
                    action: "solve_novel_step".to_owned(),
                    max_thinking_tokens: if full_ok {
                        None
                    } else {
                        Some(DEFAULT_MAX_GAP_THINKING_TOKENS)
                    },
                    full_thinking_allowed: full_ok,
                });
            }
        }
    }

    let total_step_count = u32::try_from(steps.len()).unwrap_or(u32::MAX);
    Ok(RenderedWorkflowPlan {
        template_id: template.template_id,
        title: template.title,
        mode,
        rendered_sentence,
        steps,
        deterministic_step_count,
        total_step_count,
        commercial_licence_check_required: template.commercial_licence_check_required,
        ram_only_no_disk_download: template.ram_only_no_disk_download,
        uses_real_tools_only: template.uses_real_tools_only,
        auto_execute_allowed: false,
        requires_user_confirmation: true,
    })
}

/// Integer-only run metrics for comparing an unassisted baseline against a workflow-guided run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BenchmarkMetrics {
    /// Accuracy in integer basis points (`0..=10_000`, where `10_000` = 100.00%).
    pub accuracy_bps: u16,
    pub thinking_tokens: u64,
    pub wall_ms: u64,
    pub deterministic_steps: u32,
    pub total_steps: u32,
}

/// Exact integer-basis-point comparison between baseline and workflow-guided runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowBenchmarkComparison {
    pub baseline_accuracy_bps: u16,
    pub guided_accuracy_bps: u16,
    pub accuracy_delta_bps: i32,
    /// Positive means guided used fewer thinking tokens; negative means regression.
    pub thinking_token_reduction_bps: i64,
    /// Positive means guided finished faster; negative means slower.
    pub wall_time_reduction_bps: i64,
    pub baseline_deterministic_coverage_bps: u16,
    pub guided_deterministic_coverage_bps: u16,
    pub meets_promotion_bar: bool,
}

fn reduction_bps(baseline: u64, guided: u64) -> i64 {
    if baseline == 0 {
        return if guided == 0 { 0 } else { -10_000 };
    }
    let diff = i128::from(baseline) - i128::from(guided);
    let scaled = diff.saturating_mul(i128::from(MAX_BPS)) / i128::from(baseline);
    i64::try_from(scaled).unwrap_or(if scaled < 0 { i64::MIN } else { i64::MAX })
}

fn coverage_bps(det: u32, total: u32) -> u16 {
    if total == 0 {
        return 0;
    }
    let scaled = u128::from(det).saturating_mul(u128::from(MAX_BPS)) / u128::from(total);
    u16::try_from(scaled).unwrap_or(MAX_BPS)
}

/// Compare baseline vs workflow-guided metrics strictly with integer basis points (zero floats).
pub fn compare_workflow_benchmark(
    baseline: BenchmarkMetrics,
    guided: BenchmarkMetrics,
) -> Result<WorkflowBenchmarkComparison, WorkflowClosetError> {
    if baseline.accuracy_bps > MAX_BPS
        || guided.accuracy_bps > MAX_BPS
        || baseline.total_steps == 0
        || guided.total_steps == 0
        || baseline.deterministic_steps > baseline.total_steps
        || guided.deterministic_steps > guided.total_steps
    {
        return Err(WorkflowClosetError::InvalidBenchmarkInput);
    }

    let accuracy_delta_bps = i32::from(guided.accuracy_bps) - i32::from(baseline.accuracy_bps);
    let thinking_token_reduction_bps =
        reduction_bps(baseline.thinking_tokens, guided.thinking_tokens);
    let wall_time_reduction_bps = reduction_bps(baseline.wall_ms, guided.wall_ms);
    let baseline_deterministic_coverage_bps =
        coverage_bps(baseline.deterministic_steps, baseline.total_steps);
    let guided_deterministic_coverage_bps =
        coverage_bps(guided.deterministic_steps, guided.total_steps);

    let meets_promotion_bar = accuracy_delta_bps >= 0
        && (thinking_token_reduction_bps > 0
            || wall_time_reduction_bps > 0
            || guided_deterministic_coverage_bps > baseline_deterministic_coverage_bps);

    Ok(WorkflowBenchmarkComparison {
        baseline_accuracy_bps: baseline.accuracy_bps,
        guided_accuracy_bps: guided.accuracy_bps,
        accuracy_delta_bps,
        thinking_token_reduction_bps,
        wall_time_reduction_bps,
        baseline_deterministic_coverage_bps,
        guided_deterministic_coverage_bps,
        meets_promotion_bar,
    })
}

/// Declared source class for an opt-in activity audit record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivitySourceKind {
    WorkflowSummary,
    ManualChecklist,
    Diary,
    PrivateTime,
    Dreams,
    Credentials,
    RawPersonalTranscript,
    #[serde(other)]
    Unknown,
}

impl ActivitySourceKind {
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::WorkflowSummary | Self::ManualChecklist)
    }
}

/// Opt-in input describing one repeatable activity for the 5-outcome job audit.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActivityAuditInput {
    pub source_kind: ActivitySourceKind,
    pub activity_label: String,
    #[serde(default)]
    pub notes_summary: String,
    pub is_repeatable: bool,
    pub has_fixed_io: bool,
    pub deterministic_possible: bool,
    pub needs_judgment_or_coordination: bool,
    pub requires_physical_only_step: bool,
    pub personal_creative_or_sensitive: bool,
    pub has_physical_improvement_opportunity: bool,
}

/// Five deterministic outcomes for the opt-in activity / job audit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityAuditOutcome {
    CodeCanDoIt,
    NovieCanDoIt,
    UserWithHelp,
    KeepUserOwned,
    BuildToolJigPartOrBoard,
}

/// Proposed workflow candidate attached to actionable audit outcomes (never auto-created/run).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowCandidateSpec {
    pub candidate_kind: &'static str,
    pub suggested_template: Option<BuiltInWorkflowId>,
    pub title: String,
    pub auto_create_allowed: bool,
    pub auto_run_allowed: bool,
}

/// Output plan from [`classify_activity_audit`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityAuditPlan {
    pub outcome: ActivityAuditOutcome,
    pub summary_reason: &'static str,
    pub recommended_workflow_candidate: Option<WorkflowCandidateSpec>,
    pub auto_create_allowed: bool,
    pub auto_run_allowed: bool,
}

/// Classify one opt-in repeatable activity into one of the 5 deterministic audit outcomes.
/// Fails closed when `enabled == false`, `opt_in_enabled == false`, or any sensitive source/text
/// is detected. Never auto-creates or auto-runs any workflow.
pub fn classify_activity_audit(
    enabled: bool,
    opt_in_enabled: bool,
    input: &ActivityAuditInput,
) -> Result<ActivityAuditPlan, WorkflowClosetError> {
    if !enabled {
        return Err(WorkflowClosetError::Disabled);
    }
    if !opt_in_enabled {
        return Err(WorkflowClosetError::OptInRequired);
    }
    if !input.source_kind.is_allowed() {
        return Err(WorkflowClosetError::SensitiveActivityForbidden);
    }
    if input.activity_label.chars().any(is_forbidden_control_or_format)
        || input.notes_summary.chars().any(is_forbidden_control_or_format)
    {
        return Err(WorkflowClosetError::SensitiveActivityForbidden);
    }
    let label = input.activity_label.trim();
    if label.is_empty() || label.len() > MAX_ACTIVITY_LABEL_LEN {
        return Err(WorkflowClosetError::InvalidActivityInput);
    }
    let notes = input.notes_summary.trim();
    if notes.len() > MAX_ACTIVITY_NOTES_LEN {
        return Err(WorkflowClosetError::InvalidActivityInput);
    }
    if contains_template_injection(label)
        || contains_template_injection(notes)
        || contains_forbidden_privacy_marker(label)
        || contains_forbidden_privacy_marker(notes)
    {
        return Err(WorkflowClosetError::SensitiveActivityForbidden);
    }

    if input.personal_creative_or_sensitive {
        return Ok(ActivityAuditPlan {
            outcome: ActivityAuditOutcome::KeepUserOwned,
            summary_reason: "personal_creative_or_sensitive_activity_stays_user_owned",
            recommended_workflow_candidate: None,
            auto_create_allowed: false,
            auto_run_allowed: false,
        });
    }

    if input.has_physical_improvement_opportunity {
        return Ok(ActivityAuditPlan {
            outcome: ActivityAuditOutcome::BuildToolJigPartOrBoard,
            summary_reason: "physical_ergonomic_safety_or_cost_improvement_candidate",
            recommended_workflow_candidate: Some(WorkflowCandidateSpec {
                candidate_kind: "tool_jig_part_or_board",
                suggested_template: Some(BuiltInWorkflowId::Make3dPrintedPart),
                title: format!("Prototype helper for {label}"),
                auto_create_allowed: false,
                auto_run_allowed: false,
            }),
            auto_create_allowed: false,
            auto_run_allowed: false,
        });
    }

    if input.is_repeatable
        && input.has_fixed_io
        && input.deterministic_possible
        && !input.requires_physical_only_step
        && !input.needs_judgment_or_coordination
    {
        return Ok(ActivityAuditPlan {
            outcome: ActivityAuditOutcome::CodeCanDoIt,
            summary_reason: "repeatable_fixed_io_deterministic_workflow_candidate",
            recommended_workflow_candidate: Some(WorkflowCandidateSpec {
                candidate_kind: "deterministic_code_workflow",
                suggested_template: None,
                title: format!("Automate {label}"),
                auto_create_allowed: false,
                auto_run_allowed: false,
            }),
            auto_create_allowed: false,
            auto_run_allowed: false,
        });
    }

    if !input.requires_physical_only_step && input.needs_judgment_or_coordination {
        return Ok(ActivityAuditPlan {
            outcome: ActivityAuditOutcome::NovieCanDoIt,
            summary_reason: "needs_judgment_or_coordination_without_physical_only_step",
            recommended_workflow_candidate: None,
            auto_create_allowed: false,
            auto_run_allowed: false,
        });
    }

    Ok(ActivityAuditPlan {
        outcome: ActivityAuditOutcome::UserWithHelp,
        summary_reason: "human_in_the_loop_assisted_activity",
        recommended_workflow_candidate: None,
        auto_create_allowed: false,
        auto_run_allowed: false,
    })
}

// ============================================================================
// Slice 2: Authoritative Server State & Fail-Closed Axum Handler Layer
// ============================================================================

/// Authoritative server-owned registry holding only the curated built-in templates.
/// Prevents clients from injecting or executing arbitrary template definitions.
#[derive(Clone, Debug)]
pub struct WorkflowRegistry {
    templates: Vec<WorkflowTemplate>,
}

impl Default for WorkflowRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkflowRegistry {
    pub fn new() -> Self {
        Self {
            templates: built_in_workflow_templates(),
        }
    }

    pub fn list(&self) -> &[WorkflowTemplate] {
        &self.templates
    }

    pub fn get(&self, id: BuiltInWorkflowId) -> Option<&WorkflowTemplate> {
        if matches!(id, BuiltInWorkflowId::Unknown) {
            return None;
        }
        self.templates.iter().find(|t| t.template_id == id)
    }
}

/// Session authenticator and authorization hook for [`workflow_closet_router`].
pub trait WorkflowClosetAuth: Send + Sync {
    /// Extract verified identity from request headers (`401` if missing/invalid).
    fn authenticate(&self, headers: &HeaderMap) -> Result<Identity, StatusCode>;

    /// Fail-closed authorization predicate for active authenticated session users.
    fn is_authorized(&self, identity: &Identity) -> bool {
        !identity.user.disabled
    }
}

/// Authoritative shared state for [`workflow_closet_router`]
/// (NOT mounted to any live server route yet).
#[derive(Clone)]
pub struct WorkflowClosetHttpState {
    /// Authoritative feature flag (from `NOEVIA_WORKFLOW_CLOSET`; strictly `false` by default).
    pub enabled: bool,
    /// Authoritative server-owned activity audit opt-in posture (default `false`; clients cannot
    /// forge `opt_in_enabled: true`).
    pub activity_audit_opt_in: bool,
    /// Curated built-in template registry (no client-injected templates).
    pub registry: WorkflowRegistry,
    /// Exact canonical lowercase HTTPS origin permitted on `GET` and `POST`.
    pub expected_origin: String,
    pub auth: Arc<dyn WorkflowClosetAuth>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TemplatesHttpResponse<'a> {
    templates: &'a [WorkflowTemplate],
    activity_audit_opt_in: bool,
    auto_execute_allowed: bool,
}

#[derive(Serialize)]
struct ClosetErrorBody<'a> {
    error: &'a str,
}

fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(WORKFLOW_CLOSET_CACHE_CONTROL),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static(WORKFLOW_CLOSET_X_CONTENT_TYPE_OPTIONS),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static(WORKFLOW_CLOSET_X_FRAME_OPTIONS),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(WORKFLOW_CLOSET_CSP),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static(WORKFLOW_CLOSET_REFERRER_POLICY),
    );
}

fn json_response<T: Serialize>(status: StatusCode, payload: &T) -> Response<Body> {
    let body_bytes = match serde_json::to_vec(payload) {
        Ok(b) => b,
        Err(_) => return error_response(StatusCode::INTERNAL_SERVER_ERROR, "serialization_error"),
    };
    let len = body_bytes.len();
    let mut res = Response::new(Body::from(body_bytes));
    *res.status_mut() = status;
    let h = res.headers_mut();
    apply_security_headers(h);
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    res
}

fn error_response(status: StatusCode, code: &'static str) -> Response<Body> {
    let body_bytes = serde_json::to_vec(&ClosetErrorBody { error: code })
        .unwrap_or_else(|_| br#"{"error":"internal_error"}"#.to_vec());
    let len = body_bytes.len();
    let mut res = Response::new(Body::from(body_bytes));
    *res.status_mut() = status;
    let h = res.headers_mut();
    apply_security_headers(h);
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    res
}

fn method_not_allowed(allowed: &'static str) -> Response<Body> {
    let mut res = error_response(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed");
    res.headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static(allowed));
    res
}

fn single_header_str<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, ()> {
    let mut iter = headers.get_all(name).iter();
    let Some(first) = iter.next() else {
        return Ok(None);
    };
    if iter.next().is_some() {
        return Err(());
    }
    first.to_str().map(Some).map_err(|_| ())
}

fn is_valid_https_origin(origin: &str) -> bool {
    let Some(rest) = origin.strip_prefix("https://") else {
        return false;
    };
    if rest.is_empty() || rest.contains(['/', '?', '#', '@', ' ', '\\']) {
        return false;
    }
    let (host, port) = match rest.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (rest, None),
    };
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        let bytes = label.as_bytes();
        let Some(&first) = bytes.first() else {
            return false;
        };
        let Some(&last) = bytes.last() else {
            return false;
        };
        if !(first.is_ascii_lowercase() || first.is_ascii_digit())
            || !(last.is_ascii_lowercase() || last.is_ascii_digit())
            || !bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        {
            return false;
        }
    }
    match port {
        None => true,
        Some(p) => {
            !p.is_empty()
                && !p.starts_with('0')
                && p.bytes().all(|b| b.is_ascii_digit())
                && p.parse::<u16>().is_ok_and(|n| n > 0 && n != 443)
        }
    }
}

fn has_json_content_type(headers: &HeaderMap) -> bool {
    let Ok(Some(raw)) = single_header_str(headers, header::CONTENT_TYPE.as_str()) else {
        return false;
    };
    let mut parts = raw.split(';');
    let Some(media_raw) = parts.next() else {
        return false;
    };
    if !media_raw.trim().eq_ignore_ascii_case("application/json") {
        return false;
    }
    match (parts.next(), parts.next()) {
        (None, None) => true,
        (Some(param), None) => param.trim().eq_ignore_ascii_case("charset=utf-8"),
        _ => false,
    }
}

/// Fence out Diary, private-time, temporary-session, or vault headers and cookie markers.
fn has_forbidden_context_header(headers: &HeaderMap) -> bool {
    for (name, val) in headers {
        let lower_name = name.as_str().to_ascii_lowercase();
        if lower_name.contains("diary")
            || lower_name.contains("private-time")
            || lower_name.contains("private_time")
            || lower_name.contains("temp-session")
            || lower_name.contains("temp_session")
            || lower_name.contains("testing-mode")
            || lower_name.contains("testing_mode")
        {
            return true;
        }
        if name == header::COOKIE {
            let Ok(raw_cookie) = val.to_str() else {
                // Fail closed on non-UTF-8 Cookie headers rather than skipping inspection.
                return true;
            };
            let low = raw_cookie.to_ascii_lowercase();
            if low.contains("diary")
                || low.contains("private-time")
                || low.contains("private_time")
                || low.contains("temp-session")
                || low.contains("temp_session")
                || low.contains("testing-mode")
                || low.contains("testing_mode")
            {
                return true;
            }
        }
    }
    false
}

fn authenticate_and_check_origin_and_csrf(
    state: &WorkflowClosetHttpState,
    headers: &HeaderMap,
    require_csrf: bool,
) -> Result<Identity, Box<Response<Body>>> {
    if headers.contains_key(header::AUTHORIZATION) {
        return Err(Box::new(error_response(
            StatusCode::FORBIDDEN,
            "bearer_forbidden",
        )));
    }
    if has_forbidden_context_header(headers) {
        return Err(Box::new(error_response(
            StatusCode::FORBIDDEN,
            "forbidden_context",
        )));
    }
    let identity = state.auth.authenticate(headers).map_err(|status| {
        let (safe_status, code) = match status {
            StatusCode::UNAUTHORIZED => (StatusCode::UNAUTHORIZED, "unauthorized"),
            _ => (StatusCode::FORBIDDEN, "forbidden"),
        };
        Box::new(error_response(safe_status, code))
    })?;
    let csrf_hash = match &identity.credential {
        Credential::Session { csrf_hash, .. } => csrf_hash.as_str(),
        _ => {
            return Err(Box::new(error_response(
                StatusCode::FORBIDDEN,
                "session_required",
            )));
        }
    };
    if identity.user.disabled || !state.auth.is_authorized(&identity) {
        return Err(Box::new(error_response(StatusCode::FORBIDDEN, "forbidden")));
    }

    let origin = single_header_str(headers, header::ORIGIN.as_str())
        .map_err(|_| Box::new(error_response(StatusCode::FORBIDDEN, "forbidden_origin")))?;
    if !is_valid_https_origin(&state.expected_origin)
        || origin != Some(state.expected_origin.as_str())
    {
        return Err(Box::new(error_response(
            StatusCode::FORBIDDEN,
            "forbidden_origin",
        )));
    }
    let fetch_site = single_header_str(headers, "sec-fetch-site")
        .map_err(|_| Box::new(error_response(StatusCode::FORBIDDEN, "forbidden_origin")))?;
    if fetch_site != Some("same-origin") {
        return Err(Box::new(error_response(
            StatusCode::FORBIDDEN,
            "forbidden_origin",
        )));
    }
    if require_csrf {
        let csrf_token = single_header_str(headers, "x-csrf-token")
            .map_err(|_| Box::new(error_response(StatusCode::FORBIDDEN, "csrf_mismatch")))?
            .unwrap_or("");
        if csrf_token.is_empty() || csrf_hash.is_empty() {
            return Err(Box::new(error_response(
                StatusCode::FORBIDDEN,
                "csrf_mismatch",
            )));
        }
        let computed_hash = server_auth::js::digest(csrf_token);
        if !server_auth::js::ct_eq(&computed_hash, csrf_hash) {
            return Err(Box::new(error_response(
                StatusCode::FORBIDDEN,
                "csrf_mismatch",
            )));
        }
    }
    Ok(identity)
}

async fn read_bounded_json_body<T>(req: Request) -> Result<T, Box<Response<Body>>>
where
    T: for<'de> Deserialize<'de>,
{
    if !has_json_content_type(req.headers()) {
        return Err(Box::new(error_response(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
        )));
    }
    let raw_body =
        match axum::body::to_bytes(req.into_body(), MAX_WORKFLOW_CLOSET_REQUEST_BYTES).await {
            Ok(b) => b,
            Err(err) => {
                if err.into_inner().is::<http_body_util::LengthLimitError>() {
                    return Err(Box::new(error_response(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "payload_too_large",
                    )));
                }
                return Err(Box::new(error_response(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                )));
            }
        };
    if raw_body.is_empty() || raw_body.contains(&0u8) {
        return Err(Box::new(error_response(
            StatusCode::BAD_REQUEST,
            "invalid_request",
        )));
    }
    serde_json::from_slice(&raw_body)
        .map_err(|_| Box::new(error_response(StatusCode::BAD_REQUEST, "invalid_request")))
}

struct StrictFilledBlanks(BTreeMap<String, BlankValue>);

impl<'de> Deserialize<'de> for StrictFilledBlanks {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct BlanksVisitor;

        impl<'de> Visitor<'de> for BlanksVisitor {
            type Value = StrictFilledBlanks;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON map of unique blank keys bounded by MAX_BLANKS_PER_REQUEST")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut out: BTreeMap<String, BlankValue> = BTreeMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    if out.contains_key(&key) {
                        return Err(de::Error::custom("duplicate blank key"));
                    }
                    if out.len() >= MAX_BLANKS_PER_REQUEST {
                        return Err(de::Error::custom("too many blanks"));
                    }
                    let val: BlankValue = map.next_value()?;
                    out.insert(key, val);
                }
                Ok(StrictFilledBlanks(out))
            }
        }

        deserializer.deserialize_map(BlanksVisitor)
    }
}

struct RenderPlanHttpRequest {
    template_id: BuiltInWorkflowId,
    filled_blanks: BTreeMap<String, BlankValue>,
    mode: WorkflowExecutionMode,
}

impl<'de> Deserialize<'de> for RenderPlanHttpRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &["templateId", "filledBlanks", "mode"];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = RenderPlanHttpRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object containing only templateId, filledBlanks, and mode")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut template_id: Option<BuiltInWorkflowId> = None;
                let mut filled_blanks: Option<StrictFilledBlanks> = None;
                let mut mode: Option<WorkflowExecutionMode> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "templateId" => {
                            if template_id.is_some() {
                                return Err(de::Error::duplicate_field("templateId"));
                            }
                            template_id = Some(map.next_value()?);
                        }
                        "filledBlanks" => {
                            if filled_blanks.is_some() {
                                return Err(de::Error::duplicate_field("filledBlanks"));
                            }
                            filled_blanks = Some(map.next_value()?);
                        }
                        "mode" => {
                            if mode.is_some() {
                                return Err(de::Error::duplicate_field("mode"));
                            }
                            mode = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(RenderPlanHttpRequest {
                    template_id: template_id.ok_or_else(|| de::Error::missing_field("templateId"))?,
                    filled_blanks: filled_blanks
                        .ok_or_else(|| de::Error::missing_field("filledBlanks"))?
                        .0,
                    mode: mode.ok_or_else(|| de::Error::missing_field("mode"))?,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

struct CompareBenchmarkHttpRequest {
    baseline: BenchmarkMetrics,
    guided: BenchmarkMetrics,
}

impl<'de> Deserialize<'de> for CompareBenchmarkHttpRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &["baseline", "guided"];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = CompareBenchmarkHttpRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object containing only baseline and guided")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut baseline: Option<BenchmarkMetrics> = None;
                let mut guided: Option<BenchmarkMetrics> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "baseline" => {
                            if baseline.is_some() {
                                return Err(de::Error::duplicate_field("baseline"));
                            }
                            baseline = Some(map.next_value()?);
                        }
                        "guided" => {
                            if guided.is_some() {
                                return Err(de::Error::duplicate_field("guided"));
                            }
                            guided = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(CompareBenchmarkHttpRequest {
                    baseline: baseline.ok_or_else(|| de::Error::missing_field("baseline"))?,
                    guided: guided.ok_or_else(|| de::Error::missing_field("guided"))?,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

struct ActivityAuditHttpRequest {
    input: ActivityAuditInput,
}

impl<'de> Deserialize<'de> for ActivityAuditHttpRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &["input"];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = ActivityAuditHttpRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object containing only input")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut input: Option<ActivityAuditInput> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "input" => {
                            if input.is_some() {
                                return Err(de::Error::duplicate_field("input"));
                            }
                            input = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(ActivityAuditHttpRequest {
                    input: input.ok_or_else(|| de::Error::missing_field("input"))?,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

fn map_workflow_error(err: WorkflowClosetError) -> Response<Body> {
    let status = match err {
        WorkflowClosetError::Disabled => StatusCode::NOT_FOUND,
        WorkflowClosetError::OptInRequired
        | WorkflowClosetError::UnsafeBlankContent
        | WorkflowClosetError::UnsafeUrl
        | WorkflowClosetError::SensitiveActivityForbidden => StatusCode::FORBIDDEN,
        WorkflowClosetError::TooManyBlanks => StatusCode::UNPROCESSABLE_ENTITY,
        WorkflowClosetError::UnknownTemplate
        | WorkflowClosetError::MissingBlank
        | WorkflowClosetError::UnknownBlank
        | WorkflowClosetError::BlankTypeMismatch
        | WorkflowClosetError::InvalidBlankValue
        | WorkflowClosetError::InvalidDimension
        | WorkflowClosetError::InvalidDuration
        | WorkflowClosetError::InvalidChoice
        | WorkflowClosetError::InvalidBenchmarkInput
        | WorkflowClosetError::InvalidActivityInput => StatusCode::BAD_REQUEST,
    };
    error_response(status, err.code())
}

/// `GET /templates`: list the curated built-in workflow templates from [`WorkflowRegistry`].
/// Strictly OFF by default (`404` + security headers before touching method/auth).
pub async fn serve_workflow_templates(
    State(state): State<WorkflowClosetHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::GET {
        return method_not_allowed("GET");
    }
    if let Err(res) = authenticate_and_check_origin_and_csrf(&state, req.headers(), false) {
        return *res;
    }
    json_response(
        StatusCode::OK,
        &TemplatesHttpResponse {
            templates: state.registry.list(),
            activity_audit_opt_in: state.activity_audit_opt_in,
            auto_execute_allowed: false,
        },
    )
}

/// `POST /render-plan`: validate typed blanks and render a built-in template from the
/// authoritative [`WorkflowRegistry`] (no client-injected templates, never auto-executes).
pub async fn serve_workflow_render_plan(
    State(state): State<WorkflowClosetHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::POST {
        return method_not_allowed("POST");
    }
    if let Err(res) = authenticate_and_check_origin_and_csrf(&state, req.headers(), true) {
        return *res;
    }
    let parsed: RenderPlanHttpRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };
    if state.registry.get(parsed.template_id).is_none() {
        return map_workflow_error(WorkflowClosetError::UnknownTemplate);
    }
    match render_workflow_plan(
        state.enabled,
        parsed.template_id,
        &parsed.filled_blanks,
        parsed.mode,
    ) {
        Ok(plan) => json_response(StatusCode::OK, &plan),
        Err(err) => map_workflow_error(err),
    }
}

/// `POST /compare-benchmark`: compare baseline vs workflow-guided runs strictly with integer
/// basis points (zero floats).
pub async fn serve_workflow_compare_benchmark(
    State(state): State<WorkflowClosetHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::POST {
        return method_not_allowed("POST");
    }
    if let Err(res) = authenticate_and_check_origin_and_csrf(&state, req.headers(), true) {
        return *res;
    }
    let parsed: CompareBenchmarkHttpRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };
    match compare_workflow_benchmark(parsed.baseline, parsed.guided) {
        Ok(cmp) => json_response(StatusCode::OK, &cmp),
        Err(err) => map_workflow_error(err),
    }
}

/// `POST /activity-audit`: classify one repeatable activity using the authoritative server-owned
/// `activity_audit_opt_in` flag (clients cannot forge opt-in).
pub async fn serve_workflow_activity_audit(
    State(state): State<WorkflowClosetHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::POST {
        return method_not_allowed("POST");
    }
    if let Err(res) = authenticate_and_check_origin_and_csrf(&state, req.headers(), true) {
        return *res;
    }
    let parsed: ActivityAuditHttpRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };
    match classify_activity_audit(state.enabled, state.activity_audit_opt_in, &parsed.input) {
        Ok(plan) => json_response(StatusCode::OK, &plan),
        Err(err) => map_workflow_error(err),
    }
}

async fn serve_closet_not_found() -> Response<Body> {
    error_response(StatusCode::NOT_FOUND, "not_found")
}

/// Build the fail-closed workflow-closet Axum [`Router`]
/// (NOT wired to any live server route yet).
pub fn workflow_closet_router(state: WorkflowClosetHttpState) -> Router {
    Router::new()
        .route("/templates", any(serve_workflow_templates))
        .route("/render-plan", any(serve_workflow_render_plan))
        .route("/compare-benchmark", any(serve_workflow_compare_benchmark))
        .route("/activity-audit", any(serve_workflow_activity_audit))
        .fallback(serve_closet_not_found)
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part_blanks() -> BTreeMap<String, BlankValue> {
        let mut m = BTreeMap::new();
        m.insert("part_name".to_owned(), BlankValue::Text("cable clip".to_owned()));
        m.insert("width_mm".to_owned(), BlankValue::DimensionMm(42));
        m.insert("material".to_owned(), BlankValue::Material("petg".to_owned()));
        m.insert("use_case".to_owned(), BlankValue::Choice("workshop_jig".to_owned()));
        m
    }

    #[test]
    fn feature_flag_is_strictly_off_by_default_and_fails_closed() {
        assert!(!workflow_closet_enabled_from_str(None));
        assert!(!workflow_closet_enabled_from_str(Some("")));
        assert!(!workflow_closet_enabled_from_str(Some("0")));
        assert!(!workflow_closet_enabled_from_str(Some("false")));
        assert!(!workflow_closet_enabled_from_str(Some("yes")));
        assert!(!workflow_closet_enabled_from_str(Some("on")));
        assert!(workflow_closet_enabled_from_str(Some("1")));
        assert!(workflow_closet_enabled_from_str(Some("  1  ")));
        assert!(workflow_closet_enabled_from_str(Some("TRUE")));
        assert!(workflow_closet_enabled_from_str(Some("\tTrUe\n")));

        assert_eq!(
            render_workflow_plan(
                false,
                BuiltInWorkflowId::Make3dPrintedPart,
                &part_blanks(),
                WorkflowExecutionMode::FixedStepsOnly,
            ),
            Err(WorkflowClosetError::Disabled)
        );
    }

    #[test]
    fn renders_all_four_templates_with_bounded_budgets_and_never_auto_executes() {
        let templates = built_in_workflow_templates();
        assert_eq!(templates.len(), 4);
        for id in [
            BuiltInWorkflowId::Make3dPrintedPart,
            BuiltInWorkflowId::MakeMould,
            BuiltInWorkflowId::MakeVideo,
            BuiltInWorkflowId::WatchLink,
        ] {
            let expected = format!("\"{}\"", id.as_str());
            assert_eq!(serde_json::to_string(&id).ok().as_deref(), Some(expected.as_str()));
            assert_eq!(
                serde_json::from_str::<BuiltInWorkflowId>(&expected).ok(),
                Some(id)
            );
        }

        let part = render_workflow_plan(
            true,
            BuiltInWorkflowId::Make3dPrintedPart,
            &part_blanks(),
            WorkflowExecutionMode::FixedStepsOnly,
        );
        assert!(part.is_ok());
        let p = part.ok();
        assert_eq!(
            p.as_ref().map(|r| r.rendered_sentence.as_str()),
            Some("Design a cable clip sized 42 mm in petg for workshop_jig.")
        );
        assert_eq!(
            p.as_ref().map(|r| (
                r.commercial_licence_check_required,
                r.uses_real_tools_only,
                r.auto_execute_allowed,
                r.requires_user_confirmation,
            )),
            Some((true, true, false, true))
        );

        // Mould novel step stays capped under FixedStepsOnly, unlocked only under AllowFullThinkingForNovel.
        let mut mould_blanks = BTreeMap::new();
        mould_blanks.insert("mould_style".to_owned(), BlankValue::Choice("two_part_split".to_owned()));
        mould_blanks.insert("part_name".to_owned(), BlankValue::Text("knob".to_owned()));
        mould_blanks.insert("cavity_mm".to_owned(), BlankValue::DimensionMm(60));
        mould_blanks.insert("material".to_owned(), BlankValue::Material("silicone".to_owned()));

        let capped = render_workflow_plan(
            true,
            BuiltInWorkflowId::MakeMould,
            &mould_blanks,
            WorkflowExecutionMode::FixedStepsOnly,
        );
        let novel_capped = capped
            .ok()
            .and_then(|r| r.steps.into_iter().find(|s| s.step_kind == "novel_problem"));
        assert_eq!(
            novel_capped.map(|s| (s.max_thinking_tokens, s.full_thinking_allowed)),
            Some((Some(DEFAULT_MAX_GAP_THINKING_TOKENS), false))
        );

        let full = render_workflow_plan(
            true,
            BuiltInWorkflowId::MakeMould,
            &mould_blanks,
            WorkflowExecutionMode::AllowFullThinkingForNovel,
        );
        let novel_full = full
            .ok()
            .and_then(|r| r.steps.into_iter().find(|s| s.step_kind == "novel_problem"));
        assert_eq!(
            novel_full.map(|s| (s.max_thinking_tokens, s.full_thinking_allowed)),
            Some((None, true))
        );

        // Video template renders cleanly with real tools flag.
        let mut video_blanks = BTreeMap::new();
        video_blanks.insert("duration_sec".to_owned(), BlankValue::DurationSec(90));
        video_blanks.insert("style".to_owned(), BlankValue::Choice("demo".to_owned()));
        video_blanks.insert("topic".to_owned(), BlankValue::Text("bench power supply".to_owned()));
        video_blanks.insert("aspect".to_owned(), BlankValue::Choice("16x9".to_owned()));
        let video = render_workflow_plan(
            true,
            BuiltInWorkflowId::MakeVideo,
            &video_blanks,
            WorkflowExecutionMode::FixedStepsOnly,
        );
        assert_eq!(
            video.ok().map(|r| (r.uses_real_tools_only, r.auto_execute_allowed)),
            Some((true, false))
        );

        // WatchLink renders RAM-only with public HTTPS URL.
        let mut watch_blanks = BTreeMap::new();
        watch_blanks.insert(
            "link_url".to_owned(),
            BlankValue::SafeUrl("https://example.org/video/42".to_owned()),
        );
        watch_blanks.insert("focus_note".to_owned(), BlankValue::Text("key steps".to_owned()));
        let watch = render_workflow_plan(
            true,
            BuiltInWorkflowId::WatchLink,
            &watch_blanks,
            WorkflowExecutionMode::FixedStepsOnly,
        );
        assert_eq!(
            watch.ok().map(|r| (r.ram_only_no_disk_download, r.auto_execute_allowed)),
            Some((true, false))
        );
    }

    #[test]
    fn blank_validation_blocks_injection_privacy_leaks_and_ssrf_urls() {
        let mut bad_text = part_blanks();
        bad_text.insert(
            "part_name".to_owned(),
            BlankValue::Text("{{evil}}".to_owned()),
        );
        assert_eq!(
            render_workflow_plan(
                true,
                BuiltInWorkflowId::Make3dPrintedPart,
                &bad_text,
                WorkflowExecutionMode::FixedStepsOnly,
            ),
            Err(WorkflowClosetError::UnsafeBlankContent)
        );

        for forbidden in [
            "var/lib/noevia-diary/x",
            "novie-home/notes",
            "Notes  to  check",
            "tok_sk-123456",
            "\"sk-123456\"",
            "'ghp_abc123'",
            "#sk-123456",
            "@ghp_abc123",
            "+sk_abc123",
            "~gho_abc123",
            "!glpat-abc123",
            "bad\0null",
            "bidi\u{202E}name",
            "tag\u{E0061}smuggle",
            "\u{FF5B}\u{FF5B}evil\u{FF5D}\u{FF5D}",
            "$(whoami)",
        ] {
            let mut m = part_blanks();
            m.insert("part_name".to_owned(), BlankValue::Text(forbidden.to_owned()));
            assert_eq!(
                render_workflow_plan(
                    true,
                    BuiltInWorkflowId::Make3dPrintedPart,
                    &m,
                    WorkflowExecutionMode::FixedStepsOnly,
                ),
                Err(WorkflowClosetError::UnsafeBlankContent),
                "expected UnsafeBlankContent for {forbidden:?}"
            );
        }

        // Dimension, choice, missing, and unknown blanks fail closed.
        let mut bad_dim = part_blanks();
        bad_dim.insert("width_mm".to_owned(), BlankValue::DimensionMm(999));
        assert_eq!(
            render_workflow_plan(
                true,
                BuiltInWorkflowId::Make3dPrintedPart,
                &bad_dim,
                WorkflowExecutionMode::FixedStepsOnly,
            ),
            Err(WorkflowClosetError::InvalidDimension)
        );

        let mut missing = part_blanks();
        missing.remove("material");
        assert_eq!(
            render_workflow_plan(
                true,
                BuiltInWorkflowId::Make3dPrintedPart,
                &missing,
                WorkflowExecutionMode::FixedStepsOnly,
            ),
            Err(WorkflowClosetError::MissingBlank)
        );

        let mut extra = part_blanks();
        extra.insert("extra".to_owned(), BlankValue::Text("x".to_owned()));
        assert_eq!(
            render_workflow_plan(
                true,
                BuiltInWorkflowId::Make3dPrintedPart,
                &extra,
                WorkflowExecutionMode::FixedStepsOnly,
            ),
            Err(WorkflowClosetError::UnknownBlank)
        );

        // SafeUrl blocks non-HTTP schemes, userinfo, private/loopback/link-local IPs, shorthand IPs, IPv6, and local hosts.
        let bad_urls = [
            "file:///etc/passwd".to_owned(),
            "javascript:alert(1)".to_owned(),
            "data:text/html,hi".to_owned(),
            "https://user:pass@example.org/v".to_owned(),
            "http://127.0.0.1/v".to_owned(),
            format!("https://{}.{}.{}.{}/v", 10, 0, 0, 5),
            format!("https://{}.{}.{}.{}/v", 172, 16, 1, 2),
            format!("https://{}.{}.{}.{}/v", 192, 168, 1, 1),
            format!("https://{}.{}.{}.{}/latest/meta-data", 169, 254, 169, 254),
            format!("https://{}.{}.{}.{}/v", 100, 64, 0, 1),
            "https://2130706433/v".to_owned(),
            "https://0x7f000001/v".to_owned(),
            "https://[::1]/v".to_owned(),
            format!("https://[{}00::1]/v", "fc"),
            "https://localhost/v".to_owned(),
            format!("https://nas.{}/v", "local"),
            "https://intranet/v".to_owned(),
            format!("https://box.{}.{}/v", "ts", "net"),
            "https://example.org/noevia-diary".to_owned(),
            "https://example.org/noevia%2ddiary".to_owned(),
            "https://example.org/notes%20to%20check".to_owned(),
            "https://example.org/?q=%22sk-123456%22".to_owned(),
            "https://example.org/{{evil}}".to_owned(),
            "http://0177.0.0.1/".to_owned(),
            "http://+0177.0.0.1/".to_owned(),
            format!("http://0{}.{}.{}.{}/", 12, 0, 0, 1),
            "http://127.0.0.0x1/".to_owned(),
            format!("http://{}.{}.{}.0xfe/", 169, 254, 169),
            format!("http://{}.{}.0x1.0x1/", 192, 168),
            format!("https://{}.{}.{}.{}/v", 198, 18, 0, 1),
            format!("https://{}.{}.{}.{}/v", 203, 0, 113, 1),
            "https://127.0.0.1\u{3002}/v".to_owned(),
            "https://example.org\u{FF20}127.0.0.1/".to_owned(),
            "https://a.b;id/".to_owned(),
            "https://[example.org]foo/v".to_owned(),
            "https://example.org/v\u{00A0}x".to_owned(),
        ];
        for bad_url in bad_urls {
            let mut m = BTreeMap::new();
            m.insert("link_url".to_owned(), BlankValue::SafeUrl(bad_url.clone()));
            m.insert("focus_note".to_owned(), BlankValue::Text("ok".to_owned()));
            assert_eq!(
                render_workflow_plan(
                    true,
                    BuiltInWorkflowId::WatchLink,
                    &m,
                    WorkflowExecutionMode::FixedStepsOnly,
                ),
                Err(WorkflowClosetError::UnsafeUrl),
                "expected UnsafeUrl for {bad_url:?}"
            );
        }
    }

    #[test]
    fn benchmark_comparator_uses_exact_integer_basis_points() {
        let baseline = BenchmarkMetrics {
            accuracy_bps: 8_000,
            thinking_tokens: 10_000,
            wall_ms: 20_000,
            deterministic_steps: 1,
            total_steps: 5,
        };
        let guided = BenchmarkMetrics {
            accuracy_bps: 8_500,
            thinking_tokens: 2_500,
            wall_ms: 10_000,
            deterministic_steps: 4,
            total_steps: 5,
        };
        let cmp = compare_workflow_benchmark(baseline, guided);
        assert_eq!(
            cmp,
            Ok(WorkflowBenchmarkComparison {
                baseline_accuracy_bps: 8_000,
                guided_accuracy_bps: 8_500,
                accuracy_delta_bps: 500,
                thinking_token_reduction_bps: 7_500,
                wall_time_reduction_bps: 5_000,
                baseline_deterministic_coverage_bps: 2_000,
                guided_deterministic_coverage_bps: 8_000,
                meets_promotion_bar: true,
            })
        );

        // Accuracy regression fails promotion bar even when faster.
        let regressed = BenchmarkMetrics {
            accuracy_bps: 7_999,
            ..guided
        };
        assert_eq!(
            compare_workflow_benchmark(baseline, regressed)
                .ok()
                .map(|c| c.meets_promotion_bar),
            Some(false)
        );

        // Invalid inputs fail closed.
        let bad = BenchmarkMetrics {
            accuracy_bps: 10_001,
            ..guided
        };
        assert_eq!(
            compare_workflow_benchmark(baseline, bad),
            Err(WorkflowClosetError::InvalidBenchmarkInput)
        );
        let bad_steps = BenchmarkMetrics {
            deterministic_steps: 6,
            total_steps: 5,
            ..guided
        };
        assert_eq!(
            compare_workflow_benchmark(baseline, bad_steps),
            Err(WorkflowClosetError::InvalidBenchmarkInput)
        );
    }

    #[test]
    fn activity_audit_is_opt_in_private_and_sorts_all_five_outcomes() {
        let base = ActivityAuditInput {
            source_kind: ActivitySourceKind::WorkflowSummary,
            activity_label: "weekly cable sorting".to_owned(),
            notes_summary: "repeatable bench setup".to_owned(),
            is_repeatable: true,
            has_fixed_io: true,
            deterministic_possible: true,
            needs_judgment_or_coordination: false,
            requires_physical_only_step: false,
            personal_creative_or_sensitive: false,
            has_physical_improvement_opportunity: false,
        };

        assert_eq!(
            classify_activity_audit(false, true, &base),
            Err(WorkflowClosetError::Disabled)
        );
        assert_eq!(
            classify_activity_audit(true, false, &base),
            Err(WorkflowClosetError::OptInRequired)
        );

        for bad_src in [
            ActivitySourceKind::Diary,
            ActivitySourceKind::PrivateTime,
            ActivitySourceKind::Dreams,
            ActivitySourceKind::Credentials,
            ActivitySourceKind::RawPersonalTranscript,
            ActivitySourceKind::Unknown,
        ] {
            let mut inp = base.clone();
            inp.source_kind = bad_src;
            assert_eq!(
                classify_activity_audit(true, true, &inp),
                Err(WorkflowClosetError::SensitiveActivityForbidden)
            );
        }

        let mut leaky = base.clone();
        leaky.notes_summary = "check noevia-diary logs".to_owned();
        assert_eq!(
            classify_activity_audit(true, true, &leaky),
            Err(WorkflowClosetError::SensitiveActivityForbidden)
        );
        let mut tab_label = base.clone();
        tab_label.activity_label = "\tweekly sorting".to_owned();
        assert_eq!(
            classify_activity_audit(true, true, &tab_label),
            Err(WorkflowClosetError::SensitiveActivityForbidden)
        );
        let mut inj_label = base.clone();
        inj_label.activity_label = "{{evil}}".to_owned();
        assert_eq!(
            classify_activity_audit(true, true, &inj_label),
            Err(WorkflowClosetError::SensitiveActivityForbidden)
        );

        // Benign words containing "sk-"/"sk_" substrings pass cleanly.
        for benign in ["desk-lamp", "mask-holder", "task-list", "disk_tray"] {
            let mut m = part_blanks();
            m.insert("part_name".to_owned(), BlankValue::Text(benign.to_owned()));
            assert!(
                render_workflow_plan(
                    true,
                    BuiltInWorkflowId::Make3dPrintedPart,
                    &m,
                    WorkflowExecutionMode::FixedStepsOnly,
                )
                .is_ok(),
                "expected benign blank {benign:?} to pass"
            );
        }

        // 1. CodeCanDoIt
        assert_eq!(
            classify_activity_audit(true, true, &base)
                .ok()
                .map(|p| (p.outcome, p.auto_create_allowed, p.auto_run_allowed)),
            Some((ActivityAuditOutcome::CodeCanDoIt, false, false))
        );

        // 2. NovieCanDoIt
        let mut novie = base.clone();
        novie.deterministic_possible = false;
        novie.needs_judgment_or_coordination = true;
        assert_eq!(
            classify_activity_audit(true, true, &novie)
                .ok()
                .map(|p| p.outcome),
            Some(ActivityAuditOutcome::NovieCanDoIt)
        );

        // 3. UserWithHelp
        let mut user_help = base.clone();
        user_help.requires_physical_only_step = true;
        assert_eq!(
            classify_activity_audit(true, true, &user_help)
                .ok()
                .map(|p| p.outcome),
            Some(ActivityAuditOutcome::UserWithHelp)
        );

        // 4. KeepUserOwned
        let mut personal = base.clone();
        personal.personal_creative_or_sensitive = true;
        assert_eq!(
            classify_activity_audit(true, true, &personal)
                .ok()
                .map(|p| p.outcome),
            Some(ActivityAuditOutcome::KeepUserOwned)
        );

        // 5. BuildToolJigPartOrBoard
        let mut jig = base;
        jig.has_physical_improvement_opportunity = true;
        let jig_plan = classify_activity_audit(true, true, &jig).ok();
        assert_eq!(
            jig_plan.as_ref().map(|p| p.outcome),
            Some(ActivityAuditOutcome::BuildToolJigPartOrBoard)
        );
        assert_eq!(
            jig_plan
                .and_then(|p| p.recommended_workflow_candidate)
                .map(|c| (c.suggested_template, c.auto_create_allowed, c.auto_run_allowed)),
            Some((Some(BuiltInWorkflowId::Make3dPrintedPart), false, false))
        );
    }
}
