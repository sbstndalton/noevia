//! Pure opt-in harness quest pattern detector, per-person opt-in registry, and fail-closed
//! Axum handler layer using structural shapes and counts only (Goal Item 57 Slices 1–2).
//!
//! Strictly OFF by default (`NOEVIA_HARNESS_QUESTS` unset or empty) and NOT wired to any live
//! route. Pure in-memory analysis and handler logic: zero `std::fs`, zero network/cloud calls,
//! zero auto-apply, zero Diary/private-time reads, zero raw chat text, zero quotes, zero names.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use axum::routing::any;
use axum::Router;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use server_auth::{Credential, Identity};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Environment switch enabling the harness quest pattern detector (unset or empty = OFF).
pub const HARNESS_QUESTS_ENV: &str = "NOEVIA_HARNESS_QUESTS";

/// Hard bounds on analysis window, thresholds, token lengths, event batch size, and HTTP body.
pub const MAX_ANALYSIS_WINDOW_DAYS: u64 = 14;
pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;
pub const MIN_REPEAT_THRESHOLD: usize = 3;
pub const MIN_FAILURE_THRESHOLD: usize = 2;
pub const MAX_SHAPE_TOKEN_LEN: usize = 48;
pub const MAX_EVENTS: usize = 2048;
pub const MAX_QUESTS_REQUEST_BYTES: usize = 64 * 1024;
pub const MAX_OPT_IN_USERS: usize = 1024;
pub const MAX_USER_ID_LEN: usize = 128;

/// Security headers stamped on EVERY harness-quests handler response.
pub const QUESTS_CACHE_CONTROL: &str = "no-store";
pub const QUESTS_X_CONTENT_TYPE_OPTIONS: &str = "nosniff";
pub const QUESTS_X_FRAME_OPTIONS: &str = "DENY";
pub const QUESTS_CSP: &str = "default-src 'none'; frame-ancestors 'none'";
pub const QUESTS_REFERRER_POLICY: &str = "no-referrer";

/// Feature flag configuration (strictly OFF by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HarnessQuestsConfig {
    pub enabled: bool,
}

impl HarnessQuestsConfig {
    fn parse_value(val: Option<&str>) -> Result<Self, QuestError> {
        match val {
            None | Some("") => Ok(Self { enabled: false }),
            Some("1") => Ok(Self { enabled: true }),
            Some(_) => Err(QuestError::InvalidConfig),
        }
    }

    /// Parse `NOEVIA_HARNESS_QUESTS` via a lookup closure.
    /// Unset or `""` -> OFF (`enabled: false`); `"1"` -> ON; anything else -> fail closed.
    pub fn from_lookup<F>(get: &F) -> Result<Self, QuestError>
    where
        F: Fn(&str) -> Option<String>,
    {
        Self::parse_value(get(HARNESS_QUESTS_ENV).as_deref())
    }

    pub fn from_env() -> Result<Self, QuestError> {
        match std::env::var_os(HARNESS_QUESTS_ENV) {
            None => Self::parse_value(None),
            Some(os_val) => {
                let s = os_val.to_str().ok_or(QuestError::InvalidConfig)?;
                Self::parse_value(Some(s))
            }
        }
    }
}

/// Structured fail-closed error returned by the harness quest detector.
/// Never echoes raw tokens or environment values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestError {
    InvalidConfig,
    Disabled,
    UserNotOptedIn,
    InvalidWindow,
    SensitiveSourceForbidden,
    InvalidShapeToken,
    InvalidTimestamp,
    TooManyEvents,
    TooManyUsers,
    InvalidUserId,
    StatePoisoned,
}

impl QuestError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::Disabled => "disabled",
            Self::UserNotOptedIn => "user_not_opted_in",
            Self::InvalidWindow => "invalid_window",
            Self::SensitiveSourceForbidden => "sensitive_source_forbidden",
            Self::InvalidShapeToken => "invalid_shape_token",
            Self::InvalidTimestamp => "invalid_timestamp",
            Self::TooManyEvents => "too_many_events",
            Self::TooManyUsers => "too_many_users",
            Self::InvalidUserId => "invalid_user_id",
            Self::StatePoisoned => "state_poisoned",
        }
    }
}

impl fmt::Display for QuestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for QuestError {}

/// Source tag for quest pattern events.
/// ONLY `NonPrivateChat` and `HarnessWorkflow` are permitted; every private/sensitive or unknown
/// variant fails closed with `QuestError::SensitiveSourceForbidden`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventSourceKind {
    NonPrivateChat,
    HarnessWorkflow,
    Diary,
    PrivateTime,
    Dreams,
    Mail,
    Credentials,
    NovieHome,
    #[serde(other)]
    Unknown,
}

impl EventSourceKind {
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::NonPrivateChat | Self::HarnessWorkflow)
    }
}

/// Structured outcome class of a tool/workflow pattern event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternOutcome {
    Success,
    Failure,
    Timeout,
    RetryNeeded,
}

/// Opt-in scope governing one analysis pass (default `user_opted_in: false`).
/// `source_kind` authorizes the allowed source class for the pass; `detect_harness_quests`
/// permits both `NonPrivateChat` and `HarnessWorkflow` events in the same batch while
/// hard-refusing every forbidden/unknown source both here and per-event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuestSourceScope {
    pub user_opted_in: bool,
    pub analysis_window_days: u64,
    pub source_kind: EventSourceKind,
}

impl Default for QuestSourceScope {
    fn default() -> Self {
        Self {
            user_opted_in: false,
            analysis_window_days: MAX_ANALYSIS_WINDOW_DAYS,
            source_kind: EventSourceKind::Unknown,
        }
    }
}

fn has_opaque_hex_or_uuid(raw: &str, folded: &str) -> bool {
    let has_digit = folded.bytes().any(|b| b.is_ascii_digit());
    let all_hex = folded
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if folded.len() >= 24 && has_digit && all_hex {
        return true;
    }
    raw.split(['_', '-'])
        .any(|seg| seg.len() >= 24 && seg.bytes().any(|b| b.is_ascii_digit()))
}

fn has_secret_prefix_or_marker(raw: &str, folded: &str) -> bool {
    const PREFIXES: &[&str] = &[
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
        "akia",
        "asia",
        "aiza",
    ];
    // Catch prefixes at start of token OR embedded after `_` / `-` separators (e.g., `req_sk-123`).
    let mut start = 0usize;
    while let Some(tail) = raw.get(start..) {
        if PREFIXES.iter().any(|p| tail.starts_with(p)) {
            return true;
        }
        let next_sep = tail.find(['_', '-']);
        let Some(pos) = next_sep else {
            break;
        };
        start += pos + 1;
    }
    if raw.split(['_', '-']).any(|seg| {
        matches!(
            seg,
            "bearer" | "secret" | "password" | "passwd" | "apikey" | "token"
        )
    }) {
        return true;
    }
    if has_opaque_hex_or_uuid(raw, folded) {
        return true;
    }
    folded.contains("apikey")
        || folded.contains("privatekey")
        || folded.contains("githubpat")
        || folded.contains("authtoken")
        || folded.contains("mysecret")
}

fn has_sensitive_marker(raw: &str, folded: &str) -> bool {
    if folded.contains("diary")
        || folded.contains("notestocheck")
        || folded.contains("novie")
        || folded.contains("opencloud")
        || folded.contains("privatetime")
        || folded.contains("privatenote")
        || folded.contains("credentials")
        || folded.contains("dreams")
        || folded.contains("email")
        || folded.contains("gmail")
        || folded.contains("jellyfin")
    {
        return true;
    }
    raw.split(['_', '-'])
        .any(|seg| matches!(seg, "mail" | "credential" | "sshd"))
}

/// Type-level privacy wall: accepts ONLY strict lowercase structural shape tokens
/// (`[a-z0-9][a-z0-9_-]{0,47}`). Rejects spaces, quotes, emails, URLs, paths, secret prefixes,
/// opaque digit-bearing runs `>= 24` chars, sensitive Diary/Novie/private markers, and any
/// control/bidi/zero-width/non-ASCII characters.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct SafeShapeToken(String);

impl SafeShapeToken {
    pub fn try_new(raw: &str) -> Result<Self, QuestError> {
        if raw.is_empty() || raw.len() > MAX_SHAPE_TOKEN_LEN {
            return Err(QuestError::InvalidShapeToken);
        }
        let bytes = raw.as_bytes();
        let Some(&first) = bytes.first() else {
            return Err(QuestError::InvalidShapeToken);
        };
        if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
            return Err(QuestError::InvalidShapeToken);
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(*b, b'_' | b'-'))
        {
            return Err(QuestError::InvalidShapeToken);
        }
        let folded: String = raw
            .chars()
            .filter(|c| !matches!(*c, '_' | '-'))
            .collect();
        if has_secret_prefix_or_marker(raw, &folded) || has_sensitive_marker(raw, &folded) {
            return Err(QuestError::InvalidShapeToken);
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl<'de> Deserialize<'de> for SafeShapeToken {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct TokenVisitor;

        impl Visitor<'_> for TokenVisitor {
            type Value = SafeShapeToken;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict lowercase structural shape token ([a-z0-9][a-z0-9_-]{0,47})")
            }

            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                SafeShapeToken::try_new(v).map_err(|_| E::custom("invalid shape token"))
            }
        }

        deserializer.deserialize_str(TokenVisitor)
    }
}

/// Strictly structural event input — contains NO raw chat text, quotes, paths, or names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolPatternEvent {
    pub source: EventSourceKind,
    pub outcome: PatternOutcome,
    pub pattern_token: SafeShapeToken,
    pub tool_class_token: SafeShapeToken,
    pub occurred_at_ms: u64,
}

/// Server-emitted harness quest suggestion containing structural tokens and counts ONLY.
/// Output-only (`Serialize` only — never deserialized from untrusted input).
/// Hard invariants: `auto_apply_allowed == false`, `novie_notified_required == true`,
/// `local_novie_planned_only == true`, `cloud_plan_brief_sanitized == true`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestProposal {
    pub pattern_token: SafeShapeToken,
    pub tool_class_token: SafeShapeToken,
    pub repeat_count: usize,
    pub failure_count: usize,
    pub retry_count: usize,
    pub window_days: u64,
    pub auto_apply_allowed: bool,
    pub novie_notified_required: bool,
    pub local_novie_planned_only: bool,
    pub cloud_plan_brief_sanitized: bool,
}

#[derive(Default)]
struct PatternStats {
    repeat_count: usize,
    failure_count: usize,
    retry_count: usize,
}

/// Detect repeated non-private structural patterns over a `<= 14`-day opted-in window and emit
/// deterministically sorted [`QuestProposal`] records.
/// Pure in-memory logic: zero `std::fs`, zero network/cloud calls, zero auto-apply.
pub fn detect_harness_quests(
    config: HarnessQuestsConfig,
    scope: &QuestSourceScope,
    events: &[ToolPatternEvent],
    now_ms: u64,
) -> Result<Vec<QuestProposal>, QuestError> {
    if !config.enabled {
        return Err(QuestError::Disabled);
    }
    if !scope.user_opted_in {
        return Err(QuestError::UserNotOptedIn);
    }
    if scope.analysis_window_days == 0 || scope.analysis_window_days > MAX_ANALYSIS_WINDOW_DAYS {
        return Err(QuestError::InvalidWindow);
    }
    if !scope.source_kind.is_allowed() {
        return Err(QuestError::SensitiveSourceForbidden);
    }
    if events.len() > MAX_EVENTS {
        return Err(QuestError::TooManyEvents);
    }

    let window_ms = scope
        .analysis_window_days
        .checked_mul(DAY_MS)
        .ok_or(QuestError::InvalidWindow)?;
    let window_start_ms = now_ms.saturating_sub(window_ms);

    let mut counts: BTreeMap<(&SafeShapeToken, &SafeShapeToken), PatternStats> = BTreeMap::new();
    for event in events {
        // Hard per-event privacy check: refuse ANY forbidden source anywhere in the batch.
        if !event.source.is_allowed() {
            return Err(QuestError::SensitiveSourceForbidden);
        }
        if event.occurred_at_ms > now_ms {
            return Err(QuestError::InvalidTimestamp);
        }
        if event.occurred_at_ms < window_start_ms {
            continue;
        }
        let stats = counts
            .entry((&event.pattern_token, &event.tool_class_token))
            .or_default();
        stats.repeat_count += 1;
        match event.outcome {
            PatternOutcome::Failure | PatternOutcome::Timeout => {
                stats.failure_count += 1;
            }
            PatternOutcome::RetryNeeded => {
                stats.retry_count += 1;
            }
            PatternOutcome::Success => {}
        }
    }

    let mut proposals = Vec::new();
    for ((pattern_token, tool_class_token), stats) in counts {
        if stats.repeat_count >= MIN_REPEAT_THRESHOLD
            || stats.failure_count >= MIN_FAILURE_THRESHOLD
        {
            proposals.push(QuestProposal {
                pattern_token: pattern_token.clone(),
                tool_class_token: tool_class_token.clone(),
                repeat_count: stats.repeat_count,
                failure_count: stats.failure_count,
                retry_count: stats.retry_count,
                window_days: scope.analysis_window_days,
                auto_apply_allowed: false,
                novie_notified_required: true,
                local_novie_planned_only: true,
                cloud_plan_brief_sanitized: true,
            });
        }
    }

    proposals.sort_by(|a, b| {
        b.failure_count
            .cmp(&a.failure_count)
            .then_with(|| b.repeat_count.cmp(&a.repeat_count))
            .then_with(|| a.pattern_token.cmp(&b.pattern_token))
            .then_with(|| a.tool_class_token.cmp(&b.tool_class_token))
    });

    Ok(proposals)
}

/// Authoritative server clock returning epoch milliseconds (never supplied by HTTP clients).
pub type QuestClock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// Default production server clock backed by [`SystemTime::now`].
/// Fails closed to `u64::MAX` on impossible overflow/skew.
pub fn system_clock_ms() -> QuestClock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| u64::try_from(d.as_millis()).ok())
            .unwrap_or(u64::MAX)
    })
}

fn is_valid_user_id(user_id: &str) -> bool {
    !user_id.is_empty()
        && user_id.len() <= MAX_USER_ID_LEN
        && user_id.trim() == user_id
        && user_id.bytes().all(|b| (0x21..=0x7E).contains(&b))
}

/// Authoritative server-owned per-person opt-in registry (default `false` for every user).
/// Strictly scoped to the authenticated `identity.user.id`.
#[derive(Clone, Default)]
pub struct QuestOptInRegistry(Arc<Mutex<HashMap<String, bool>>>);

impl QuestOptInRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_opted_in(&self, user_id: &str) -> Result<bool, QuestError> {
        if !is_valid_user_id(user_id) {
            return Err(QuestError::InvalidUserId);
        }
        let guard = self.0.lock().map_err(|_| QuestError::StatePoisoned)?;
        Ok(guard.get(user_id).copied().unwrap_or(false))
    }

    pub fn set_opt_in(&self, user_id: &str, opted_in: bool) -> Result<(), QuestError> {
        if !is_valid_user_id(user_id) {
            return Err(QuestError::InvalidUserId);
        }
        let mut guard = self.0.lock().map_err(|_| QuestError::StatePoisoned)?;
        if !guard.contains_key(user_id) && guard.len() >= MAX_OPT_IN_USERS {
            return Err(QuestError::TooManyUsers);
        }
        guard.insert(user_id.to_owned(), opted_in);
        Ok(())
    }
}

/// Session authenticator and authorization hook for [`harness_quests_router`].
pub trait HarnessQuestsAuth: Send + Sync {
    /// Extract verified identity from request headers (`401` if missing/invalid).
    fn authenticate(&self, headers: &HeaderMap) -> Result<Identity, StatusCode>;

    /// Fail-closed authorization predicate for active authenticated session users.
    /// Per-person opt-in endpoints allow any active (non-disabled) session user to read/update
    /// ONLY their own `identity.user.id`.
    fn is_authorized(&self, identity: &Identity) -> bool {
        !identity.user.disabled
    }
}

/// Authoritative shared state for [`harness_quests_router`]
/// (NOT mounted to any live server route yet).
#[derive(Clone)]
pub struct HarnessQuestsHttpState {
    pub config: HarnessQuestsConfig,
    /// Exact canonical lowercase HTTPS origin permitted on `GET` and `POST` requests.
    pub expected_origin: String,
    pub auth: Arc<dyn HarnessQuestsAuth>,
    /// Authoritative server-owned per-person opt-in registry.
    pub opt_ins: QuestOptInRegistry,
    /// Authoritative server clock for analysis window bounds.
    pub clock: QuestClock,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OptInHttpResponse {
    opted_in: bool,
    auto_apply_allowed: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AnalyzePatternsHttpResponse {
    proposals: Vec<QuestProposal>,
    auto_apply_allowed: bool,
    novie_notified_required: bool,
    local_novie_planned_only: bool,
    cloud_plan_brief_sanitized: bool,
}

#[derive(Serialize)]
struct QuestsErrorBody<'a> {
    error: &'a str,
}

fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(QUESTS_CACHE_CONTROL),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static(QUESTS_X_CONTENT_TYPE_OPTIONS),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static(QUESTS_X_FRAME_OPTIONS),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(QUESTS_CSP),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static(QUESTS_REFERRER_POLICY),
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
    let body_bytes = serde_json::to_vec(&QuestsErrorBody { error: code })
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

fn authenticate_and_check_origin_and_csrf(
    state: &HarnessQuestsHttpState,
    headers: &HeaderMap,
    require_csrf: bool,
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
    let raw_body = match axum::body::to_bytes(req.into_body(), MAX_QUESTS_REQUEST_BYTES).await {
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

struct SetOptInHttpRequest {
    opted_in: bool,
}

impl<'de> Deserialize<'de> for SetOptInHttpRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &["optedIn"];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = SetOptInHttpRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object containing only optedIn")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut opted_in: Option<bool> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "optedIn" => {
                            if opted_in.is_some() {
                                return Err(de::Error::duplicate_field("optedIn"));
                            }
                            opted_in = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }
                Ok(SetOptInHttpRequest {
                    opted_in: opted_in.ok_or_else(|| de::Error::missing_field("optedIn"))?,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

struct AnalyzePatternsHttpRequest {
    analysis_window_days: u64,
    source_kind: EventSourceKind,
    events: Vec<ToolPatternEvent>,
}

impl<'de> Deserialize<'de> for AnalyzePatternsHttpRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &["analysisWindowDays", "sourceKind", "events"];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = AnalyzePatternsHttpRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a strict JSON object containing only analysisWindowDays, sourceKind, and events",
                )
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut analysis_window_days: Option<u64> = None;
                let mut source_kind: Option<EventSourceKind> = None;
                let mut events: Option<Vec<ToolPatternEvent>> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "analysisWindowDays" => {
                            if analysis_window_days.is_some() {
                                return Err(de::Error::duplicate_field("analysisWindowDays"));
                            }
                            analysis_window_days = Some(map.next_value()?);
                        }
                        "sourceKind" => {
                            if source_kind.is_some() {
                                return Err(de::Error::duplicate_field("sourceKind"));
                            }
                            source_kind = Some(map.next_value()?);
                        }
                        "events" => {
                            if events.is_some() {
                                return Err(de::Error::duplicate_field("events"));
                            }
                            events = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(AnalyzePatternsHttpRequest {
                    analysis_window_days: analysis_window_days
                        .ok_or_else(|| de::Error::missing_field("analysisWindowDays"))?,
                    source_kind: source_kind
                        .ok_or_else(|| de::Error::missing_field("sourceKind"))?,
                    events: events.ok_or_else(|| de::Error::missing_field("events"))?,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

fn map_quest_error(err: QuestError) -> Response<Body> {
    let status = match err {
        QuestError::Disabled => StatusCode::NOT_FOUND,
        QuestError::UserNotOptedIn | QuestError::SensitiveSourceForbidden => StatusCode::FORBIDDEN,
        QuestError::TooManyEvents | QuestError::TooManyUsers => StatusCode::UNPROCESSABLE_ENTITY,
        QuestError::StatePoisoned => StatusCode::INTERNAL_SERVER_ERROR,
        QuestError::InvalidConfig
        | QuestError::InvalidWindow
        | QuestError::InvalidShapeToken
        | QuestError::InvalidTimestamp
        | QuestError::InvalidUserId => StatusCode::BAD_REQUEST,
    };
    error_response(status, err.code())
}

/// `GET /opt-in`: returns ONLY the authenticated user's own opt-in flag (default `false`).
/// Strictly OFF by default (`404` + security headers before touching method/auth).
pub async fn serve_get_opt_in(
    State(state): State<HarnessQuestsHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::GET {
        return method_not_allowed("GET");
    }
    let identity = match authenticate_and_check_origin_and_csrf(&state, req.headers(), false) {
        Ok(id) => id,
        Err(res) => return *res,
    };
    match state.opt_ins.is_opted_in(&identity.user.id) {
        Ok(opted_in) => json_response(
            StatusCode::OK,
            &OptInHttpResponse {
                opted_in,
                auto_apply_allowed: false,
            },
        ),
        Err(err) => map_quest_error(err),
    }
}

/// `POST /opt-in`: updates ONLY the authenticated user's own opt-in flag.
/// Client-supplied `userId` or duplicate/unknown fields are rejected (`400`).
/// Strictly OFF by default (`404` + security headers before touching method/auth/body).
pub async fn serve_set_opt_in(
    State(state): State<HarnessQuestsHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::POST {
        return method_not_allowed("POST");
    }
    let identity = match authenticate_and_check_origin_and_csrf(&state, req.headers(), true) {
        Ok(id) => id,
        Err(res) => return *res,
    };
    let parsed: SetOptInHttpRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };
    match state.opt_ins.set_opt_in(&identity.user.id, parsed.opted_in) {
        Ok(()) => json_response(
            StatusCode::OK,
            &OptInHttpResponse {
                opted_in: parsed.opted_in,
                auto_apply_allowed: false,
            },
        ),
        Err(err) => map_quest_error(err),
    }
}

/// `POST /analyze-patterns`: derives `user_opted_in` exclusively from [`QuestOptInRegistry`]
/// for `identity.user.id` and `now_ms` exclusively from [`QuestClock`].
/// Client-supplied `userOptedIn`, `nowMs`, `autoApplyAllowed`, or `userId` are rejected (`400`).
/// Strictly OFF by default (`404` + security headers before touching method/auth/body).
pub async fn serve_analyze_patterns(
    State(state): State<HarnessQuestsHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::POST {
        return method_not_allowed("POST");
    }
    let identity = match authenticate_and_check_origin_and_csrf(&state, req.headers(), true) {
        Ok(id) => id,
        Err(res) => return *res,
    };
    let parsed: AnalyzePatternsHttpRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };
    let user_opted_in = match state.opt_ins.is_opted_in(&identity.user.id) {
        Ok(v) => v,
        Err(err) => return map_quest_error(err),
    };
    let scope = QuestSourceScope {
        user_opted_in,
        analysis_window_days: parsed.analysis_window_days,
        source_kind: parsed.source_kind,
    };
    let now_ms = (state.clock)();
    match detect_harness_quests(state.config, &scope, &parsed.events, now_ms) {
        Ok(proposals) => json_response(
            StatusCode::OK,
            &AnalyzePatternsHttpResponse {
                proposals,
                auto_apply_allowed: false,
                novie_notified_required: true,
                local_novie_planned_only: true,
                cloud_plan_brief_sanitized: true,
            },
        ),
        Err(err) => map_quest_error(err),
    }
}

async fn serve_opt_in_dispatch(
    state: State<HarnessQuestsHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    match *req.method() {
        Method::GET => serve_get_opt_in(state, req).await,
        Method::POST => serve_set_opt_in(state, req).await,
        _ => method_not_allowed("GET, POST"),
    }
}

async fn serve_quests_not_found() -> Response<Body> {
    error_response(StatusCode::NOT_FOUND, "not_found")
}

/// Build the fail-closed harness-quests Axum [`Router`]
/// (NOT wired to any live server route yet).
pub fn harness_quests_router(state: HarnessQuestsHttpState) -> Router {
    Router::new()
        .route("/opt-in", any(serve_opt_in_dispatch))
        .route("/analyze-patterns", any(serve_analyze_patterns))
        .fallback(serve_quests_not_found)
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE_NOW: u64 = 30 * DAY_MS;

    fn on_cfg() -> HarnessQuestsConfig {
        HarnessQuestsConfig { enabled: true }
    }

    fn opted_in_scope(days: u64, source_kind: EventSourceKind) -> QuestSourceScope {
        QuestSourceScope {
            user_opted_in: true,
            analysis_window_days: days,
            source_kind,
        }
    }

    fn ev(
        source: EventSourceKind,
        outcome: PatternOutcome,
        pattern: &str,
        tool: &str,
        occurred_at_ms: u64,
    ) -> Result<ToolPatternEvent, QuestError> {
        Ok(ToolPatternEvent {
            source,
            outcome,
            pattern_token: SafeShapeToken::try_new(pattern)?,
            tool_class_token: SafeShapeToken::try_new(tool)?,
            occurred_at_ms,
        })
    }

    #[test]
    fn config_and_opt_in_and_window_fail_closed() {
        assert!(!HarnessQuestsConfig::default().enabled);
        assert!(!QuestSourceScope::default().user_opted_in);
        assert_eq!(
            HarnessQuestsConfig::from_lookup(&|_| None),
            Ok(HarnessQuestsConfig { enabled: false })
        );
        assert_eq!(
            HarnessQuestsConfig::from_lookup(&|_| Some(String::new())),
            Ok(HarnessQuestsConfig { enabled: false })
        );
        assert_eq!(
            HarnessQuestsConfig::from_lookup(&|_| Some("1".to_owned())),
            Ok(HarnessQuestsConfig { enabled: true })
        );
        for bad in ["0", "true", "yes", " 1", "1 "] {
            assert_eq!(
                HarnessQuestsConfig::from_lookup(&|_| Some(bad.to_owned())),
                Err(QuestError::InvalidConfig)
            );
        }

        let scope = opted_in_scope(14, EventSourceKind::HarnessWorkflow);
        assert_eq!(
            detect_harness_quests(HarnessQuestsConfig::default(), &scope, &[], BASE_NOW),
            Err(QuestError::Disabled)
        );
        assert_eq!(
            detect_harness_quests(on_cfg(), &QuestSourceScope::default(), &[], BASE_NOW),
            Err(QuestError::UserNotOptedIn)
        );
        assert_eq!(
            detect_harness_quests(
                on_cfg(),
                &opted_in_scope(0, EventSourceKind::HarnessWorkflow),
                &[],
                BASE_NOW
            ),
            Err(QuestError::InvalidWindow)
        );
        assert_eq!(
            detect_harness_quests(
                on_cfg(),
                &opted_in_scope(MAX_ANALYSIS_WINDOW_DAYS + 1, EventSourceKind::HarnessWorkflow),
                &[],
                BASE_NOW
            ),
            Err(QuestError::InvalidWindow)
        );
    }

    #[test]
    fn forbidden_sources_refused_in_scope_and_per_event() -> Result<(), QuestError> {
        let forbidden = [
            EventSourceKind::Diary,
            EventSourceKind::PrivateTime,
            EventSourceKind::Dreams,
            EventSourceKind::Mail,
            EventSourceKind::Credentials,
            EventSourceKind::NovieHome,
            EventSourceKind::Unknown,
        ];
        for src in forbidden {
            assert_eq!(
                detect_harness_quests(on_cfg(), &opted_in_scope(7, src), &[], BASE_NOW),
                Err(QuestError::SensitiveSourceForbidden),
                "expected scope forbid for {src:?}"
            );
            // Even when scope is allowed and event is outside 14d window, forbidden event fails closed!
            let bad_event = ev(src, PatternOutcome::Success, "retry_step", "build_tool", 1)?;
            assert_eq!(
                detect_harness_quests(
                    on_cfg(),
                    &opted_in_scope(7, EventSourceKind::HarnessWorkflow),
                    &[bad_event],
                    BASE_NOW
                ),
                Err(QuestError::SensitiveSourceForbidden),
                "expected event forbid for {src:?}"
            );
        }
        // Unknown serde source maps to EventSourceKind::Unknown -> refused.
        let unk: EventSourceKind = serde_json::from_str("\"private_journal\"")
            .map_err(|_| QuestError::InvalidConfig)?;
        assert_eq!(unk, EventSourceKind::Unknown);
        assert!(!unk.is_allowed());
        Ok(())
    }

    #[test]
    fn safe_shape_token_blocks_raw_text_quotes_secrets_paths_and_sensitive_markers() {
        for good in [
            "tool_retry_timeout",
            "build-cache-miss",
            "search_zero_results",
            "step2_parse_error",
            "a",
        ] {
            assert!(
                SafeShapeToken::try_new(good).is_ok(),
                "expected accept for {good:?}"
            );
        }
        let too_long = "a".repeat(MAX_SHAPE_TOKEN_LEN + 1);
        for bad in [
            "",
            too_long.as_str(),
            "_leading_underscore",
            "-leading-dash",
            "UpperCase",
            "has space",
            "has\"quote",
            "has'quote",
            "user@example.com",
            "https://example.test",
            "/var/lib/foo",
            "a\\b",
            "a.b",
            "a:b",
            "bad\u{202E}token",
            "bad\u{200B}token",
            "sk-1234567890",
            "sk_test_1234",
            "ghp_abc123",
            "github_pat_123",
            "nvs_abc123",
            "xoxb-123",
            "akiaiosfodnn7example",
            "aizasy123",
            "api_key_leak",
            "my_secret_value",
            "user_password",
            "bearer_auth",
            "0123456789abcdef0123456789abcdef",
            "diary_entry_read",
            "notes_to_check",
            "novie_home_dir",
            "opencloud_drive",
            "private_time_log",
            "dreams_summary",
            "mail_inbox",
            "credentials_dump",
            // Tightened Slice 2 checks: UUIDs, split hex, embedded prefixes, folded markers.
            "550e8400-e29b-41d4-a716-446655440000",
            "0123456789abcdef_0123456789abcdef",
            "req_sk-1234567890",
            "tok_ghp_abc123",
            "ghs_abc123",
            "glpat-abc123",
            "email_retry",
            "gmail_sync",
            "private_note",
            "authtoken",
            "mysecret",
            "diary1",
            "novie1",
        ] {
            assert_eq!(
                SafeShapeToken::try_new(bad),
                Err(QuestError::InvalidShapeToken),
                "expected reject for {bad:?}"
            );
        }
        assert!(serde_json::from_str::<SafeShapeToken>("\"hello world\"").is_err());
        assert!(serde_json::from_str::<ToolPatternEvent>(
            r#"{"source":"harness_workflow","outcome":"failure","patternToken":"retry_step","toolClassToken":"build_tool","occurredAtMs":1,"rawText":"secret"}"#
        )
        .is_err());
    }

    #[test]
    fn detector_aggregates_window_thresholds_sorts_and_forbids_auto_apply(
    ) -> Result<(), QuestError> {
        let events = vec![
            // Below threshold: 2 successes only -> NOT emitted.
            ev(
                EventSourceKind::HarnessWorkflow,
                PatternOutcome::Success,
                "rare_ok",
                "search_tool",
                BASE_NOW - DAY_MS,
            )?,
            ev(
                EventSourceKind::HarnessWorkflow,
                PatternOutcome::Success,
                "rare_ok",
                "search_tool",
                BASE_NOW - 2 * DAY_MS,
            )?,
            // Outside 14d window -> excluded (would otherwise push rare_ok to 3!).
            ev(
                EventSourceKind::HarnessWorkflow,
                PatternOutcome::Success,
                "rare_ok",
                "search_tool",
                BASE_NOW - 15 * DAY_MS,
            )?,
            // Repeat threshold met (3 events, 0 failures, 1 retry) -> emitted second.
            ev(
                EventSourceKind::NonPrivateChat,
                PatternOutcome::Success,
                "repeat_three",
                "format_tool",
                BASE_NOW - 14 * DAY_MS, // exact 14d boundary included!
            )?,
            ev(
                EventSourceKind::NonPrivateChat,
                PatternOutcome::RetryNeeded,
                "repeat_three",
                "format_tool",
                BASE_NOW - 3 * DAY_MS,
            )?,
            ev(
                EventSourceKind::NonPrivateChat,
                PatternOutcome::Success,
                "repeat_three",
                "format_tool",
                BASE_NOW - DAY_MS,
            )?,
            // Failure threshold met (2 failures/timeouts) -> emitted FIRST!
            ev(
                EventSourceKind::HarnessWorkflow,
                PatternOutcome::Failure,
                "build_timeout",
                "compiler_tool",
                BASE_NOW - 2 * DAY_MS,
            )?,
            ev(
                EventSourceKind::HarnessWorkflow,
                PatternOutcome::Timeout,
                "build_timeout",
                "compiler_tool",
                BASE_NOW - DAY_MS,
            )?,
        ];

        let scope = opted_in_scope(14, EventSourceKind::HarnessWorkflow);
        let proposals = detect_harness_quests(on_cfg(), &scope, &events, BASE_NOW)?;
        assert_eq!(proposals.len(), 2);

        let p0 = proposals.first().ok_or(QuestError::InvalidConfig)?;
        let p1 = proposals.get(1).ok_or(QuestError::InvalidConfig)?;

        assert_eq!(p0.pattern_token.as_str(), "build_timeout");
        assert_eq!(p0.repeat_count, 2);
        assert_eq!(p0.failure_count, 2);
        assert_eq!(p0.retry_count, 0);
        assert_eq!(p0.window_days, 14);
        assert!(!p0.auto_apply_allowed);
        assert!(p0.novie_notified_required);
        assert!(p0.local_novie_planned_only);
        assert!(p0.cloud_plan_brief_sanitized);

        assert_eq!(p1.pattern_token.as_str(), "repeat_three");
        assert_eq!(p1.repeat_count, 3);
        assert_eq!(p1.failure_count, 0);
        assert_eq!(p1.retry_count, 1);
        assert!(!p1.auto_apply_allowed);
        assert!(p1.novie_notified_required);
        assert!(p1.local_novie_planned_only);
        assert!(p1.cloud_plan_brief_sanitized);

        // Future timestamp fails closed.
        let future_ev = ev(
            EventSourceKind::HarnessWorkflow,
            PatternOutcome::Success,
            "future_step",
            "build_tool",
            BASE_NOW + 1,
        )?;
        assert_eq!(
            detect_harness_quests(on_cfg(), &scope, &[future_ev], BASE_NOW),
            Err(QuestError::InvalidTimestamp)
        );

        // TooManyEvents fails closed.
        let mut many = Vec::with_capacity(MAX_EVENTS + 1);
        for _ in 0..=MAX_EVENTS {
            many.push(ev(
                EventSourceKind::HarnessWorkflow,
                PatternOutcome::Success,
                "bulk_step",
                "build_tool",
                BASE_NOW,
            )?);
        }
        assert_eq!(
            detect_harness_quests(on_cfg(), &scope, &many, BASE_NOW),
            Err(QuestError::TooManyEvents)
        );
        Ok(())
    }
}
