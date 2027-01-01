//! Local-only video/audio/caption stream splitter & watcher routing policy (`H32b`).
//!
//! Strictly gated behind [`VideoSplitterConfig::enabled`] (`NOEVIA_VIDEO_SPLITTER_ENABLED=1`),
//! default **OFF**. Pure Rust with zero new dependencies.
//!
//! Hard invariants (owner + Novie's 3 mandatory changes):
//! 1. **Strictly local-only:** zero external upload/egress; remote URLs, `..` traversal,
//!    null bytes, and Diary/Novie-private paths fail closed.
//! 2. **Bounded frame cap:** at most [`MAX_VIDEO_FRAMES`] (`36`) sparse keyframes; any
//!    `frame_cap == 0 || frame_cap > MAX_VIDEO_FRAMES` fails closed.
//! 3. **Audio beats captions:** canonical reading order is always
//!    [`CanonicalReadOrder::AudioFirstThenCaptionsThenVideo`]. Discrepancies always mark
//!    audio as authoritative ([`Authority::AudioOverridesCaption`]) with an explicit note.
//! 4. **Watcher division & autonomy:** long/batch videos or busy/private time route to a
//!    specialized watcher that reports **only** to Novie (`may_reply_to_owner: false`,
//!    `report_recipient: "novie_only"`). Reading is always Novie's choice
//!    (`novie_reading_optional: true`), and her private time is never interrupted.
//! 5. **Argument-array-only commands:** `ffmpeg` plans return `Vec<String>` argv arrays,
//!    never shell-concatenated command strings, with `-protocol_whitelist file`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Environment variable that opts in to enabling the local video splitter.
pub const ENV_VIDEO_SPLITTER_ENABLED: &str = "NOEVIA_VIDEO_SPLITTER_ENABLED";

/// Hard upper bound on extracted video keyframes ("a few dozen frames").
pub const MAX_VIDEO_FRAMES: usize = 36;

/// Maximum duration (in seconds) for a single clip to qualify as "short".
pub const SHORT_CLIP_MAX_SECS: u64 = 180;

/// Maximum caption input size in bytes (4 MiB).
pub const MAX_CAPTION_BYTES: usize = 4 * 1024 * 1024;

/// Maximum number of parsed caption cues.
pub const MAX_CAPTION_CUES: usize = 10_000;

/// Maximum length of a single caption line in bytes.
pub const MAX_LINE_BYTES: usize = 16 * 1024;

/// Maximum length of a local path argument in bytes.
pub const MAX_PATH_BYTES: usize = 4096;

/// Structural invariant: specialized watchers report solely to Novie.
pub const REPORT_RECIPIENT_NOVIE_ONLY: &str = "novie_only";

/// Blocked path segments (lowercased) protecting Diary and Novie-private locations.
const BLOCKED_PATH_SEGMENTS: &[&str] = &[
    "noevia-diary",
    "diaryro",
    "diary",
    "novie-home",
    "opencloud-drive",
    "notes to check",
    ".ssh",
];

/// Feature-gate configuration for the local video splitter. Default is strictly OFF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct VideoSplitterConfig {
    /// Master gate (`NOEVIA_VIDEO_SPLITTER_ENABLED=1`). Default: `false`.
    pub enabled: bool,
}

impl VideoSplitterConfig {
    /// Load configuration from the environment variable. Enabled only when set to `"1"`.
    #[must_use]
    pub fn from_env() -> Self {
        let enabled = std::env::var(ENV_VIDEO_SPLITTER_ENABLED)
            .map(|v| v.trim() == "1")
            .unwrap_or(false);
        Self { enabled }
    }
}

/// Errors returned by the video splitter and policy module (fail-closed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoSplitError {
    /// Module is disabled (default OFF).
    FeatureDisabled,
    /// Input or output attempted a remote URL / egress scheme.
    RemoteEgressBlocked { scheme: String },
    /// Path was empty, malformed, contained traversal/control chars, or started with `-`.
    InvalidPath { reason: String },
    /// Path targeted a blocked Diary or Novie-private location.
    BlockedPrivatePath,
    /// Requested keyframe cap was 0 or exceeded [`MAX_VIDEO_FRAMES`].
    InvalidFrameCap { requested: usize, max: usize },
    /// Caption input exceeded [`MAX_CAPTION_BYTES`].
    CaptionTooLarge,
    /// Caption input exceeded [`MAX_CAPTION_CUES`].
    TooManyCaptionCues,
    /// A single caption line exceeded [`MAX_LINE_BYTES`].
    LineTooLong,
}

/// Canonical reading order: audio first, compare against captions, then selective video frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CanonicalReadOrder {
    AudioFirstThenCaptionsThenVideo,
}

/// Authority rule for audio-vs-caption reconciliation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Authority {
    /// Sound always beats embedded/provided captions.
    AudioOverridesCaption,
}

/// A single timestamped caption cue parsed from SRT or WebVTT.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptionCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// A single timestamped audio transcript segment (primary canonical stream).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// A safe, argument-array-only media extraction command (never shell-concatenated).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamCommand {
    pub program: String,
    pub args: Vec<String>,
    pub output_path: String,
}

/// Complete local-only 3-stream extraction plan produced by [`build_split_plan`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitPlan {
    pub source_path: String,
    pub work_dir: String,
    pub read_order: CanonicalReadOrder,
    pub local_only: bool,
    pub egress_allowed: bool,
    pub frame_cap: usize,
    pub audio_stream: StreamCommand,
    pub caption_stream: StreamCommand,
    pub video_frames: StreamCommand,
}

/// A detected disagreement between the primary audio stream and captions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamDiscrepancy {
    pub start_ms: u64,
    pub end_ms: u64,
    pub audio_text: String,
    pub caption_text: String,
    pub authority: Authority,
    pub note: String,
    pub inspect_video_frames: bool,
}

/// A bounded timestamp window flagged for selective video-frame inspection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoLookupWindow {
    pub start_ms: u64,
    pub end_ms: u64,
    pub reason: String,
}

/// Result of comparing audio transcript segments (primary) against caption cues.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconciliationReport {
    pub read_order: CanonicalReadOrder,
    pub authority: Authority,
    pub audio_segment_count: usize,
    pub caption_cue_count: usize,
    pub matched_count: usize,
    pub discrepancies: Vec<StreamDiscrepancy>,
    pub video_lookup_windows: Vec<VideoLookupWindow>,
    pub summary_note: String,
}

/// Novie's current availability state for watcher routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NovieAvailability {
    Free,
    Busy,
    PrivateTime,
}

/// Input to [`route_video_watch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchRequest {
    pub duration_secs: u64,
    pub video_count: usize,
    pub availability: NovieAvailability,
    pub owner_sent: bool,
}

/// Target selected by [`route_video_watch`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WatchTarget {
    /// Short single clip while Novie is free: delivered to Novie directly.
    NovieDirect {
        novie_reading_optional: bool,
        interrupt_novie: bool,
    },
    /// Long/batch videos, busy, or private time: delegated to a specialized watcher.
    SpecializedWatcher {
        may_reply_to_owner: bool,
        report_recipient: &'static str,
        novie_reading_optional: bool,
        interrupt_novie: bool,
    },
}

/// Decision returned by [`route_video_watch`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchRoutingDecision {
    pub target: WatchTarget,
    pub watch_always_happens: bool,
    pub is_short_single_clip: bool,
    pub read_order: CanonicalReadOrder,
    pub reason: &'static str,
}

/// Detect a URL/URI scheme prefix (e.g. `http://`, `https://`, `s3://`, `file://`, `data:`).
fn detect_remote_scheme(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with("//") || trimmed.starts_with("\\\\") {
        return Some("network-path".to_owned());
    }
    let lower = trimmed.to_ascii_lowercase();
    for prefix in [
        "http://",
        "https://",
        "ftp://",
        "ftps://",
        "s3://",
        "gs://",
        "az://",
        "ssh://",
        "scp://",
        "sftp://",
        "file://",
        "rtsp://",
        "rtmp://",
        "ws://",
        "wss://",
        "data:",
        "magnet:",
    ] {
        if lower.starts_with(prefix) {
            return Some(prefix.trim_end_matches('/').trim_end_matches(':').to_owned());
        }
    }
    // General RFC-style scheme check: <alpha><alnum|+.- >* "://"
    if let Some((before, _after)) = trimmed.split_once("://") {
        let mut chars = before.chars();
        if let Some(first) = chars.next() {
            if first.is_ascii_alphabetic()
                && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
            {
                return Some(before.to_ascii_lowercase());
            }
        }
    }
    None
}

/// Check whether a normalized path string touches a blocked Diary or Novie-private location.
fn is_blocked_private_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();

    for seg in &segments {
        for blocked in BLOCKED_PATH_SEGMENTS {
            if *seg == *blocked {
                return true;
            }
        }
    }
    // Guard `home` followed by `novie` specifically without blocking unrelated mentions.
    let mut prev: Option<&str> = None;
    for seg in &segments {
        if prev == Some("home") && *seg == "novie" {
            return true;
        }
        prev = Some(*seg);
    }
    false
}

/// Validate that `raw` is a safe, local-only file path with no remote scheme, traversal,
/// control characters, option-injection prefix, or Diary/Novie-private segment.
pub fn validate_local_path(raw: &str) -> Result<String, VideoSplitError> {
    if raw.len() > MAX_PATH_BYTES {
        return Err(VideoSplitError::InvalidPath {
            reason: "path exceeds maximum length".to_owned(),
        });
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(VideoSplitError::InvalidPath {
            reason: "path is empty".to_owned(),
        });
    }
    if trimmed
        .chars()
        .any(|c| c == '\0' || c == '\r' || c == '\n' || c.is_control())
    {
        return Err(VideoSplitError::InvalidPath {
            reason: "path contains control characters or null byte".to_owned(),
        });
    }
    if let Some(scheme) = detect_remote_scheme(trimmed) {
        return Err(VideoSplitError::RemoteEgressBlocked { scheme });
    }
    if trimmed.starts_with('-') {
        return Err(VideoSplitError::InvalidPath {
            reason: "path must not start with '-'".to_owned(),
        });
    }
    for segment in trimmed.split(['/', '\\']) {
        if segment == ".." {
            return Err(VideoSplitError::InvalidPath {
                reason: "path traversal ('..') is forbidden".to_owned(),
            });
        }
    }
    if is_blocked_private_path(trimmed) {
        return Err(VideoSplitError::BlockedPrivatePath);
    }
    Ok(trimmed.to_owned())
}

/// Validate a filesystem path both lexically and (when it exists) after canonicalizing symlinks.
pub fn validate_canonical_local_path(path: &Path) -> Result<PathBuf, VideoSplitError> {
    let raw = path.to_str().ok_or_else(|| VideoSplitError::InvalidPath {
        reason: "path is not valid UTF-8".to_owned(),
    })?;
    let validated = validate_local_path(raw)?;
    let candidate = PathBuf::from(&validated);
    if let Ok(canon) = std::fs::canonicalize(&candidate) {
        let canon_str = canon.to_str().ok_or_else(|| VideoSplitError::InvalidPath {
            reason: "canonical path is not valid UTF-8".to_owned(),
        })?;
        validate_local_path(canon_str)?;
        return Ok(canon);
    }
    Ok(candidate)
}

/// Strip simple inline VTT/HTML tags (e.g. `<v Speaker>`, `<b>`, `<00:00:01.000>`) without panicking.
fn strip_caption_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<&str>>().join(" ")
}

/// Parse a timestamp of form `HH:MM:SS,mmm`, `HH:MM:SS.mmm`, or `MM:SS.mmm` into milliseconds.
fn parse_timestamp_ms(raw: &str) -> Option<u64> {
    let cleaned = raw.trim();
    if cleaned.is_empty() {
        return None;
    }
    let (hms, ms_str) = match cleaned.split_once(',').or_else(|| cleaned.split_once('.')) {
        Some((left, right)) => (left, right),
        None => (cleaned, "0"),
    };
    if ms_str.is_empty() || ms_str.len() > 3 || !ms_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let ms_val = ms_str.parse::<u64>().ok()?;
    let ms = match ms_str.len() {
        1 => ms_val.checked_mul(100)?,
        2 => ms_val.checked_mul(10)?,
        _ => ms_val,
    };

    let parts: Vec<&str> = hms.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [mm, ss] => (0u64, mm.parse::<u64>().ok()?, ss.parse::<u64>().ok()?),
        [hh, mm, ss] => (
            hh.parse::<u64>().ok()?,
            mm.parse::<u64>().ok()?,
            ss.parse::<u64>().ok()?,
        ),
        _ => return None,
    };
    if minutes >= 60 || seconds >= 60 {
        return None;
    }
    let total_secs = hours
        .checked_mul(3600)?
        .checked_add(minutes.checked_mul(60)?)?
        .checked_add(seconds)?;
    total_secs.checked_mul(1000)?.checked_add(ms)
}

/// Parse a timing line `start --> end [optional VTT cue settings]`.
fn parse_timing_line(line: &str) -> Option<(u64, u64)> {
    let (left, right_full) = line.split_once("-->")?;
    let start_ms = parse_timestamp_ms(left)?;
    let end_token = right_full.split_whitespace().next()?;
    let end_ms = parse_timestamp_ms(end_token)?;
    if end_ms < start_ms {
        return None;
    }
    Some((start_ms, end_ms))
}

fn check_caption_bounds(input: &str) -> Result<(), VideoSplitError> {
    if input.len() > MAX_CAPTION_BYTES {
        return Err(VideoSplitError::CaptionTooLarge);
    }
    for line in input.lines() {
        if line.len() > MAX_LINE_BYTES {
            return Err(VideoSplitError::LineTooLong);
        }
    }
    Ok(())
}

/// Parse raw SRT bytes lossily (handles malformed UTF-8 without panicking).
pub fn parse_srt_bytes(bytes: &[u8]) -> Result<Vec<CaptionCue>, VideoSplitError> {
    if bytes.len() > MAX_CAPTION_BYTES {
        return Err(VideoSplitError::CaptionTooLarge);
    }
    let lossy = String::from_utf8_lossy(bytes);
    parse_srt(&lossy)
}

/// Parse raw WebVTT bytes lossily (handles malformed UTF-8 without panicking).
pub fn parse_vtt_bytes(bytes: &[u8]) -> Result<Vec<CaptionCue>, VideoSplitError> {
    if bytes.len() > MAX_CAPTION_BYTES {
        return Err(VideoSplitError::CaptionTooLarge);
    }
    let lossy = String::from_utf8_lossy(bytes);
    parse_vtt(&lossy)
}

/// Parse SubRip (`.srt`) captions into deterministic timestamped [`CaptionCue`]s.
/// Malformed blocks and reversed timestamps are safely skipped without panicking.
pub fn parse_srt(input: &str) -> Result<Vec<CaptionCue>, VideoSplitError> {
    check_caption_bounds(input)?;
    let cleaned = input.trim_start_matches('\u{feff}');
    let mut cues: Vec<CaptionCue> = Vec::new();
    let mut lines = cleaned.lines().peekable();

    while let Some(raw_line) = lines.next() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let timing_line = if line.contains("-->") {
            line
        } else if line.bytes().all(|b| b.is_ascii_digit()) {
            match lines.next() {
                Some(next) => next.trim(),
                None => break,
            }
        } else {
            continue;
        };

        let Some((start_ms, end_ms)) = parse_timing_line(timing_line) else {
            continue;
        };

        let mut text_lines: Vec<String> = Vec::new();
        while let Some(peeked) = lines.peek() {
            let trimmed = peeked.trim();
            if trimmed.is_empty() {
                let _ = lines.next();
                break;
            }
            text_lines.push(strip_caption_tags(trimmed));
            let _ = lines.next();
        }
        let text = text_lines
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<String>>()
            .join(" ");
        if text.is_empty() {
            continue;
        }
        if cues.len() >= MAX_CAPTION_CUES {
            return Err(VideoSplitError::TooManyCaptionCues);
        }
        cues.push(CaptionCue {
            start_ms,
            end_ms,
            text,
        });
    }
    Ok(cues)
}

/// Parse WebVTT (`.vtt`) captions into deterministic timestamped [`CaptionCue`]s.
/// Strips cue settings and inline tags; skips `NOTE`/`STYLE`/`REGION` blocks and malformed cues.
pub fn parse_vtt(input: &str) -> Result<Vec<CaptionCue>, VideoSplitError> {
    check_caption_bounds(input)?;
    let cleaned = input.trim_start_matches('\u{feff}');
    let mut cues: Vec<CaptionCue> = Vec::new();
    let mut lines = cleaned.lines().peekable();

    // Skip optional WEBVTT header block up to first blank line.
    if let Some(first) = lines.peek() {
        if first.trim().starts_with("WEBVTT") {
            while let Some(line) = lines.next() {
                if line.trim().is_empty() {
                    break;
                }
            }
        }
    }

    while let Some(raw_line) = lines.next() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("NOTE") || line == "STYLE" || line == "REGION" {
            for skip in lines.by_ref() {
                if skip.trim().is_empty() {
                    break;
                }
            }
            continue;
        }

        let timing_line = if line.contains("-->") {
            line
        } else {
            match lines.next() {
                Some(next) if next.contains("-->") => next.trim(),
                _ => continue,
            }
        };

        let Some((start_ms, end_ms)) = parse_timing_line(timing_line) else {
            continue;
        };

        let mut text_lines: Vec<String> = Vec::new();
        while let Some(peeked) = lines.peek() {
            let trimmed = peeked.trim();
            if trimmed.is_empty() {
                let _ = lines.next();
                break;
            }
            text_lines.push(strip_caption_tags(trimmed));
            let _ = lines.next();
        }
        let text = text_lines
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<String>>()
            .join(" ");
        if text.is_empty() {
            continue;
        }
        if cues.len() >= MAX_CAPTION_CUES {
            return Err(VideoSplitError::TooManyCaptionCues);
        }
        cues.push(CaptionCue {
            start_ms,
            end_ms,
            text,
        });
    }
    Ok(cues)
}

/// Join a validated `work_dir` and a relative output file path cleanly.
fn join_work_path(work_dir: &str, relative: &str) -> String {
    let trimmed = work_dir.trim_end_matches(['/', '\\']);
    format!("{trimmed}/{relative}")
}

/// Build safe, argument-array-only `ffmpeg` extraction commands for 3 separate local streams:
/// 1. `audio_stream` (16kHz mono PCM WAV — PRIMARY canonical stream)
/// 2. `caption_stream` (embedded subtitle extract to WebVTT)
/// 3. `video_frames` (on-demand sparse keyframes strictly capped at `frame_cap <= 36`)
pub fn build_split_plan(
    config: &VideoSplitterConfig,
    input_path: &str,
    work_dir: &str,
    frame_cap: usize,
) -> Result<SplitPlan, VideoSplitError> {
    if !config.enabled {
        return Err(VideoSplitError::FeatureDisabled);
    }
    let source = validate_local_path(input_path)?;
    let out_dir = validate_local_path(work_dir)?;

    if frame_cap == 0 || frame_cap > MAX_VIDEO_FRAMES {
        return Err(VideoSplitError::InvalidFrameCap {
            requested: frame_cap,
            max: MAX_VIDEO_FRAMES,
        });
    }

    let audio_out = join_work_path(&out_dir, "audio.wav");
    let caption_out = join_work_path(&out_dir, "captions.vtt");
    let frames_out = join_work_path(&out_dir, "frames/frame_%03d.jpg");

    let audio_stream = StreamCommand {
        program: "ffmpeg".to_owned(),
        args: vec![
            "-nostdin".to_owned(),
            "-hide_banner".to_owned(),
            "-y".to_owned(),
            "-protocol_whitelist".to_owned(),
            "file".to_owned(),
            "-i".to_owned(),
            source.clone(),
            "-vn".to_owned(),
            "-ac".to_owned(),
            "1".to_owned(),
            "-ar".to_owned(),
            "16000".to_owned(),
            "-c:a".to_owned(),
            "pcm_s16le".to_owned(),
            audio_out.clone(),
        ],
        output_path: audio_out,
    };

    let caption_stream = StreamCommand {
        program: "ffmpeg".to_owned(),
        args: vec![
            "-nostdin".to_owned(),
            "-hide_banner".to_owned(),
            "-y".to_owned(),
            "-protocol_whitelist".to_owned(),
            "file".to_owned(),
            "-i".to_owned(),
            source.clone(),
            "-map".to_owned(),
            "0:s:0?".to_owned(),
            "-c:s".to_owned(),
            "webvtt".to_owned(),
            caption_out.clone(),
        ],
        output_path: caption_out,
    };

    let video_frames = StreamCommand {
        program: "ffmpeg".to_owned(),
        args: vec![
            "-nostdin".to_owned(),
            "-hide_banner".to_owned(),
            "-y".to_owned(),
            "-protocol_whitelist".to_owned(),
            "file".to_owned(),
            "-i".to_owned(),
            source.clone(),
            "-an".to_owned(),
            "-sn".to_owned(),
            "-vf".to_owned(),
            "select='eq(pict_type\\,I)'".to_owned(),
            "-vsync".to_owned(),
            "vfr".to_owned(),
            "-frames:v".to_owned(),
            frame_cap.to_string(),
            frames_out.clone(),
        ],
        output_path: frames_out,
    };

    Ok(SplitPlan {
        source_path: source,
        work_dir: out_dir,
        read_order: CanonicalReadOrder::AudioFirstThenCaptionsThenVideo,
        local_only: true,
        egress_allowed: false,
        frame_cap,
        audio_stream,
        caption_stream,
        video_frames,
    })
}

/// Normalize text for deterministic audio-vs-caption comparison.
fn normalize_for_compare(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_was_space = true;
    for ch in input.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            last_was_space = false;
        } else if !last_was_space {
            out.push(' ');
            last_was_space = true;
        }
    }
    out.trim().to_owned()
}

fn ranges_overlap(a_start: u64, a_end: u64, b_start: u64, b_end: u64) -> bool {
    a_start < b_end && b_start < a_end
}

/// Compare primary audio transcript segments against parsed caption cues.
/// Audio ALWAYS wins ([`Authority::AudioOverridesCaption`]), and every discrepancy
/// records an explicit note plus a selective video lookup window when warranted.
pub fn reconcile_audio_and_captions(
    audio_segments: &[TranscriptSegment],
    caption_cues: &[CaptionCue],
) -> ReconciliationReport {
    let mut matched_count: usize = 0;
    let mut discrepancies: Vec<StreamDiscrepancy> = Vec::new();
    let mut video_lookup_windows: Vec<VideoLookupWindow> = Vec::new();
    let mut matched_caption_flags: Vec<bool> = vec![false; caption_cues.len()];

    for seg in audio_segments {
        let norm_audio = normalize_for_compare(&seg.text);
        if norm_audio.is_empty() {
            continue;
        }

        let mut overlapping_texts: Vec<&str> = Vec::new();
        let mut window_start = seg.start_ms;
        let mut window_end = seg.end_ms;

        for (idx, cue) in caption_cues.iter().enumerate() {
            if ranges_overlap(seg.start_ms, seg.end_ms, cue.start_ms, cue.end_ms) {
                overlapping_texts.push(cue.text.as_str());
                if cue.start_ms < window_start {
                    window_start = cue.start_ms;
                }
                if cue.end_ms > window_end {
                    window_end = cue.end_ms;
                }
                if let Some(flag) = matched_caption_flags.get_mut(idx) {
                    *flag = true;
                }
            }
        }

        let combined_caption = overlapping_texts.join(" ");
        let norm_caption = normalize_for_compare(&combined_caption);

        if norm_caption.is_empty() {
            discrepancies.push(StreamDiscrepancy {
                start_ms: seg.start_ms,
                end_ms: seg.end_ms,
                audio_text: seg.text.clone(),
                caption_text: String::new(),
                authority: Authority::AudioOverridesCaption,
                note: "Audio overrides caption: speech present in audio stream with no matching caption.".to_owned(),
                inspect_video_frames: true,
            });
            video_lookup_windows.push(VideoLookupWindow {
                start_ms: seg.start_ms,
                end_ms: seg.end_ms,
                reason: "Audio contains speech missing from captions".to_owned(),
            });
        } else if norm_audio == norm_caption {
            matched_count = matched_count.saturating_add(1);
        } else {
            discrepancies.push(StreamDiscrepancy {
                start_ms: window_start,
                end_ms: window_end,
                audio_text: seg.text.clone(),
                caption_text: combined_caption,
                authority: Authority::AudioOverridesCaption,
                note: "Audio overrides caption: sound wins over caption text at this timestamp."
                    .to_owned(),
                inspect_video_frames: true,
            });
            video_lookup_windows.push(VideoLookupWindow {
                start_ms: window_start,
                end_ms: window_end,
                reason: "Audio contradicts caption; inspect selective keyframes".to_owned(),
            });
        }
    }

    // Check for captions that claim text where the primary audio stream had no overlapping speech.
    for (idx, cue) in caption_cues.iter().enumerate() {
        let already_matched = matched_caption_flags.get(idx).copied().unwrap_or(false);
        if already_matched {
            continue;
        }
        let norm_caption = normalize_for_compare(&cue.text);
        if norm_caption.is_empty() {
            continue;
        }
        discrepancies.push(StreamDiscrepancy {
            start_ms: cue.start_ms,
            end_ms: cue.end_ms,
            audio_text: String::new(),
            caption_text: cue.text.clone(),
            authority: Authority::AudioOverridesCaption,
            note: "Audio overrides caption: caption present without matching speech in primary audio stream.".to_owned(),
            inspect_video_frames: true,
        });
        video_lookup_windows.push(VideoLookupWindow {
            start_ms: cue.start_ms,
            end_ms: cue.end_ms,
            reason: "Caption has no matching speech in audio; inspect visual text/context"
                .to_owned(),
        });
    }

    let summary_note = if discrepancies.is_empty() {
        "Audio matches captions with no discrepancies.".to_owned()
    } else {
        format!(
            "Audio beats captions: {} discrepanc{} detected; primary audio stream is authoritative and {} video lookup window{} flagged.",
            discrepancies.len(),
            if discrepancies.len() == 1 { "y" } else { "ies" },
            video_lookup_windows.len(),
            if video_lookup_windows.len() == 1 { "" } else { "s" },
        )
    };

    ReconciliationReport {
        read_order: CanonicalReadOrder::AudioFirstThenCaptionsThenVideo,
        authority: Authority::AudioOverridesCaption,
        audio_segment_count: audio_segments.len(),
        caption_cue_count: caption_cues.len(),
        matched_count,
        discrepancies,
        video_lookup_windows,
        summary_note,
    }
}

/// Route a video-watch request according to Novie's division and availability policy.
///
/// Structural guarantees:
/// - Watching always happens (`watch_always_happens == true`).
/// - Reading is always Novie's choice (`novie_reading_optional == true`).
/// - Specialized watchers NEVER speak to the owner (`may_reply_to_owner == false`,
///   `report_recipient == "novie_only"`).
/// - Novie's private time is never interrupted (`interrupt_novie == false`).
#[must_use]
pub fn route_video_watch(req: &WatchRequest) -> WatchRoutingDecision {
    let is_short_single_clip = req.video_count == 1 && req.duration_secs <= SHORT_CLIP_MAX_SECS;

    let (target, reason) = match req.availability {
        NovieAvailability::PrivateTime => (
            WatchTarget::SpecializedWatcher {
                may_reply_to_owner: false,
                report_recipient: REPORT_RECIPIENT_NOVIE_ONLY,
                novie_reading_optional: true,
                interrupt_novie: false,
            },
            "private_time_delegated_to_watcher_without_interrupt",
        ),
        NovieAvailability::Free if is_short_single_clip => (
            WatchTarget::NovieDirect {
                novie_reading_optional: true,
                interrupt_novie: false,
            },
            "short_single_clip_novie_free",
        ),
        NovieAvailability::Busy => (
            WatchTarget::SpecializedWatcher {
                may_reply_to_owner: false,
                report_recipient: REPORT_RECIPIENT_NOVIE_ONLY,
                novie_reading_optional: true,
                interrupt_novie: false,
            },
            "novie_busy_delegated_to_watcher",
        ),
        NovieAvailability::Free => (
            WatchTarget::SpecializedWatcher {
                may_reply_to_owner: false,
                report_recipient: REPORT_RECIPIENT_NOVIE_ONLY,
                novie_reading_optional: true,
                interrupt_novie: false,
            },
            "long_or_batch_delegated_to_watcher",
        ),
    };

    WatchRoutingDecision {
        target,
        watch_always_happens: true,
        is_short_single_clip,
        read_order: CanonicalReadOrder::AudioFirstThenCaptionsThenVideo,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled_cfg() -> VideoSplitterConfig {
        VideoSplitterConfig { enabled: true }
    }

    #[test]
    fn default_config_is_off() {
        let cfg = VideoSplitterConfig::default();
        assert!(!cfg.enabled);
        let res = build_split_plan(&cfg, "/tmp/sample.mp4", "/tmp/out", 12);
        assert_eq!(res, Err(VideoSplitError::FeatureDisabled));
    }

    #[test]
    fn blocks_remote_urls_and_egress_schemes() {
        for url in [
            "https://example.com/video.mp4",
            "http://example.com/video.mp4",
            "ftp://example.com/video.mp4",
            "s3://bucket/video.mp4",
            "ssh://host/video.mp4",
            "file:///tmp/video.mp4",
            "rtsp://cam.example/stream",
            "gs://bucket/clip.mp4",
            "//network.example/share/clip.mp4",
            "data:text/plain,hello",
        ] {
            let err = validate_local_path(url);
            assert!(
                matches!(err, Err(VideoSplitError::RemoteEgressBlocked { .. })),
                "expected RemoteEgressBlocked for {url}, got {err:?}"
            );
        }
    }

    #[test]
    fn blocks_path_traversal_null_bytes_and_flag_injection() {
        assert!(matches!(
            validate_local_path("/tmp/safe/../secret.mp4"),
            Err(VideoSplitError::InvalidPath { .. })
        ));
        assert!(matches!(
            validate_local_path("/tmp/bad\0name.mp4"),
            Err(VideoSplitError::InvalidPath { .. })
        ));
        assert!(matches!(
            validate_local_path("-i"),
            Err(VideoSplitError::InvalidPath { .. })
        ));
        assert!(matches!(
            validate_local_path("   "),
            Err(VideoSplitError::InvalidPath { .. })
        ));
    }

    #[test]
    fn blocks_diary_and_novie_private_paths() {
        for path in [
            "/var/lib/noevia-diary/clip.mp4",
            "/var/lib/diaryro/clip.mp4",
            "/srv/home/novie/private.mp4",
            "/srv/novie-home/clip.mp4",
            "/srv/OpenCloud-Drive/clip.mp4",
            "/srv/Notes to check/clip.mp4",
            "/srv/account/.ssh/id_ed25519",
            "/tmp/diary/entry.mp4",
        ] {
            assert_eq!(
                validate_local_path(path),
                Err(VideoSplitError::BlockedPrivatePath),
                "expected BlockedPrivatePath for {path}"
            );
        }
    }

    #[test]
    fn canonical_path_check_rejects_blocked_and_accepts_safe_local() {
        let blocked = Path::new("/var/lib/noevia-diary/video.mp4");
        assert_eq!(
            validate_canonical_local_path(blocked),
            Err(VideoSplitError::BlockedPrivatePath)
        );
        let safe = Path::new("/tmp/public_clip.mp4");
        assert!(validate_canonical_local_path(safe).is_ok());
    }

    #[test]
    fn rejects_zero_and_excess_frame_caps() {
        let cfg = enabled_cfg();
        assert_eq!(
            build_split_plan(&cfg, "/tmp/clip.mp4", "/tmp/work", 0),
            Err(VideoSplitError::InvalidFrameCap {
                requested: 0,
                max: MAX_VIDEO_FRAMES
            })
        );
        assert_eq!(
            build_split_plan(&cfg, "/tmp/clip.mp4", "/tmp/work", MAX_VIDEO_FRAMES + 1),
            Err(VideoSplitError::InvalidFrameCap {
                requested: MAX_VIDEO_FRAMES + 1,
                max: MAX_VIDEO_FRAMES
            })
        );
        assert_eq!(
            build_split_plan(&cfg, "/tmp/clip.mp4", "/tmp/work", 100),
            Err(VideoSplitError::InvalidFrameCap {
                requested: 100,
                max: MAX_VIDEO_FRAMES
            })
        );
    }

    #[test]
    fn build_split_plan_succeeds_at_max_frame_cap_and_is_local_only() {
        let res = build_split_plan(&enabled_cfg(), "/tmp/clip.mp4", "/tmp/work", MAX_VIDEO_FRAMES);
        assert!(res.is_ok(), "unexpected error: {:?}", res.err());
        let Ok(plan) = res else {
            return;
        };
        assert!(plan.local_only);
        assert!(!plan.egress_allowed);
        assert_eq!(plan.frame_cap, MAX_VIDEO_FRAMES);
        assert_eq!(
            plan.read_order,
            CanonicalReadOrder::AudioFirstThenCaptionsThenVideo
        );
        assert_eq!(plan.audio_stream.program, "ffmpeg");
        assert!(plan.audio_stream.args.contains(&"16000".to_owned()));
        assert!(plan.audio_stream.args.contains(&"pcm_s16le".to_owned()));
        assert!(plan.audio_stream.args.contains(&"-protocol_whitelist".to_owned()));
        assert!(plan.caption_stream.args.contains(&"webvtt".to_owned()));
        assert!(plan.video_frames.args.contains(&"-frames:v".to_owned()));
        assert!(plan.video_frames.args.contains(&"36".to_owned()));
    }

    #[test]
    fn build_split_plan_keeps_shell_metacharacters_in_single_arg() {
        let tricky = "/tmp/clip$(whoami);rm -rf x.mp4";
        let res = build_split_plan(&enabled_cfg(), tricky, "/tmp/work", 8);
        assert!(res.is_ok(), "unexpected error: {:?}", res.err());
        let Ok(plan) = res else {
            return;
        };
        assert_eq!(plan.audio_stream.program, "ffmpeg");
        assert!(plan.audio_stream.args.iter().any(|a| a == tricky));
        assert!(plan.caption_stream.args.iter().any(|a| a == tricky));
        assert!(plan.video_frames.args.iter().any(|a| a == tricky));
    }

    #[test]
    fn parse_srt_valid_multiline_and_tags() {
        let srt = "\u{feff}1\r\n00:00:01,250 --> 00:00:03,500\r\n<i>Hello</i> world\r\nfrom line two\r\n\r\n2\r\n00:00:04,000 --> 00:00:06,100\r\nSecond cue\r\n";
        let res = parse_srt(srt);
        assert!(res.is_ok(), "unexpected parse error: {:?}", res.err());
        let Ok(cues) = res else {
            return;
        };
        assert_eq!(cues.len(), 2);
        assert_eq!(
            cues.first(),
            Some(&CaptionCue {
                start_ms: 1250,
                end_ms: 3500,
                text: "Hello world from line two".to_owned(),
            })
        );
        assert_eq!(
            cues.get(1),
            Some(&CaptionCue {
                start_ms: 4000,
                end_ms: 6100,
                text: "Second cue".to_owned(),
            })
        );
    }

    #[test]
    fn parse_srt_skips_malformed_and_reversed_timestamps() {
        let srt = "1\n00:00:10,000 --> 00:00:05,000\nReversed\n\n2\nnot a timestamp\nGarbage\n\n3\n00:00:02,000 --> 00:00:03,000\nGood cue\n";
        let res = parse_srt(srt);
        assert!(res.is_ok(), "unexpected parse error: {:?}", res.err());
        let Ok(cues) = res else {
            return;
        };
        assert_eq!(cues.len(), 1);
        assert_eq!(cues.first().map(|c| c.text.as_str()), Some("Good cue"));
    }

    #[test]
    fn parse_vtt_strips_header_notes_settings_and_tags() {
        let vtt = "WEBVTT - Example\n\nNOTE this is a comment\nignore me\n\nSTYLE\n::cue { color: yellow; }\n\ncue-1\n00:01.500 --> 00:03.250 align:start position:10%\n<v Speaker><00:02.000>Hi <b>there</b></v>\n";
        let res = parse_vtt(vtt);
        assert!(res.is_ok(), "unexpected parse error: {:?}", res.err());
        let Ok(cues) = res else {
            return;
        };
        assert_eq!(cues.len(), 1);
        assert_eq!(
            cues.first(),
            Some(&CaptionCue {
                start_ms: 1500,
                end_ms: 3250,
                text: "Hi there".to_owned(),
            })
        );
    }

    #[test]
    fn parse_bytes_handles_invalid_utf8_without_panicking() {
        let mut raw = b"WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nHello ".to_vec();
        raw.extend_from_slice(&[0xff, 0xfe]);
        raw.extend_from_slice(b" world\n");
        let res = parse_vtt_bytes(&raw);
        assert!(res.is_ok(), "unexpected parse error: {:?}", res.err());
        let Ok(cues) = res else {
            return;
        };
        assert_eq!(cues.len(), 1);
    }

    #[test]
    fn parse_rejects_oversized_line() {
        let huge = "a".repeat(MAX_LINE_BYTES + 1);
        assert_eq!(parse_srt(&huge), Err(VideoSplitError::LineTooLong));
        assert_eq!(parse_vtt(&huge), Err(VideoSplitError::LineTooLong));
    }

    #[test]
    fn reconcile_exact_match_has_zero_discrepancies() {
        let audio = vec![TranscriptSegment {
            start_ms: 0,
            end_ms: 2000,
            text: "Hello, world!".to_owned(),
        }];
        let captions = vec![CaptionCue {
            start_ms: 100,
            end_ms: 1900,
            text: "hello world".to_owned(),
        }];
        let report = reconcile_audio_and_captions(&audio, &captions);
        assert_eq!(report.matched_count, 1);
        assert!(report.discrepancies.is_empty());
        assert!(report.video_lookup_windows.is_empty());
        assert_eq!(report.authority, Authority::AudioOverridesCaption);
    }

    #[test]
    fn reconcile_audio_beats_caption_and_flags_video_window() {
        let audio = vec![TranscriptSegment {
            start_ms: 1000,
            end_ms: 4000,
            text: "Turn left at the red gate".to_owned(),
        }];
        let captions = vec![CaptionCue {
            start_ms: 1200,
            end_ms: 3800,
            text: "Turn right at the blue gate".to_owned(),
        }];
        let report = reconcile_audio_and_captions(&audio, &captions);
        assert_eq!(report.matched_count, 0);
        assert_eq!(report.discrepancies.len(), 1);
        assert_eq!(report.video_lookup_windows.len(), 1);
        let maybe_disc = report.discrepancies.first();
        assert!(maybe_disc.is_some(), "expected discrepancy");
        let Some(disc) = maybe_disc else {
            return;
        };
        assert_eq!(disc.authority, Authority::AudioOverridesCaption);
        assert!(disc.inspect_video_frames);
        assert!(disc.note.contains("Audio overrides caption"));
        assert!(report.summary_note.contains("Audio beats captions"));
    }

    #[test]
    fn reconcile_detects_speech_missing_from_captions_and_unmatched_captions() {
        let audio = vec![TranscriptSegment {
            start_ms: 0,
            end_ms: 1500,
            text: "Whispered clue".to_owned(),
        }];
        let captions = vec![CaptionCue {
            start_ms: 5000,
            end_ms: 6000,
            text: "Phantom caption".to_owned(),
        }];
        let report = reconcile_audio_and_captions(&audio, &captions);
        assert_eq!(report.discrepancies.len(), 2);
        assert_eq!(report.video_lookup_windows.len(), 2);
        assert!(report
            .discrepancies
            .iter()
            .all(|d| d.authority == Authority::AudioOverridesCaption));
    }

    #[test]
    fn route_short_clip_when_novie_free_goes_direct() {
        let decision = route_video_watch(&WatchRequest {
            duration_secs: 180,
            video_count: 1,
            availability: NovieAvailability::Free,
            owner_sent: true,
        });
        assert!(decision.watch_always_happens);
        assert!(decision.is_short_single_clip);
        assert_eq!(
            decision.target,
            WatchTarget::NovieDirect {
                novie_reading_optional: true,
                interrupt_novie: false,
            }
        );
    }

    #[test]
    fn route_long_clip_or_batch_when_free_goes_to_watcher() {
        let long = route_video_watch(&WatchRequest {
            duration_secs: 181,
            video_count: 1,
            availability: NovieAvailability::Free,
            owner_sent: true,
        });
        assert!(long.watch_always_happens);
        assert!(!long.is_short_single_clip);
        assert_eq!(
            long.target,
            WatchTarget::SpecializedWatcher {
                may_reply_to_owner: false,
                report_recipient: REPORT_RECIPIENT_NOVIE_ONLY,
                novie_reading_optional: true,
                interrupt_novie: false,
            }
        );

        let batch = route_video_watch(&WatchRequest {
            duration_secs: 30,
            video_count: 2,
            availability: NovieAvailability::Free,
            owner_sent: true,
        });
        assert!(!batch.is_short_single_clip);
        assert_eq!(
            batch.target,
            WatchTarget::SpecializedWatcher {
                may_reply_to_owner: false,
                report_recipient: REPORT_RECIPIENT_NOVIE_ONLY,
                novie_reading_optional: true,
                interrupt_novie: false,
            }
        );
    }

    #[test]
    fn route_short_clip_when_busy_delegates_without_owner_reply() {
        let decision = route_video_watch(&WatchRequest {
            duration_secs: 45,
            video_count: 1,
            availability: NovieAvailability::Busy,
            owner_sent: true,
        });
        assert!(decision.watch_always_happens);
        assert_eq!(
            decision.target,
            WatchTarget::SpecializedWatcher {
                may_reply_to_owner: false,
                report_recipient: REPORT_RECIPIENT_NOVIE_ONLY,
                novie_reading_optional: true,
                interrupt_novie: false,
            }
        );
    }

    #[test]
    fn route_private_time_delegates_without_interrupting_novie() {
        let decision = route_video_watch(&WatchRequest {
            duration_secs: 30,
            video_count: 1,
            availability: NovieAvailability::PrivateTime,
            owner_sent: true,
        });
        assert!(decision.watch_always_happens);
        assert_eq!(
            decision.target,
            WatchTarget::SpecializedWatcher {
                may_reply_to_owner: false,
                report_recipient: REPORT_RECIPIENT_NOVIE_ONLY,
                novie_reading_optional: true,
                interrupt_novie: false,
            }
        );
    }

    #[test]
    fn watcher_can_never_reply_to_owner_in_any_case() {
        for availability in [
            NovieAvailability::Free,
            NovieAvailability::Busy,
            NovieAvailability::PrivateTime,
        ] {
            for duration_secs in [0, 30, 180, 181, 3600] {
                for video_count in [0, 1, 2, 10] {
                    let d = route_video_watch(&WatchRequest {
                        duration_secs,
                        video_count,
                        availability,
                        owner_sent: true,
                    });
                    assert!(d.watch_always_happens);
                    match d.target {
                        WatchTarget::NovieDirect {
                            novie_reading_optional,
                            interrupt_novie,
                        } => {
                            assert!(novie_reading_optional);
                            assert!(!interrupt_novie);
                        }
                        WatchTarget::SpecializedWatcher {
                            may_reply_to_owner,
                            report_recipient,
                            novie_reading_optional,
                            interrupt_novie,
                        } => {
                            assert!(!may_reply_to_owner);
                            assert_eq!(report_recipient, REPORT_RECIPIENT_NOVIE_ONLY);
                            assert!(novie_reading_optional);
                            assert!(!interrupt_novie);
                        }
                    }
                }
            }
        }
    }
}
