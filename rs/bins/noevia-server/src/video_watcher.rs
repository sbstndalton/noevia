//! RAM-only streaming video watcher primitives, time-aligned audio/caption/scene-change
//! timeline, integer reading-speed benchmark telemetry, and fail-closed Axum handler layer
//! (Goal Item 75 Slices 1–2 & Item 47d).
//!
//! Strictly OFF by default (`NOEVIA_VIDEO_WATCHER` unset or empty) and NOT wired to any live
//! route. Pure in-memory code: zero downloads, zero `std::fs`, zero temp files, zero network
//! calls, zero live Novie edits.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use axum::routing::any;
use axum::Router;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use server_auth::{Credential, Identity, Role};
use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::net::Ipv4Addr;
use std::sync::Arc;
use url::{Host, Url};

/// Environment switch enabling the video watcher (unset or empty = OFF).
pub const VIDEO_WATCHER_ENV: &str = "NOEVIA_VIDEO_WATCHER";

/// Default and hard-ceiling RAM budgets (zero disk writes permitted).
pub const DEFAULT_MAX_RAM_BYTES: u64 = 64 * 1024 * 1024;
pub const HARD_MAX_RAM_BYTES: u64 = 256 * 1024 * 1024;

/// Hard bounds preventing unbounded allocations or arithmetic abuse.
pub const MAX_FALLBACK_URLS: usize = 4;
pub const MAX_URL_BYTES: usize = 1024;
pub const MAX_AUDIO_SEGMENTS: usize = 2048;
pub const MAX_CAPTION_SEGMENTS: usize = 2048;
pub const MAX_SCENE_FRAMES: usize = 512;
pub const MAX_SEGMENT_TEXT_BYTES: usize = 1024;
pub const MAX_VISUAL_NOTE_BYTES: usize = 512;
pub const MAX_VIDEO_REQUEST_BYTES: usize = 64 * 1024;

/// Security headers stamped on EVERY video watcher handler response.
pub const VIDEO_WATCHER_CACHE_CONTROL: &str = "no-store";
pub const VIDEO_WATCHER_X_CONTENT_TYPE_OPTIONS: &str = "nosniff";
pub const VIDEO_WATCHER_X_FRAME_OPTIONS: &str = "DENY";
pub const VIDEO_WATCHER_CSP: &str = "default-src 'none'; frame-ancestors 'none'";
pub const VIDEO_WATCHER_REFERRER_POLICY: &str = "no-referrer";

/// Thresholds in basis points (10_000 = 100%).
pub const BPS_SCALE: u32 = 10_000;
pub const VISUAL_MISMATCH_THRESHOLD_BPS: u32 = 4_000;
pub const HIGH_SCENE_CHANGE_THRESHOLD_BPS: u32 = 6_500;
pub const SCENE_MATCH_PAD_MS: u64 = 1_500;

/// Feature flag configuration (strictly OFF by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoWatcherConfig {
    pub enabled: bool,
}

impl VideoWatcherConfig {
    /// Parse `NOEVIA_VIDEO_WATCHER` via a lookup closure.
    /// Unset or `""` -> OFF (`enabled: false`); `"1"` -> ON; anything else -> fail closed.
    pub fn from_lookup<F>(get: &F) -> Result<Self, VideoWatcherError>
    where
        F: Fn(&str) -> Option<String>,
    {
        match get(VIDEO_WATCHER_ENV) {
            None => Ok(Self { enabled: false }),
            Some(val) if val.is_empty() => Ok(Self { enabled: false }),
            Some(val) if val == "1" => Ok(Self { enabled: true }),
            Some(_) => Err(VideoWatcherError::InvalidConfig),
        }
    }

    pub fn from_env() -> Result<Self, VideoWatcherError> {
        match std::env::var_os(VIDEO_WATCHER_ENV) {
            None => Ok(Self { enabled: false }),
            Some(os_val) => {
                let s = os_val
                    .to_str()
                    .ok_or(VideoWatcherError::InvalidConfig)?;
                Self::from_lookup(&|_| Some(s.to_owned()))
            }
        }
    }
}

/// Structured fail-closed error returned by video watcher validation and timeline alignment.
/// Never echoes raw stream URLs, environment values, or media text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoWatcherError {
    InvalidConfig,
    Disabled,
    RamOnlyViolation,
    InvalidRamBudget,
    RamBudgetExceeded,
    InvalidUrl,
    UnsafeUrlTarget,
    DuplicateFallbackUrl,
    TooManyFallbackUrls,
    InvalidSegment,
    TooManySegments,
    InvalidText,
    ArithmeticOverflow,
    InvalidMetricsInput,
}

impl VideoWatcherError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::Disabled => "disabled",
            Self::RamOnlyViolation => "ram_only_violation",
            Self::InvalidRamBudget => "invalid_ram_budget",
            Self::RamBudgetExceeded => "ram_budget_exceeded",
            Self::InvalidUrl => "invalid_url",
            Self::UnsafeUrlTarget => "unsafe_url_target",
            Self::DuplicateFallbackUrl => "duplicate_fallback_url",
            Self::TooManyFallbackUrls => "too_many_fallback_urls",
            Self::InvalidSegment => "invalid_segment",
            Self::TooManySegments => "too_many_segments",
            Self::InvalidText => "invalid_text",
            Self::ArithmeticOverflow => "arithmetic_overflow",
            Self::InvalidMetricsInput => "invalid_metrics_input",
        }
    }
}

impl fmt::Display for VideoWatcherError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for VideoWatcherError {}

/// Hard RAM-only budget configuration. Disk writes are forbidden at the type and validation layer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RamOnlyBudget {
    pub disk_writes_allowed: bool,
    pub ram_only: bool,
    pub max_ram_bytes: u64,
}

impl Default for RamOnlyBudget {
    fn default() -> Self {
        Self {
            disk_writes_allowed: false,
            ram_only: true,
            max_ram_bytes: DEFAULT_MAX_RAM_BYTES,
        }
    }
}

impl RamOnlyBudget {
    pub fn try_new(max_ram_bytes: u64) -> Result<Self, VideoWatcherError> {
        let budget = Self {
            disk_writes_allowed: false,
            ram_only: true,
            max_ram_bytes,
        };
        budget.validate()?;
        Ok(budget)
    }

    pub fn validate(&self) -> Result<(), VideoWatcherError> {
        if self.disk_writes_allowed || !self.ram_only {
            return Err(VideoWatcherError::RamOnlyViolation);
        }
        if self.max_ram_bytes == 0 || self.max_ram_bytes > HARD_MAX_RAM_BYTES {
            return Err(VideoWatcherError::InvalidRamBudget);
        }
        Ok(())
    }
}

fn is_forbidden_char(ch: char, allow_basic_ws: bool) -> bool {
    let code = ch as u32;
    if code < 0x20 {
        return !(allow_basic_ws && matches!(ch, '\n' | '\r' | '\t'));
    }
    if code == 0x7F || (0x80..=0x9F).contains(&code) {
        return true;
    }
    matches!(
        code,
        0x00A0
            | 0x00AD
            | 0x034F
            | 0x061C
            | 0x1680
            | 0x180E
            | 0x2000..=0x200F
            | 0x2028..=0x202F
            | 0x205F..=0x2069
            | 0x3000
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFF01..=0xFF5E
            | 0xFFA0
            | 0xE0000..=0xE007F
            | 0xE0100..=0xE01EF
    )
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_once(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            if let (Some(&h), Some(&l)) = (bytes.get(i + 1), bytes.get(i + 2)) {
                if let (Some(hi), Some(lo)) = (hex_val(h), hex_val(l)) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(b);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_decode_lower_fixed_point(input: &str) -> Result<String, VideoWatcherError> {
    let mut current = input.to_owned();
    for _ in 0..8 {
        let next = percent_decode_once(&current);
        if next == current {
            return Ok(next.to_ascii_lowercase());
        }
        current = next;
    }
    Err(VideoWatcherError::UnsafeUrlTarget)
}

fn is_non_public_ipv4(ip: Ipv4Addr) -> bool {
    let [first, second, third, _] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || first == 0 // 0.0.0.0/8
        || (first == 100 && (64..=127).contains(&second)) // CGNAT /10 (RFC 6598)
        || (first == 192 && second == 0 && third == 0) // IETF Protocol Assignments
        || (first == 192 && second == 0 && third == 2) // TEST-NET-1
        || (first == 192 && second == 88 && third == 99) // Deprecated 6to4 relay
        || (first == 198 && (second == 18 || second == 19)) // Benchmarking
        || (first == 198 && second == 51 && third == 100) // TEST-NET-2
        || (first == 203 && second == 0 && third == 113) // TEST-NET-3
        || first >= 240 // Reserved 240.0.0.0/4
}

fn has_private_or_diary_marker(lower: &str) -> bool {
    const MARKERS: &[&str] = &[
        "diary",
        "diaryro",
        "notes-to-check",
        "notes_to_check",
        "opencloud",
        "novie-home",
        "novie_home",
    ];
    MARKERS.iter().any(|m| lower.contains(m))
}

fn is_forbidden_domain(domain: &str) -> bool {
    let lower = domain.to_ascii_lowercase();
    if lower.is_empty()
        || lower.len() > 253
        || !lower.contains('.')
        || lower.ends_with('.')
        || lower.starts_with('.')
        || lower.contains("..")
    {
        return true;
    }
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".localdomain")
        || lower.ends_with(".internal")
        || lower.ends_with(".lan")
        || lower.ends_with(".home")
        || lower.ends_with(".home.arpa")
        || lower.ends_with(".corp")
        || lower.ends_with(".intranet")
        || lower.ends_with(".private")
        || lower.ends_with(".ts.net")
        || lower.ends_with(".tailscale.net")
    {
        return true;
    }
    if has_private_or_diary_marker(&lower) {
        return true;
    }
    // Validate DNS labels, block punycode IDNs (`xn--`), and block numeric/hex obfuscated IPs.
    let mut last_label = "";
    for label in lower.split('.') {
        if label.is_empty() || label.len() > 63 || label.starts_with("xn--") {
            return true;
        }
        let bytes = label.as_bytes();
        let Some(&first) = bytes.first() else {
            return true;
        };
        let Some(&last) = bytes.last() else {
            return true;
        };
        if !(first.is_ascii_lowercase() || first.is_ascii_digit())
            || !(last.is_ascii_lowercase() || last.is_ascii_digit())
            || !bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        {
            return true;
        }
        last_label = label;
    }
    // Any TLD that is all-digits or hex-prefixed (`0x...`) indicates an obfuscated IP literal.
    if last_label.bytes().all(|b| b.is_ascii_digit()) || last_label.starts_with("0x") {
        return true;
    }
    false
}

/// Validated, canonical HTTPS-only stream URL safe for RAM-only video reading.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct SafeVideoStreamUrl(String);

impl SafeVideoStreamUrl {
    pub fn try_new(raw: &str) -> Result<Self, VideoWatcherError> {
        if raw.is_empty() || raw.len() > MAX_URL_BYTES {
            return Err(VideoWatcherError::InvalidUrl);
        }
        if raw
            .chars()
            .any(|ch| is_forbidden_char(ch, false) || ch.is_whitespace() || ch == '\\')
        {
            return Err(VideoWatcherError::InvalidUrl);
        }
        // Require explicit `https://` prefix (case-insensitive) and forbid any raw `@` in authority.
        let Some(scheme_head) = raw.get(..8) else {
            return Err(VideoWatcherError::UnsafeUrlTarget);
        };
        if !scheme_head.eq_ignore_ascii_case("https://") {
            return Err(VideoWatcherError::UnsafeUrlTarget);
        }
        if let Some(after_scheme) = raw.get(8..) {
            let auth_end = after_scheme
                .find(['/', '?', '#'])
                .unwrap_or(after_scheme.len());
            if after_scheme
                .get(..auth_end)
                .is_some_and(|a| a.contains('@'))
            {
                return Err(VideoWatcherError::UnsafeUrlTarget);
            }
        }
        // Inspect fixed-point percent-decoded raw URL BEFORE `Url::parse` collapses encoded dot segments.
        let raw_decoded = percent_decode_lower_fixed_point(raw)?;
        if raw_decoded
            .chars()
            .any(|ch| is_forbidden_char(ch, false) || ch == '\\')
            || raw.contains("..")
            || raw_decoded.contains("..")
            || has_private_or_diary_marker(&raw_decoded)
        {
            return Err(VideoWatcherError::UnsafeUrlTarget);
        }

        let parsed = Url::parse(raw).map_err(|_| VideoWatcherError::InvalidUrl)?;
        if parsed.scheme() != "https" {
            return Err(VideoWatcherError::UnsafeUrlTarget);
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(VideoWatcherError::UnsafeUrlTarget);
        }
        if parsed.port() == Some(0) {
            return Err(VideoWatcherError::InvalidUrl);
        }
        match parsed.host() {
            Some(Host::Ipv6(_)) => return Err(VideoWatcherError::UnsafeUrlTarget),
            Some(Host::Ipv4(ip)) => {
                if is_non_public_ipv4(ip) {
                    return Err(VideoWatcherError::UnsafeUrlTarget);
                }
            }
            Some(Host::Domain(dom)) => {
                if is_forbidden_domain(dom) {
                    return Err(VideoWatcherError::UnsafeUrlTarget);
                }
            }
            None => return Err(VideoWatcherError::InvalidUrl),
        }

        let decoded_path = percent_decode_lower_fixed_point(parsed.path())?;
        let decoded_query = match parsed.query() {
            Some(q) => percent_decode_lower_fixed_point(q)?,
            None => String::new(),
        };
        let decoded_fragment = match parsed.fragment() {
            Some(f) => percent_decode_lower_fixed_point(f)?,
            None => String::new(),
        };
        if decoded_path.split('/').any(|seg| seg == "..")
            || decoded_query.contains("..")
            || decoded_fragment.contains("..")
            || has_private_or_diary_marker(&decoded_path)
            || has_private_or_diary_marker(&decoded_query)
            || has_private_or_diary_marker(&decoded_fragment)
        {
            return Err(VideoWatcherError::UnsafeUrlTarget);
        }

        Ok(Self(parsed.as_str().to_owned()))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

/// Bounded fallback chain of distinct validated HTTPS stream URLs (max 4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FallbackUrlChain(Vec<SafeVideoStreamUrl>);

impl FallbackUrlChain {
    pub fn try_new(urls: Vec<SafeVideoStreamUrl>) -> Result<Self, VideoWatcherError> {
        if urls.is_empty() {
            return Err(VideoWatcherError::InvalidUrl);
        }
        if urls.len() > MAX_FALLBACK_URLS {
            return Err(VideoWatcherError::TooManyFallbackUrls);
        }
        let mut seen = HashSet::with_capacity(urls.len());
        for u in &urls {
            let key = u
                .as_str()
                .split_once('#')
                .map_or(u.as_str(), |(base, _)| base);
            if !seen.insert(key.to_owned()) {
                return Err(VideoWatcherError::DuplicateFallbackUrl);
            }
        }
        Ok(Self(urls))
    }

    pub fn primary(&self) -> Option<&SafeVideoStreamUrl> {
        self.0.first()
    }

    pub fn urls(&self) -> &[SafeVideoStreamUrl] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Timestamped audio transcript segment (primary signal in video watcher alignment).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudioSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub confidence_bps: u16,
}

/// Timestamped caption/subtitle segment compared against the primary audio segment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptionSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Timestamped keyframe metadata held strictly in RAM; never written to disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SceneChangeFrame {
    pub timestamp_ms: u64,
    pub change_score_bps: u32,
    pub ram_frame_bytes: u64,
    pub visual_note: String,
}

/// One aligned window combining primary audio, overlapping captions, and conditional frames.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlignedTimelineEntry {
    pub start_ms: u64,
    pub end_ms: u64,
    pub audio_text: String,
    pub audio_confidence_bps: u16,
    pub caption_text: Option<String>,
    pub discrepancy_bps: u32,
    pub audio_caption_mismatch: bool,
    pub needs_visual_inspection: bool,
    pub attached_frames: Vec<SceneChangeFrame>,
}

/// Deterministic integer reading-speed benchmark telemetry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoReadMetrics {
    pub stream_duration_ms: u64,
    pub elapsed_read_ms: u64,
    pub speedup_milli_x: u64,
    pub peak_ram_bytes: u64,
    pub frames_inspected_count: usize,
    pub disk_bytes_written: u64,
}

/// Output of [`align_video_timeline`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoTimelineReport {
    pub ram_only: bool,
    pub disk_writes_allowed: bool,
    pub audio_is_primary: bool,
    pub entries: Vec<AlignedTimelineEntry>,
    pub metrics: VideoReadMetrics,
}

fn validate_text(text: &str, max_bytes: usize) -> Result<(), VideoWatcherError> {
    if text.len() > max_bytes {
        return Err(VideoWatcherError::InvalidText);
    }
    if text.chars().any(|ch| is_forbidden_char(ch, true)) {
        return Err(VideoWatcherError::InvalidText);
    }
    Ok(())
}

fn tokenize_words(text: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let mut buf = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                buf.push(lc);
            }
        } else if !buf.is_empty() {
            set.insert(std::mem::take(&mut buf));
        }
    }
    if !buf.is_empty() {
        set.insert(buf);
    }
    set
}

fn token_discrepancy_bps(audio_text: &str, caption_text: &str) -> Result<u32, VideoWatcherError> {
    let a = tokenize_words(audio_text);
    let b = tokenize_words(caption_text);
    if a.is_empty() && b.is_empty() {
        return Ok(0);
    }
    let inter = u64::try_from(a.intersection(&b).count())
        .map_err(|_| VideoWatcherError::ArithmeticOverflow)?;
    let union = u64::try_from(a.union(&b).count())
        .map_err(|_| VideoWatcherError::ArithmeticOverflow)?;
    if union == 0 {
        return Ok(0);
    }
    let similarity = inter
        .checked_mul(u64::from(BPS_SCALE))
        .ok_or(VideoWatcherError::ArithmeticOverflow)?
        / union;
    let sim_bps = u32::try_from(similarity).unwrap_or(BPS_SCALE);
    Ok(BPS_SCALE.saturating_sub(sim_bps))
}

/// Align timestamped audio (primary), captions, and RAM-only scene-change frames.
///
/// Enforces:
/// - `NOEVIA_VIDEO_WATCHER` must be enabled (`Disabled` otherwise).
/// - `RamOnlyBudget` must have `disk_writes_allowed == false`, `ram_only == true`, and
///   `peak_ram_bytes <= budget.max_ram_bytes`.
/// - Scene-change frames are attached ONLY when audio-vs-caption discrepancy or high visual
///   scene-change score triggers `needs_visual_inspection: true`.
/// - `disk_bytes_written` is always `0`.
pub fn align_video_timeline(
    config: VideoWatcherConfig,
    budget: &RamOnlyBudget,
    audio_segments: &[AudioSegment],
    caption_segments: &[CaptionSegment],
    scene_frames: &[SceneChangeFrame],
    elapsed_read_ms: u64,
) -> Result<VideoTimelineReport, VideoWatcherError> {
    if !config.enabled {
        return Err(VideoWatcherError::Disabled);
    }
    budget.validate()?;
    if elapsed_read_ms == 0 {
        return Err(VideoWatcherError::InvalidMetricsInput);
    }
    if audio_segments.len() > MAX_AUDIO_SEGMENTS
        || caption_segments.len() > MAX_CAPTION_SEGMENTS
        || scene_frames.len() > MAX_SCENE_FRAMES
    {
        return Err(VideoWatcherError::TooManySegments);
    }

    let mut peak_ram_bytes: u64 = 0;
    let mut stream_duration_ms: u64 = 0;

    for seg in audio_segments {
        if seg.start_ms >= seg.end_ms || u32::from(seg.confidence_bps) > BPS_SCALE {
            return Err(VideoWatcherError::InvalidSegment);
        }
        validate_text(&seg.text, MAX_SEGMENT_TEXT_BYTES)?;
        let text_len =
            u64::try_from(seg.text.len()).map_err(|_| VideoWatcherError::ArithmeticOverflow)?;
        peak_ram_bytes = peak_ram_bytes
            .checked_add(text_len)
            .ok_or(VideoWatcherError::ArithmeticOverflow)?;
        stream_duration_ms = stream_duration_ms.max(seg.end_ms);
    }

    for cap in caption_segments {
        if cap.start_ms >= cap.end_ms {
            return Err(VideoWatcherError::InvalidSegment);
        }
        validate_text(&cap.text, MAX_SEGMENT_TEXT_BYTES)?;
        let text_len =
            u64::try_from(cap.text.len()).map_err(|_| VideoWatcherError::ArithmeticOverflow)?;
        peak_ram_bytes = peak_ram_bytes
            .checked_add(text_len)
            .ok_or(VideoWatcherError::ArithmeticOverflow)?;
        stream_duration_ms = stream_duration_ms.max(cap.end_ms);
    }

    for frame in scene_frames {
        if frame.change_score_bps > BPS_SCALE {
            return Err(VideoWatcherError::InvalidSegment);
        }
        validate_text(&frame.visual_note, MAX_VISUAL_NOTE_BYTES)?;
        let note_len = u64::try_from(frame.visual_note.len())
            .map_err(|_| VideoWatcherError::ArithmeticOverflow)?;
        peak_ram_bytes = peak_ram_bytes
            .checked_add(frame.ram_frame_bytes)
            .and_then(|v| v.checked_add(note_len))
            .ok_or(VideoWatcherError::ArithmeticOverflow)?;
        stream_duration_ms = stream_duration_ms.max(frame.timestamp_ms);
    }

    if peak_ram_bytes > budget.max_ram_bytes {
        return Err(VideoWatcherError::RamBudgetExceeded);
    }

    // Sort indices deterministically without mutating caller slices.
    let mut audio_order: Vec<usize> = (0..audio_segments.len()).collect();
    audio_order.sort_by_key(|&i| {
        audio_segments
            .get(i)
            .map(|s| (s.start_ms, s.end_ms))
            .unwrap_or((u64::MAX, u64::MAX))
    });

    let mut caption_order: Vec<usize> = (0..caption_segments.len()).collect();
    caption_order.sort_by_key(|&i| {
        caption_segments
            .get(i)
            .map(|c| (c.start_ms, c.end_ms))
            .unwrap_or((u64::MAX, u64::MAX))
    });

    let mut frame_order: Vec<usize> = (0..scene_frames.len()).collect();
    frame_order.sort_by_key(|&i| {
        scene_frames
            .get(i)
            .map(|f| f.timestamp_ms)
            .unwrap_or(u64::MAX)
    });

    let mut entries = Vec::with_capacity(audio_order.len());
    let mut inspected_indices: HashSet<usize> = HashSet::new();

    for a_idx in audio_order {
        let Some(audio) = audio_segments.get(a_idx) else {
            continue;
        };

        let mut cap_pieces: Vec<&str> = Vec::new();
        let mut cap_joined_bytes: u64 = 0;
        for &c_idx in &caption_order {
            if let Some(cap) = caption_segments.get(c_idx) {
                if cap.start_ms < audio.end_ms && cap.end_ms > audio.start_ms {
                    let piece_len = u64::try_from(cap.text.len())
                        .map_err(|_| VideoWatcherError::ArithmeticOverflow)?;
                    let sep = if cap_pieces.is_empty() { 0u64 } else { 1u64 };
                    cap_joined_bytes = cap_joined_bytes
                        .checked_add(sep)
                        .and_then(|v| v.checked_add(piece_len))
                        .ok_or(VideoWatcherError::ArithmeticOverflow)?;
                    if peak_ram_bytes
                        .checked_add(cap_joined_bytes)
                        .is_none_or(|sum| sum > budget.max_ram_bytes)
                    {
                        return Err(VideoWatcherError::RamBudgetExceeded);
                    }
                    cap_pieces.push(cap.text.as_str());
                }
            }
        }
        // Charge materialized per-entry caption_text heap bytes against RamOnlyBudget before allocating.
        peak_ram_bytes = peak_ram_bytes
            .checked_add(cap_joined_bytes)
            .ok_or(VideoWatcherError::ArithmeticOverflow)?;
        if peak_ram_bytes > budget.max_ram_bytes {
            return Err(VideoWatcherError::RamBudgetExceeded);
        }
        let caption_text = (!cap_pieces.is_empty()).then(|| cap_pieces.join(" "));

        let (discrepancy_bps, audio_caption_mismatch) = match caption_text.as_deref() {
            Some(cap_str) => {
                let disc = token_discrepancy_bps(&audio.text, cap_str)?;
                (disc, disc >= VISUAL_MISMATCH_THRESHOLD_BPS)
            }
            None => (0, false),
        };

        let win_start = audio.start_ms.saturating_sub(SCENE_MATCH_PAD_MS);
        let win_end = audio.end_ms.saturating_add(SCENE_MATCH_PAD_MS);

        let mut nearby: Vec<(usize, &SceneChangeFrame)> = Vec::new();
        for &f_idx in &frame_order {
            if let Some(frame) = scene_frames.get(f_idx) {
                if frame.timestamp_ms >= win_start && frame.timestamp_ms <= win_end {
                    nearby.push((f_idx, frame));
                }
            }
        }

        let high_scene_change = nearby
            .iter()
            .any(|(_, f)| f.change_score_bps >= HIGH_SCENE_CHANGE_THRESHOLD_BPS);
        let needs_visual_inspection = audio_caption_mismatch || high_scene_change;

        let mut attached_frames = Vec::new();
        if needs_visual_inspection {
            for (f_idx, frame) in nearby {
                if audio_caption_mismatch || frame.change_score_bps >= HIGH_SCENE_CHANGE_THRESHOLD_BPS
                {
                    let cloned_note_bytes = u64::try_from(frame.visual_note.len())
                        .map_err(|_| VideoWatcherError::ArithmeticOverflow)?;
                    peak_ram_bytes = peak_ram_bytes
                        .checked_add(cloned_note_bytes)
                        .ok_or(VideoWatcherError::ArithmeticOverflow)?;
                    if peak_ram_bytes > budget.max_ram_bytes {
                        return Err(VideoWatcherError::RamBudgetExceeded);
                    }
                    inspected_indices.insert(f_idx);
                    attached_frames.push(frame.clone());
                }
            }
        }

        entries.push(AlignedTimelineEntry {
            start_ms: audio.start_ms,
            end_ms: audio.end_ms,
            audio_text: audio.text.clone(),
            audio_confidence_bps: audio.confidence_bps,
            caption_text,
            discrepancy_bps,
            audio_caption_mismatch,
            needs_visual_inspection,
            attached_frames,
        });
    }

    let speedup_milli_x = stream_duration_ms
        .checked_mul(1_000)
        .ok_or(VideoWatcherError::ArithmeticOverflow)?
        / elapsed_read_ms;

    Ok(VideoTimelineReport {
        ram_only: true,
        disk_writes_allowed: false,
        audio_is_primary: true,
        entries,
        metrics: VideoReadMetrics {
            stream_duration_ms,
            elapsed_read_ms,
            speedup_milli_x,
            peak_ram_bytes,
            frames_inspected_count: inspected_indices.len(),
            disk_bytes_written: 0,
        },
    })
}

/// Session authenticator and authorization hook for [`video_watcher_router`].
pub trait VideoWatcherAuth: Send + Sync {
    /// Extract verified identity from request headers (`401` if missing/invalid).
    fn authenticate(&self, headers: &HeaderMap) -> Result<Identity, StatusCode>;

    /// Fail-closed authorization predicate for authenticated browser sessions.
    /// Defaults to active Admin owner session only.
    fn is_authorized(&self, identity: &Identity) -> bool {
        !identity.user.disabled
            && identity.user.role == Role::Admin
            && identity.account_role == Role::Admin
    }
}

/// Shared state for [`video_watcher_router`] (NOT mounted to any live server route yet).
#[derive(Clone)]
pub struct VideoWatcherHttpState {
    pub config: VideoWatcherConfig,
    /// Exact canonical lowercase HTTPS origin permitted on `POST` requests.
    /// Empty or non-HTTPS fails closed (`403`).
    pub expected_origin: String,
    pub auth: Arc<dyn VideoWatcherAuth>,
}

/// Response body for `POST /validate-stream`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidateStreamResponse {
    pub ram_only: bool,
    pub disk_writes_allowed: bool,
    pub urls: Vec<String>,
}

#[derive(Serialize)]
struct VideoErrorBody<'a> {
    error: &'a str,
}

fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(VIDEO_WATCHER_CACHE_CONTROL),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static(VIDEO_WATCHER_X_CONTENT_TYPE_OPTIONS),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static(VIDEO_WATCHER_X_FRAME_OPTIONS),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(VIDEO_WATCHER_CSP),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static(VIDEO_WATCHER_REFERRER_POLICY),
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
    let body_bytes = serde_json::to_vec(&VideoErrorBody { error: code })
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

fn authenticate_and_check_csrf(
    state: &VideoWatcherHttpState,
    headers: &HeaderMap,
) -> Result<Identity, Box<Response<Body>>> {
    if headers.contains_key(header::AUTHORIZATION) {
        return Err(Box::new(error_response(
            StatusCode::FORBIDDEN,
            "bearer_forbidden",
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
    let raw_body = match axum::body::to_bytes(req.into_body(), MAX_VIDEO_REQUEST_BYTES).await {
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

struct ValidateStreamRequest {
    urls: Vec<String>,
}

impl<'de> Deserialize<'de> for ValidateStreamRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &["urls"];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = ValidateStreamRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object containing urls")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut urls: Option<Vec<String>> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "urls" => {
                            if urls.is_some() {
                                return Err(de::Error::duplicate_field("urls"));
                            }
                            urls = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }
                Ok(ValidateStreamRequest {
                    urls: urls.ok_or_else(|| de::Error::missing_field("urls"))?,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

struct AlignTimelineRequest {
    budget: RamOnlyBudget,
    audio_segments: Vec<AudioSegment>,
    caption_segments: Vec<CaptionSegment>,
    scene_frames: Vec<SceneChangeFrame>,
    elapsed_read_ms: u64,
}

impl<'de> Deserialize<'de> for AlignTimelineRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "budget",
            "audioSegments",
            "captionSegments",
            "sceneFrames",
            "elapsedReadMs",
        ];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = AlignTimelineRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object describing a video timeline alignment request")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut budget: Option<RamOnlyBudget> = None;
                let mut audio_segments: Option<Vec<AudioSegment>> = None;
                let mut caption_segments: Option<Vec<CaptionSegment>> = None;
                let mut scene_frames: Option<Vec<SceneChangeFrame>> = None;
                let mut elapsed_read_ms: Option<u64> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "budget" => {
                            if budget.is_some() {
                                return Err(de::Error::duplicate_field("budget"));
                            }
                            budget = Some(map.next_value()?);
                        }
                        "audioSegments" => {
                            if audio_segments.is_some() {
                                return Err(de::Error::duplicate_field("audioSegments"));
                            }
                            audio_segments = Some(map.next_value()?);
                        }
                        "captionSegments" => {
                            if caption_segments.is_some() {
                                return Err(de::Error::duplicate_field("captionSegments"));
                            }
                            caption_segments = Some(map.next_value()?);
                        }
                        "sceneFrames" => {
                            if scene_frames.is_some() {
                                return Err(de::Error::duplicate_field("sceneFrames"));
                            }
                            scene_frames = Some(map.next_value()?);
                        }
                        "elapsedReadMs" => {
                            if elapsed_read_ms.is_some() {
                                return Err(de::Error::duplicate_field("elapsedReadMs"));
                            }
                            elapsed_read_ms = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(AlignTimelineRequest {
                    budget: budget.ok_or_else(|| de::Error::missing_field("budget"))?,
                    audio_segments: audio_segments
                        .ok_or_else(|| de::Error::missing_field("audioSegments"))?,
                    caption_segments: caption_segments
                        .ok_or_else(|| de::Error::missing_field("captionSegments"))?,
                    scene_frames: scene_frames
                        .ok_or_else(|| de::Error::missing_field("sceneFrames"))?,
                    elapsed_read_ms: elapsed_read_ms
                        .ok_or_else(|| de::Error::missing_field("elapsedReadMs"))?,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

/// `POST /validate-stream`: validates a [`FallbackUrlChain`] (`1..=4` distinct HTTPS URLs).
/// Strictly OFF by default (`404` + all 5 security headers before touching method/auth/body).
/// Returns redacted static reason codes only (`422`), never echoing rejected URLs.
pub async fn serve_video_validate_stream(
    State(state): State<VideoWatcherHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::POST {
        return method_not_allowed("POST");
    }
    if let Err(res) = authenticate_and_check_csrf(&state, req.headers()) {
        return *res;
    }
    let parsed: ValidateStreamRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };
    if parsed.urls.len() > MAX_FALLBACK_URLS {
        return error_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            VideoWatcherError::TooManyFallbackUrls.code(),
        );
    }
    let mut safe_urls = Vec::with_capacity(parsed.urls.len());
    for raw in &parsed.urls {
        match SafeVideoStreamUrl::try_new(raw) {
            Ok(u) => safe_urls.push(u),
            Err(err) => return error_response(StatusCode::UNPROCESSABLE_ENTITY, err.code()),
        }
    }
    match FallbackUrlChain::try_new(safe_urls) {
        Ok(chain) => json_response(
            StatusCode::OK,
            &ValidateStreamResponse {
                ram_only: true,
                disk_writes_allowed: false,
                urls: chain.urls().iter().map(|u| u.as_str().to_owned()).collect(),
            },
        ),
        Err(err) => error_response(StatusCode::UNPROCESSABLE_ENTITY, err.code()),
    }
}

/// `POST /align-timeline`: validates [`RamOnlyBudget`] and aligns audio (primary), captions,
/// and conditional RAM-only scene-change frames.
/// Strictly OFF by default (`404` + all 5 security headers before touching method/auth/body).
/// Returns redacted static reason codes only (`422`) on invariant/budget violations.
pub async fn serve_video_align_timeline(
    State(state): State<VideoWatcherHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::POST {
        return method_not_allowed("POST");
    }
    if let Err(res) = authenticate_and_check_csrf(&state, req.headers()) {
        return *res;
    }
    let parsed: AlignTimelineRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };
    match align_video_timeline(
        state.config,
        &parsed.budget,
        &parsed.audio_segments,
        &parsed.caption_segments,
        &parsed.scene_frames,
        parsed.elapsed_read_ms,
    ) {
        Ok(report) => json_response(StatusCode::OK, &report),
        Err(err @ VideoWatcherError::Disabled) => {
            error_response(StatusCode::NOT_FOUND, err.code())
        }
        Err(err) => error_response(StatusCode::UNPROCESSABLE_ENTITY, err.code()),
    }
}

async fn serve_video_not_found() -> Response<Body> {
    error_response(StatusCode::NOT_FOUND, "not_found")
}

/// Build the fail-closed video watcher Axum [`Router`] (NOT wired to any live server route yet).
pub fn video_watcher_router(state: VideoWatcherHttpState) -> Router {
    Router::new()
        .route("/validate-stream", any(serve_video_validate_stream))
        .route("/align-timeline", any(serve_video_align_timeline))
        .fallback(serve_video_not_found)
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_cfg() -> VideoWatcherConfig {
        VideoWatcherConfig { enabled: true }
    }

    #[test]
    fn config_strictly_off_by_default_and_fails_closed() {
        assert!(!VideoWatcherConfig::default().enabled);
        assert_eq!(
            VideoWatcherConfig::from_lookup(&|_| None),
            Ok(VideoWatcherConfig { enabled: false })
        );
        assert_eq!(
            VideoWatcherConfig::from_lookup(&|_| Some(String::new())),
            Ok(VideoWatcherConfig { enabled: false })
        );
        assert_eq!(
            VideoWatcherConfig::from_lookup(&|_| Some("1".to_owned())),
            Ok(VideoWatcherConfig { enabled: true })
        );
        for bad in ["0", "true", "yes", " 1", "1 "] {
            assert_eq!(
                VideoWatcherConfig::from_lookup(&|_| Some(bad.to_owned())),
                Err(VideoWatcherError::InvalidConfig)
            );
        }
    }

    #[test]
    fn ram_only_budget_enforces_zero_disk_and_bounds() {
        let def = RamOnlyBudget::default();
        assert!(!def.disk_writes_allowed);
        assert!(def.ram_only);
        assert_eq!(def.max_ram_bytes, DEFAULT_MAX_RAM_BYTES);
        assert_eq!(def.validate(), Ok(()));

        assert_eq!(
            RamOnlyBudget::try_new(0),
            Err(VideoWatcherError::InvalidRamBudget)
        );
        assert_eq!(
            RamOnlyBudget::try_new(HARD_MAX_RAM_BYTES + 1),
            Err(VideoWatcherError::InvalidRamBudget)
        );
        assert_eq!(
            RamOnlyBudget {
                disk_writes_allowed: true,
                ram_only: true,
                max_ram_bytes: DEFAULT_MAX_RAM_BYTES,
            }
            .validate(),
            Err(VideoWatcherError::RamOnlyViolation)
        );
        assert_eq!(
            RamOnlyBudget {
                disk_writes_allowed: false,
                ram_only: false,
                max_ram_bytes: DEFAULT_MAX_RAM_BYTES,
            }
            .validate(),
            Err(VideoWatcherError::RamOnlyViolation)
        );
    }

    #[test]
    fn safe_video_url_and_fallback_chain_enforce_https_and_block_ssrf_and_private() {
        let u1 = SafeVideoStreamUrl::try_new("https://media.example.org/watch/v1");
        let u2 = SafeVideoStreamUrl::try_new("https://cdn.example.org/stream/v1.m3u8");
        assert!(u1.is_ok());
        assert!(u2.is_ok());

        for bad in [
            "",
            "http://media.example.org/watch/v1",
            "file:///etc/passwd",
            "data:text/html,<script>alert(1)</script>",
            "javascript:alert(1)",
            "https://user:pass@media.example.org/v1",
            "HTTPS://@media.example.org/v1",
            "https:@media.example.org/v1",
            "https://127.0.0.1/v1",
            "https://127.1/v1",
            "https://0177.0.0.1/v1",
            "https://127.0.0.1./v1",
            "https://10.0.0.1/v1", // host-hygiene: allow private-ipv4 -- synthetic SSRF test literal
            "https://172.16.5.4/v1", // host-hygiene: allow private-ipv4 -- synthetic SSRF test literal
            "https://192.168.1.10/v1", // host-hygiene: allow private-ipv4 -- synthetic SSRF test literal
            "https://192.0.0.1/v1",
            "https://192.88.99.1/v1",
            "https://169.254.169.254/latest/meta-data", // host-hygiene: allow link-local-ula -- synthetic SSRF test literal
            "https://100.64.0.1/v1", // host-hygiene: allow cgnat-tailnet -- synthetic SSRF test literal
            "https://[::1]/v1",
            "https://[fe80::1]/v1", // host-hygiene: allow link-local-ula -- synthetic SSRF test literal
            "https://[fc00::1]/v1", // host-hygiene: allow link-local-ula -- synthetic SSRF test literal
            "https://localhost/v1",
            "https://localhost./v1",
            "https://internal/v1",
            "https://metadata/v1",
            "https://app.local/v1", // host-hygiene: allow local-hostname -- synthetic SSRF suffix test
            "https://box.internal/v1", // host-hygiene: allow local-hostname -- synthetic SSRF suffix test
            "https://host.ts.net/v1", // host-hygiene: allow local-hostname -- synthetic SSRF suffix test
            "https://2130706433/v1",
            "https://0x7f000001/v1",
            "https://xn--dary-vpa.example.org/v1",
            "https://media.example.org/../secret",
            "https://media.example.org/%2e%2e/secret",
            "https://media.example.org/%2e./secret",
            "https://media.example.org/.%2e/secret",
            "https://media.example.org/diary/%2e%2e/v1",
            "https://media.example.org/d%69ary/v1",
            "https://media.example.org/v1#diary",
            "https://media.example.org/v1#%2e%2e",
            "https://media.example.org/%e2%80%ae/v1",
            "https://media.example.org/diary/entry",
            "https://media.example.org/v1\u{202E}mp4",
            "https://media.example.org/v1\\evil",
            "https://media.example.org:0/v1",
        ] {
            assert!(
                SafeVideoStreamUrl::try_new(bad).is_err(),
                "expected reject for {bad:?}"
            );
        }

        if let (Ok(a), Ok(b)) = (u1, u2) {
            let dup = FallbackUrlChain::try_new(vec![a.clone(), a.clone()]);
            assert_eq!(dup, Err(VideoWatcherError::DuplicateFallbackUrl));

            if let (Ok(frag1), Ok(frag2)) = (
                SafeVideoStreamUrl::try_new("https://media.example.org/watch/v1#t=1"),
                SafeVideoStreamUrl::try_new("https://media.example.org/watch/v1#t=2"),
            ) {
                assert_eq!(
                    FallbackUrlChain::try_new(vec![frag1, frag2]),
                    Err(VideoWatcherError::DuplicateFallbackUrl)
                );
            }

            if let (Ok(norm1), Ok(norm2)) = (
                SafeVideoStreamUrl::try_new("https://MEDIA.example.org:443"),
                SafeVideoStreamUrl::try_new("https://media.example.org/"),
            ) {
                assert_eq!(
                    FallbackUrlChain::try_new(vec![norm1, norm2]),
                    Err(VideoWatcherError::DuplicateFallbackUrl)
                );
            }

            assert_eq!(
                FallbackUrlChain::try_new(vec![]),
                Err(VideoWatcherError::InvalidUrl)
            );

            let ok = FallbackUrlChain::try_new(vec![a.clone(), b.clone()]);
            assert!(ok.is_ok());
            if let Ok(chain) = ok {
                assert_eq!(chain.len(), 2);
                assert_eq!(chain.primary(), Some(&a));
            }

            let too_many = vec![
                a,
                b,
                SafeVideoStreamUrl::try_new("https://c.example.org/1")
                    .ok()
                    .unwrap_or_else(|| {
                        // unreachable in valid constant test URL
                        SafeVideoStreamUrl(String::new())
                    }),
                SafeVideoStreamUrl::try_new("https://d.example.org/1")
                    .ok()
                    .unwrap_or_else(|| SafeVideoStreamUrl(String::new())),
                SafeVideoStreamUrl::try_new("https://e.example.org/1")
                    .ok()
                    .unwrap_or_else(|| SafeVideoStreamUrl(String::new())),
            ];
            assert_eq!(
                FallbackUrlChain::try_new(too_many),
                Err(VideoWatcherError::TooManyFallbackUrls)
            );
        }
    }

    #[test]
    fn align_timeline_prioritizes_audio_attaches_frames_only_when_needed_and_computes_metrics(
    ) -> Result<(), VideoWatcherError> {
        let budget = RamOnlyBudget::try_new(16 * 1024)?;
        let audio = vec![
            AudioSegment {
                start_ms: 0,
                end_ms: 10_000,
                text: "install the blue wire carefully".to_owned(),
                confidence_bps: 9_600,
            },
            AudioSegment {
                start_ms: 10_000,
                end_ms: 20_000,
                text: "cut the red cable now".to_owned(),
                confidence_bps: 9_400,
            },
            AudioSegment {
                start_ms: 20_000,
                end_ms: 30_000,
                text: "tighten both screws firmly".to_owned(),
                confidence_bps: 9_500,
            },
        ];
        let captions = vec![
            // Matches audio 0 (discrepancy = 0).
            CaptionSegment {
                start_ms: 0,
                end_ms: 10_000,
                text: "install the blue wire carefully".to_owned(),
            },
            // Mismatches audio 1 ("blue" vs "red" etc., discrepancy >= 4000).
            CaptionSegment {
                start_ms: 10_000,
                end_ms: 20_000,
                text: "paint the green fence tomorrow".to_owned(),
            },
            // Matches audio 2 (visual inspection triggered ONLY by high scene change).
            CaptionSegment {
                start_ms: 20_000,
                end_ms: 30_000,
                text: "tighten both screws firmly".to_owned(),
            },
        ];
        let frames = vec![
            SceneChangeFrame {
                timestamp_ms: 5_000,
                change_score_bps: 2_000,
                ram_frame_bytes: 1_024,
                visual_note: "steady shot".to_owned(),
            },
            SceneChangeFrame {
                timestamp_ms: 14_000,
                change_score_bps: 3_000,
                ram_frame_bytes: 1_024,
                visual_note: "close-up of cable".to_owned(),
            },
            SceneChangeFrame {
                timestamp_ms: 25_000,
                change_score_bps: 8_200,
                ram_frame_bytes: 2_048,
                visual_note: "diagram switched".to_owned(),
            },
        ];

        // Disabled flag fails closed.
        assert_eq!(
            align_video_timeline(
                VideoWatcherConfig::default(),
                &budget,
                &audio,
                &captions,
                &frames,
                5_000
            ),
            Err(VideoWatcherError::Disabled)
        );

        let report = align_video_timeline(on_cfg(), &budget, &audio, &captions, &frames, 5_000)?;
        assert!(report.ram_only);
        assert!(!report.disk_writes_allowed);
        assert!(report.audio_is_primary);
        assert_eq!(report.entries.len(), 3);

        // Segment 0: matching audio/caption + low scene change -> ZERO frames attached.
        let e0 = report
            .entries
            .first()
            .ok_or(VideoWatcherError::InvalidSegment)?;
        assert_eq!(e0.discrepancy_bps, 0);
        assert!(!e0.audio_caption_mismatch);
        assert!(!e0.needs_visual_inspection);
        assert!(e0.attached_frames.is_empty());

        // Segment 1: audio/caption mismatch -> attaches nearby frame despite low change score.
        let e1 = report
            .entries
            .get(1)
            .ok_or(VideoWatcherError::InvalidSegment)?;
        assert!(e1.audio_caption_mismatch);
        assert!(e1.needs_visual_inspection);
        assert_eq!(e1.attached_frames.len(), 1);
        assert_eq!(
            e1.attached_frames.first().map(|f| f.timestamp_ms),
            Some(14_000)
        );

        // Segment 2: matching text, high scene change -> attaches high-score frame only.
        let e2 = report
            .entries
            .get(2)
            .ok_or(VideoWatcherError::InvalidSegment)?;
        assert!(!e2.audio_caption_mismatch);
        assert!(e2.needs_visual_inspection);
        assert_eq!(e2.attached_frames.len(), 1);
        assert_eq!(
            e2.attached_frames.first().map(|f| f.timestamp_ms),
            Some(25_000)
        );

        // Speedup: 30_000ms / 5_000ms = 6.000x -> 6000 milli-x; 2 frames inspected; 0 disk writes.
        assert_eq!(report.metrics.stream_duration_ms, 30_000);
        assert_eq!(report.metrics.elapsed_read_ms, 5_000);
        assert_eq!(report.metrics.speedup_milli_x, 6_000);
        assert_eq!(report.metrics.frames_inspected_count, 2);
        assert_eq!(report.metrics.disk_bytes_written, 0);
        assert!(report.metrics.peak_ram_bytes > 4_096);
        Ok(())
    }

    #[test]
    fn align_timeline_fails_closed_on_ram_overflow_zero_elapsed_and_bad_segments(
    ) -> Result<(), VideoWatcherError> {
        let tiny_budget = RamOnlyBudget::try_new(512)?;
        let big_frame = vec![SceneChangeFrame {
            timestamp_ms: 1_000,
            change_score_bps: 7_000,
            ram_frame_bytes: 1_024,
            visual_note: "frame".to_owned(),
        }];
        assert_eq!(
            align_video_timeline(on_cfg(), &tiny_budget, &[], &[], &big_frame, 100),
            Err(VideoWatcherError::RamBudgetExceeded)
        );

        let budget = RamOnlyBudget::default();
        assert_eq!(
            align_video_timeline(on_cfg(), &budget, &[], &[], &[], 0),
            Err(VideoWatcherError::InvalidMetricsInput)
        );

        let bad_audio = vec![AudioSegment {
            start_ms: 5_000,
            end_ms: 5_000,
            text: "zero duration".to_owned(),
            confidence_bps: 5_000,
        }];
        assert_eq!(
            align_video_timeline(on_cfg(), &budget, &bad_audio, &[], &[], 100),
            Err(VideoWatcherError::InvalidSegment)
        );

        let bad_conf = vec![AudioSegment {
            start_ms: 0,
            end_ms: 1_000,
            text: "bad confidence".to_owned(),
            confidence_bps: 10_001,
        }];
        assert_eq!(
            align_video_timeline(on_cfg(), &budget, &bad_conf, &[], &[], 100),
            Err(VideoWatcherError::InvalidSegment)
        );

        let obf_audio = vec![AudioSegment {
            start_ms: 0,
            end_ms: 1_000,
            text: "hi\u{202E}there".to_owned(),
            confidence_bps: 9_000,
        }];
        assert_eq!(
            align_video_timeline(on_cfg(), &budget, &obf_audio, &[], &[], 100),
            Err(VideoWatcherError::InvalidText)
        );

        // Overflow on frame sum fails closed.
        let overflow_frames = vec![
            SceneChangeFrame {
                timestamp_ms: 1,
                change_score_bps: 0,
                ram_frame_bytes: u64::MAX,
                visual_note: String::new(),
            },
            SceneChangeFrame {
                timestamp_ms: 2,
                change_score_bps: 0,
                ram_frame_bytes: 1,
                visual_note: String::new(),
            },
        ];
        assert_eq!(
            align_video_timeline(on_cfg(), &budget, &[], &[], &overflow_frames, 100),
            Err(VideoWatcherError::ArithmeticOverflow)
        );

        // Output heap amplification from overlapping captions fails closed against RamOnlyBudget.
        let tight_amp_budget = RamOnlyBudget::try_new(400)?;
        let amp_audio = vec![
            AudioSegment {
                start_ms: 0,
                end_ms: 100,
                text: "a".to_owned(),
                confidence_bps: 9_000,
            },
            AudioSegment {
                start_ms: 0,
                end_ms: 100,
                text: "b".to_owned(),
                confidence_bps: 9_000,
            },
            AudioSegment {
                start_ms: 0,
                end_ms: 100,
                text: "c".to_owned(),
                confidence_bps: 9_000,
            },
        ];
        let amp_captions = vec![CaptionSegment {
            start_ms: 0,
            end_ms: 100,
            text: "x".repeat(150),
        }];
        // Raw input sum is 153 B (<= 400 B), but materializing 3 x 150 B captions exceeds 400 B.
        assert_eq!(
            align_video_timeline(on_cfg(), &tight_amp_budget, &amp_audio, &amp_captions, &[], 10),
            Err(VideoWatcherError::RamBudgetExceeded)
        );
        Ok(())
    }
}
