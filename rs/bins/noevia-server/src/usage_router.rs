//! Pure deterministic usage routing, burn-rate pacing decision engine, authoritative
//! server-owned quota snapshot store, and fail-closed Axum handler layer
//! (Goal Items 47w & 47k Slices 1–2).
//!
//! Strictly OFF by default (`NOEVIA_USAGE_ROUTER` unset or empty) and NOT wired to any live
//! route. Pure overflow-safe `u64` basis-point (`0..=10_000`) logic: zero floats, zero network
//! calls, zero `std::fs`, zero `std::process::Command`, zero plan/credit/account mutations.
//! Note: distinct from `autorouter::usage_router` used by `usage_router_routes.rs`.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use axum::routing::any;
use axum::Router;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use server_auth::{Credential, Identity, Role};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Environment switch enabling the usage router decision engine (unset or empty = OFF).
pub const USAGE_ROUTER_ENV: &str = "NOEVIA_USAGE_ROUTER";

/// Basis-point scale (`10_000` bps = `100.00%`).
pub const BPS_SCALE: u64 = 10_000;

/// Hard weekly stop for Claude (`99.00%` — never route once reached).
pub const CLAUDE_HARD_STOP_BPS: u64 = 9_900;

/// Local-first capability threshold (`75.00%` = `6/8` T0).
pub const LOCAL_FIRST_THRESHOLD_BPS: u64 = 7_500;

/// Deterministic score bonus awarded to healthy local models meeting `LOCAL_FIRST_THRESHOLD_BPS`.
pub const LOCAL_FIRST_BONUS_BPS: u64 = 2_500;

/// Deterministic penalty applied to cloud models projected to burn past `10_000 - reserve_bps`.
pub const PACING_PENALTY_BPS: u64 = 3_000;

/// Hard bounds on inputs.
pub const MAX_CANDIDATES: usize = 64;
pub const MAX_MODEL_ID_LEN: usize = 128;
pub const MAX_USAGE_ROUTER_REQUEST_BYTES: usize = 32 * 1024;
pub const RETRY_AFTER_SECONDS: &str = "60";

/// Security headers stamped on EVERY usage-router handler response.
pub const USAGE_ROUTER_CACHE_CONTROL: &str = "no-store";
pub const USAGE_ROUTER_X_CONTENT_TYPE_OPTIONS: &str = "nosniff";
pub const USAGE_ROUTER_X_FRAME_OPTIONS: &str = "DENY";
pub const USAGE_ROUTER_CSP: &str = "default-src 'none'; frame-ancestors 'none'";
pub const USAGE_ROUTER_REFERRER_POLICY: &str = "no-referrer";

/// Feature flag configuration (strictly OFF by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UsageRouterConfig {
    pub enabled: bool,
}

impl UsageRouterConfig {
    fn parse_value(val: Option<&str>) -> Result<Self, UsageRouteError> {
        match val {
            None | Some("") => Ok(Self { enabled: false }),
            Some("1") => Ok(Self { enabled: true }),
            Some(_) => Err(UsageRouteError::InvalidConfig),
        }
    }

    /// Parse `NOEVIA_USAGE_ROUTER` via a lookup closure.
    /// Unset or `""` -> OFF (`enabled: false`); `"1"` -> ON; anything else -> fail closed.
    pub fn from_lookup<F>(get: &F) -> Result<Self, UsageRouteError>
    where
        F: Fn(&str) -> Option<String>,
    {
        Self::parse_value(get(USAGE_ROUTER_ENV).as_deref())
    }

    pub fn from_env() -> Result<Self, UsageRouteError> {
        match std::env::var_os(USAGE_ROUTER_ENV) {
            None => Self::parse_value(None),
            Some(os_val) => {
                let s = os_val.to_str().ok_or(UsageRouteError::InvalidConfig)?;
                Self::parse_value(Some(s))
            }
        }
    }
}

/// Structured fail-closed error returned by the usage router.
/// Never echoes raw environment values or credentials.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageRouteError {
    InvalidConfig,
    Disabled,
    NoCandidates,
    TooManyCandidates,
    DuplicateCandidate,
    InvalidModelId,
    InvalidQuota,
    NovieConsentRequired,
    CloudForbiddenForSensitiveScope,
    ClaudeHardStop,
    ClaudeBlockedForCodingRole,
    NoEligibleCandidate,
    StatePoisoned,
}

impl UsageRouteError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::Disabled => "disabled",
            Self::NoCandidates => "no_candidates",
            Self::TooManyCandidates => "too_many_candidates",
            Self::DuplicateCandidate => "duplicate_candidate",
            Self::InvalidModelId => "invalid_model_id",
            Self::InvalidQuota => "invalid_quota",
            Self::NovieConsentRequired => "novie_consent_required",
            Self::CloudForbiddenForSensitiveScope => "cloud_forbidden_for_sensitive_scope",
            Self::ClaudeHardStop => "claude_hard_stop",
            Self::ClaudeBlockedForCodingRole => "claude_blocked_for_coding_role",
            Self::NoEligibleCandidate => "no_eligible_candidate",
            Self::StatePoisoned => "state_poisoned",
        }
    }
}

impl fmt::Display for UsageRouteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for UsageRouteError {}

/// Data sensitivity classification governing the hard local-only privacy boundary.
/// Unknown values deserialize to `Unknown`, which fails closed as local-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataSensitivity {
    Public,
    Internal,
    Diary,
    PrivateHome,
    Mail,
    Dreams,
    Credentials,
    #[serde(other)]
    Unknown,
}

impl DataSensitivity {
    /// Returns `true` when cloud providers are strictly forbidden.
    pub const fn requires_local_only(self) -> bool {
        matches!(
            self,
            Self::Diary
                | Self::PrivateHome
                | Self::Mail
                | Self::Dreams
                | Self::Credentials
                | Self::Unknown
        )
    }
}

/// Model provider class. Unknown values fail closed as cloud.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Local,
    Gemini,
    Codex,
    Claude,
    OtherCloud,
    #[serde(other)]
    UnknownCloud,
}

impl ProviderKind {
    pub const fn is_cloud(self) -> bool {
        !matches!(self, Self::Local)
    }

    pub const fn is_claude(self) -> bool {
        matches!(self, Self::Claude)
    }

    const fn tie_order(self) -> u8 {
        match self {
            Self::Local => 0,
            Self::Gemini => 1,
            Self::Codex => 2,
            Self::OtherCloud => 3,
            Self::Claude => 4,
            Self::UnknownCloud => 5,
        }
    }
}

/// Task role used for capability routing and Claude coding-role restrictions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskRole {
    GeneralChat,
    CodeBuilder,
    CodeReviewer,
    SecurityAudit,
    CouncilSeat,
    Research,
    Summarization,
}

impl TaskRole {
    pub const fn is_coding_role(self) -> bool {
        matches!(
            self,
            Self::CodeBuilder | Self::CodeReviewer | Self::SecurityAudit
        )
    }
}

/// Resulting privacy/preference target recorded in [`RouteDecision`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteTarget {
    LocalOnly,
    LocalPreferred,
    CloudAllowed,
}

/// Reason a candidate was excluded from routing selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    Unhealthy,
    CloudForbiddenForSensitiveScope,
    ClaudeBlockedForCodingRole,
    ClaudeHardStop,
    StaleQuota,
    QuotaExhausted,
}

/// Basis-point quota and burn-rate snapshot for one candidate provider.
/// `reset_credits_available` and `paid_extra_enabled` are accepted for schema visibility
/// but ALWAYS ignored ("no resets / no paid extra").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderQuotaSnapshot {
    pub window_used_bps: u64,
    pub window_elapsed_bps: u64,
    pub weekly_used_bps: u64,
    pub reserve_bps: u64,
    pub stale: bool,
    pub reset_credits_available: bool,
    pub paid_extra_enabled: bool,
}

/// One candidate model evaluated by [`select_route`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteCandidate {
    pub model_id: String,
    pub provider: ProviderKind,
    pub capability_score_bps: u64,
    pub quota: ProviderQuotaSnapshot,
    pub healthy: bool,
}

/// Routing decision request evaluated by [`select_route`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteRequest {
    pub role: TaskRole,
    pub sensitivity: DataSensitivity,
    pub targets_novie_live_runtime: bool,
    pub candidates: Vec<RouteCandidate>,
}

/// Audit entry explaining why a candidate was excluded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedCandidate {
    pub model_id: String,
    pub provider: ProviderKind,
    pub reason: SkipReason,
}

/// Pure deterministic routing decision returned by [`select_route`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteDecision {
    pub model_id: String,
    pub provider: ProviderKind,
    pub target: RouteTarget,
    pub score_bps: u64,
    pub capability_score_bps: u64,
    pub headroom_bps: u64,
    pub projected_burn_bps: u64,
    pub local_first_bonus_bps: u64,
    pub pacing_penalty_bps: u64,
    pub pacing_deferred: bool,
    pub paid_extra_allowed: bool,
    pub reset_credits_used: bool,
    pub skipped: Vec<SkippedCandidate>,
}

fn is_valid_model_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= MAX_MODEL_ID_LEN
        && raw.trim() == raw
        && raw.is_ascii()
        && raw
            .bytes()
            .all(|b| (0x21..=0x7E).contains(&b))
}

fn validate_candidate_bounds(c: &RouteCandidate) -> Result<(), UsageRouteError> {
    if !is_valid_model_id(&c.model_id) {
        return Err(UsageRouteError::InvalidModelId);
    }
    let q = c.quota;
    if c.capability_score_bps > BPS_SCALE
        || q.window_used_bps > BPS_SCALE
        || q.window_elapsed_bps > BPS_SCALE
        || q.weekly_used_bps > BPS_SCALE
        || q.reserve_bps >= BPS_SCALE
    {
        return Err(UsageRouteError::InvalidQuota);
    }
    Ok(())
}

/// Exact overflow-safe integer cross-multiplication check for pacing overflow:
/// `window_used_bps * 10_000 > (10_000 - reserve_bps) * window_elapsed_bps`.
/// Eliminates sub-bps floor rounding inherent in `compute_projected_burn_bps`.
pub fn is_over_pacing(
    window_used_bps: u64,
    window_elapsed_bps: u64,
    reserve_bps: u64,
) -> Option<bool> {
    if window_used_bps > BPS_SCALE || window_elapsed_bps > BPS_SCALE || reserve_bps >= BPS_SCALE {
        return None;
    }
    let budget_bps = BPS_SCALE.saturating_sub(reserve_bps);
    if window_elapsed_bps == 0 {
        return Some(window_used_bps > 0);
    }
    let lhs = window_used_bps.checked_mul(BPS_SCALE)?;
    let rhs = budget_bps.checked_mul(window_elapsed_bps)?;
    Some(lhs > rhs)
}

/// Compute overflow-safe projected end-of-window burn in basis points.
/// Returns `None` if inputs exceed `BPS_SCALE`.
/// When `window_elapsed_bps == 0`: returns `Some(0)` if `window_used_bps == 0`, else `Some(u64::MAX)`.
pub fn compute_projected_burn_bps(window_used_bps: u64, window_elapsed_bps: u64) -> Option<u64> {
    if window_used_bps > BPS_SCALE || window_elapsed_bps > BPS_SCALE {
        return None;
    }
    if window_elapsed_bps == 0 {
        return Some(if window_used_bps == 0 { 0 } else { u64::MAX });
    }
    // `window_used_bps <= 10_000`, so `checked_mul(10_000)` <= `100_000_000`.
    window_used_bps
        .checked_mul(BPS_SCALE)
        .and_then(|num| num.checked_div(window_elapsed_bps))
}

struct ScoredCandidate<'a> {
    candidate: &'a RouteCandidate,
    score_bps: u64,
    headroom_bps: u64,
    projected_burn_bps: u64,
    local_first_bonus_bps: u64,
    pacing_penalty_bps: u64,
    pacing_deferred: bool,
}

/// Deterministically select the best eligible model for `req`.
/// Pure in-memory decision logic: zero network calls, zero plan/credit/account mutations.
pub fn select_route(
    config: UsageRouterConfig,
    req: &RouteRequest,
) -> Result<RouteDecision, UsageRouteError> {
    if !config.enabled {
        return Err(UsageRouteError::Disabled);
    }
    // Never silently swap Novie's live runtime model.
    if req.targets_novie_live_runtime {
        return Err(UsageRouteError::NovieConsentRequired);
    }
    if req.candidates.is_empty() {
        return Err(UsageRouteError::NoCandidates);
    }
    if req.candidates.len() > MAX_CANDIDATES {
        return Err(UsageRouteError::TooManyCandidates);
    }

    let mut seen: HashSet<(ProviderKind, &str)> = HashSet::with_capacity(req.candidates.len());
    for c in &req.candidates {
        validate_candidate_bounds(c)?;
        if !seen.insert((c.provider, c.model_id.as_str())) {
            return Err(UsageRouteError::DuplicateCandidate);
        }
    }

    let local_only = req.sensitivity.requires_local_only();
    let coding_role = req.role.is_coding_role();
    let mut eligible: Vec<ScoredCandidate<'_>> = Vec::with_capacity(req.candidates.len());
    let mut skipped: Vec<SkippedCandidate> = Vec::new();

    for c in &req.candidates {
        let q = c.quota;
        if c.provider.is_cloud() && local_only {
            skipped.push(SkippedCandidate {
                model_id: c.model_id.clone(),
                provider: c.provider,
                reason: SkipReason::CloudForbiddenForSensitiveScope,
            });
            continue;
        }
        if c.provider.is_claude() && coding_role {
            skipped.push(SkippedCandidate {
                model_id: c.model_id.clone(),
                provider: c.provider,
                reason: SkipReason::ClaudeBlockedForCodingRole,
            });
            continue;
        }
        if c.provider.is_claude() && q.weekly_used_bps >= CLAUDE_HARD_STOP_BPS {
            skipped.push(SkippedCandidate {
                model_id: c.model_id.clone(),
                provider: c.provider,
                reason: SkipReason::ClaudeHardStop,
            });
            continue;
        }
        if !c.healthy {
            skipped.push(SkippedCandidate {
                model_id: c.model_id.clone(),
                provider: c.provider,
                reason: SkipReason::Unhealthy,
            });
            continue;
        }

        let budget_bps = BPS_SCALE.saturating_sub(q.reserve_bps);
        if c.provider.is_cloud() {
            if q.stale {
                skipped.push(SkippedCandidate {
                    model_id: c.model_id.clone(),
                    provider: c.provider,
                    reason: SkipReason::StaleQuota,
                });
                continue;
            }
            if q.window_used_bps >= budget_bps || q.weekly_used_bps >= budget_bps {
                skipped.push(SkippedCandidate {
                    model_id: c.model_id.clone(),
                    provider: c.provider,
                    reason: SkipReason::QuotaExhausted,
                });
                continue;
            }
        }

        let projected_burn_bps = if c.provider.is_cloud() {
            compute_projected_burn_bps(q.window_used_bps, q.window_elapsed_bps)
                .ok_or(UsageRouteError::InvalidQuota)?
        } else {
            0
        };
        let headroom_bps = if c.provider.is_cloud() {
            budget_bps.saturating_sub(q.window_used_bps.max(q.weekly_used_bps))
        } else {
            BPS_SCALE
        };
        let pacing_deferred = if c.provider.is_cloud() {
            is_over_pacing(q.window_used_bps, q.window_elapsed_bps, q.reserve_bps)
                .ok_or(UsageRouteError::InvalidQuota)?
        } else {
            false
        };
        let pacing_penalty_bps = if pacing_deferred {
            PACING_PENALTY_BPS
        } else {
            0
        };
        let local_first_bonus_bps =
            if !c.provider.is_cloud() && c.capability_score_bps >= LOCAL_FIRST_THRESHOLD_BPS {
                LOCAL_FIRST_BONUS_BPS
            } else {
                0
            };

        let headroom_contrib = headroom_bps / 4; // 0..=2_500
        let score_bps = c
            .capability_score_bps
            .saturating_add(headroom_contrib)
            .saturating_add(local_first_bonus_bps)
            .saturating_sub(pacing_penalty_bps);

        eligible.push(ScoredCandidate {
            candidate: c,
            score_bps,
            headroom_bps,
            projected_burn_bps,
            local_first_bonus_bps,
            pacing_penalty_bps,
            pacing_deferred,
        });
    }

    skipped.sort_by(|a, b| {
        a.provider
            .tie_order()
            .cmp(&b.provider.tie_order())
            .then_with(|| a.model_id.cmp(&b.model_id))
    });

    eligible.sort_by(|a, b| {
        b.score_bps
            .cmp(&a.score_bps)
            .then_with(|| {
                a.candidate
                    .provider
                    .tie_order()
                    .cmp(&b.candidate.provider.tie_order())
            })
            .then_with(|| b.candidate.capability_score_bps.cmp(&a.candidate.capability_score_bps))
            .then_with(|| b.headroom_bps.cmp(&a.headroom_bps))
            .then_with(|| a.candidate.model_id.cmp(&b.candidate.model_id))
    });

    let Some(best) = eligible.into_iter().next() else {
        if local_only
            && skipped
                .iter()
                .any(|s| s.reason == SkipReason::CloudForbiddenForSensitiveScope)
        {
            return Err(UsageRouteError::CloudForbiddenForSensitiveScope);
        }
        if !skipped.is_empty() && skipped.iter().all(|s| s.reason == SkipReason::ClaudeHardStop) {
            return Err(UsageRouteError::ClaudeHardStop);
        }
        if !skipped.is_empty()
            && skipped
                .iter()
                .all(|s| s.reason == SkipReason::ClaudeBlockedForCodingRole)
        {
            return Err(UsageRouteError::ClaudeBlockedForCodingRole);
        }
        return Err(UsageRouteError::NoEligibleCandidate);
    };

    let target = if local_only {
        RouteTarget::LocalOnly
    } else if !best.candidate.provider.is_cloud()
        && best.candidate.capability_score_bps >= LOCAL_FIRST_THRESHOLD_BPS
    {
        RouteTarget::LocalPreferred
    } else {
        RouteTarget::CloudAllowed
    };

    Ok(RouteDecision {
        model_id: best.candidate.model_id.clone(),
        provider: best.candidate.provider,
        target,
        score_bps: best.score_bps,
        capability_score_bps: best.candidate.capability_score_bps,
        headroom_bps: best.headroom_bps,
        projected_burn_bps: best.projected_burn_bps,
        local_first_bonus_bps: best.local_first_bonus_bps,
        pacing_penalty_bps: best.pacing_penalty_bps,
        pacing_deferred: best.pacing_deferred,
        paid_extra_allowed: false,
        reset_credits_used: false,
        skipped,
    })
}

/// Authoritative server clock returning epoch milliseconds (never supplied by HTTP clients).
pub type RoutingClock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// Default production server clock backed by [`SystemTime::now`].
/// Fails closed to `u64::MAX` on impossible overflow/skew so cloud quotas report stale.
pub fn system_clock_ms() -> RoutingClock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| u64::try_from(d.as_millis()).ok())
            .unwrap_or(u64::MAX)
    })
}

/// Server-owned candidate model specification registered in [`QuotaSnapshotStore`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerCandidateSpec {
    pub model_id: String,
    pub provider: ProviderKind,
    pub capability_score_bps: u64,
    pub healthy: bool,
}

struct StoredProviderQuota {
    snapshot: ProviderQuotaSnapshot,
    observed_at_ms: u64,
    max_age_ms: u64,
}

impl StoredProviderQuota {
    fn effective_snapshot(&self, now_ms: u64) -> ProviderQuotaSnapshot {
        let mut snap = self.snapshot;
        if now_ms == u64::MAX
            || now_ms < self.observed_at_ms
            || now_ms.saturating_sub(self.observed_at_ms) > self.max_age_ms
        {
            snap.stale = true;
        }
        snap
    }
}

/// Redacted provider quota status returned by `GET /quota-status`.
/// Never contains credentials, tokens, account IDs, or raw timestamps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactedProviderQuotaStatus {
    pub provider: ProviderKind,
    pub window_headroom_bps: u64,
    pub weekly_headroom_bps: u64,
    pub projected_burn_bps: u64,
    pub pacing_deferred: bool,
    pub claude_hard_stop_active: bool,
    pub stale: bool,
    pub paid_extra_allowed: bool,
    pub reset_credits_used: bool,
}

#[derive(Default)]
struct QuotaSnapshotStoreInner {
    models: Vec<ServerCandidateSpec>,
    quotas: HashMap<ProviderKind, StoredProviderQuota>,
}

fn zero_quota(stale: bool) -> ProviderQuotaSnapshot {
    ProviderQuotaSnapshot {
        window_used_bps: 0,
        window_elapsed_bps: 0,
        weekly_used_bps: 0,
        reserve_bps: 0,
        stale,
        reset_credits_available: false,
        paid_extra_enabled: false,
    }
}

fn validate_quota_snapshot(q: ProviderQuotaSnapshot) -> Result<(), UsageRouteError> {
    if q.window_used_bps > BPS_SCALE
        || q.window_elapsed_bps > BPS_SCALE
        || q.weekly_used_bps > BPS_SCALE
        || q.reserve_bps >= BPS_SCALE
    {
        return Err(UsageRouteError::InvalidQuota);
    }
    Ok(())
}

/// Authoritative server-owned store of candidate models and provider quota snapshots.
/// HTTP clients can never supply or override quota percentages, capabilities, or timestamps.
#[derive(Clone, Default)]
pub struct QuotaSnapshotStore(Arc<Mutex<QuotaSnapshotStoreInner>>);

impl QuotaSnapshotStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn replace_models(&self, models: Vec<ServerCandidateSpec>) -> Result<(), UsageRouteError> {
        if models.len() > MAX_CANDIDATES {
            return Err(UsageRouteError::TooManyCandidates);
        }
        let mut seen: HashSet<(ProviderKind, &str)> = HashSet::with_capacity(models.len());
        for m in &models {
            if !is_valid_model_id(&m.model_id) {
                return Err(UsageRouteError::InvalidModelId);
            }
            if m.capability_score_bps > BPS_SCALE {
                return Err(UsageRouteError::InvalidQuota);
            }
            if !seen.insert((m.provider, m.model_id.as_str())) {
                return Err(UsageRouteError::DuplicateCandidate);
            }
        }
        let mut guard = self.0.lock().map_err(|_| UsageRouteError::StatePoisoned)?;
        guard.models = models;
        Ok(())
    }

    pub fn upsert_quota(
        &self,
        provider: ProviderKind,
        snapshot: ProviderQuotaSnapshot,
        observed_at_ms: u64,
        max_age_ms: u64,
    ) -> Result<(), UsageRouteError> {
        validate_quota_snapshot(snapshot)?;
        if max_age_ms == 0 {
            return Err(UsageRouteError::InvalidQuota);
        }
        let mut guard = self.0.lock().map_err(|_| UsageRouteError::StatePoisoned)?;
        guard.quotas.insert(
            provider,
            StoredProviderQuota {
                snapshot,
                observed_at_ms,
                max_age_ms,
            },
        );
        Ok(())
    }

    fn resolve_candidates(
        &self,
        model_ids: Option<&[String]>,
        now_ms: u64,
    ) -> Result<Vec<RouteCandidate>, UsageRouteError> {
        let guard = self.0.lock().map_err(|_| UsageRouteError::StatePoisoned)?;
        let selected: Vec<&ServerCandidateSpec> = match model_ids {
            None => guard.models.iter().collect(),
            Some(ids) => {
                if ids.is_empty() {
                    return Err(UsageRouteError::NoCandidates);
                }
                if ids.len() > MAX_CANDIDATES {
                    return Err(UsageRouteError::TooManyCandidates);
                }
                let mut seen_ids = HashSet::with_capacity(ids.len());
                let mut out = Vec::with_capacity(ids.len());
                for id in ids {
                    if !is_valid_model_id(id) {
                        return Err(UsageRouteError::InvalidModelId);
                    }
                    if !seen_ids.insert(id.as_str()) {
                        return Err(UsageRouteError::DuplicateCandidate);
                    }
                    let matched: Vec<&ServerCandidateSpec> =
                        guard.models.iter().filter(|m| m.model_id == *id).collect();
                    if matched.is_empty() {
                        return Err(UsageRouteError::NoCandidates);
                    }
                    out.extend(matched);
                }
                out
            }
        };

        let mut candidates = Vec::with_capacity(selected.len());
        for spec in selected {
            let quota = match guard.quotas.get(&spec.provider) {
                Some(stored) => stored.effective_snapshot(now_ms),
                None => zero_quota(spec.provider.is_cloud()),
            };
            candidates.push(RouteCandidate {
                model_id: spec.model_id.clone(),
                provider: spec.provider,
                capability_score_bps: spec.capability_score_bps,
                quota,
                healthy: spec.healthy,
            });
        }
        Ok(candidates)
    }

    fn redacted_status_rows(
        &self,
        now_ms: u64,
    ) -> Result<Vec<RedactedProviderQuotaStatus>, UsageRouteError> {
        let guard = self.0.lock().map_err(|_| UsageRouteError::StatePoisoned)?;
        let mut rows = Vec::with_capacity(guard.quotas.len());
        for (&provider, stored) in &guard.quotas {
            let eff = stored.effective_snapshot(now_ms);
            let budget_bps = BPS_SCALE.saturating_sub(eff.reserve_bps);
            let window_headroom_bps = budget_bps.saturating_sub(eff.window_used_bps);
            let weekly_headroom_bps = budget_bps.saturating_sub(eff.weekly_used_bps);
            let projected_burn_bps =
                compute_projected_burn_bps(eff.window_used_bps, eff.window_elapsed_bps)
                    .unwrap_or(u64::MAX);
            let pacing_deferred =
                is_over_pacing(eff.window_used_bps, eff.window_elapsed_bps, eff.reserve_bps)
                    .unwrap_or(true);
            let claude_hard_stop_active =
                provider.is_claude() && eff.weekly_used_bps >= CLAUDE_HARD_STOP_BPS;
            rows.push(RedactedProviderQuotaStatus {
                provider,
                window_headroom_bps,
                weekly_headroom_bps,
                projected_burn_bps,
                pacing_deferred,
                claude_hard_stop_active,
                stale: eff.stale,
                paid_extra_allowed: false,
                reset_credits_used: false,
            });
        }
        rows.sort_by_key(|r| r.provider.tie_order());
        Ok(rows)
    }
}

/// Session authenticator and authorization hook for [`usage_router_http_router`].
pub trait UsageRouterAuth: Send + Sync {
    /// Extract verified identity from request headers (`401` if missing/invalid).
    fn authenticate(&self, headers: &HeaderMap) -> Result<Identity, StatusCode>;

    /// Fail-closed authorization predicate for authenticated owner browser sessions.
    fn is_authorized(&self, identity: &Identity) -> bool {
        !identity.user.disabled
            && identity.user.role == Role::Admin
            && identity.account_role == Role::Admin
    }
}

/// Authoritative shared state for [`usage_router_http_router`]
/// (NOT mounted to any live server route yet).
#[derive(Clone)]
pub struct UsageRouterHttpState {
    pub config: UsageRouterConfig,
    /// Exact canonical lowercase HTTPS origin permitted on `GET` and `POST` requests.
    pub expected_origin: String,
    pub auth: Arc<dyn UsageRouterAuth>,
    /// Authoritative server-owned model & provider quota snapshot store.
    pub store: QuotaSnapshotStore,
    /// Authoritative server clock for quota freshness checks.
    pub clock: RoutingClock,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct QuotaStatusHttpResponse {
    providers: Vec<RedactedProviderQuotaStatus>,
    paid_extra_allowed: bool,
    reset_credits_used: bool,
}

#[derive(Serialize)]
struct UsageRouterErrorBody<'a> {
    error: &'a str,
}

fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(USAGE_ROUTER_CACHE_CONTROL),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static(USAGE_ROUTER_X_CONTENT_TYPE_OPTIONS),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static(USAGE_ROUTER_X_FRAME_OPTIONS),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(USAGE_ROUTER_CSP),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static(USAGE_ROUTER_REFERRER_POLICY),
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
    let body_bytes = serde_json::to_vec(&UsageRouterErrorBody { error: code })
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

fn service_unavailable(code: &'static str) -> Response<Body> {
    let mut res = error_response(StatusCode::SERVICE_UNAVAILABLE, code);
    res.headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static(RETRY_AFTER_SECONDS));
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
    state: &UsageRouterHttpState,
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
    let raw_body =
        match axum::body::to_bytes(req.into_body(), MAX_USAGE_ROUTER_REQUEST_BYTES).await {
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

struct SelectRouteHttpRequest {
    role: TaskRole,
    sensitivity: DataSensitivity,
    targets_novie_live_runtime: bool,
    model_ids: Option<Vec<String>>,
}

impl<'de> Deserialize<'de> for SelectRouteHttpRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "role",
            "sensitivity",
            "targetsNovieLiveRuntime",
            "modelIds",
        ];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = SelectRouteHttpRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a strict JSON object with role, sensitivity, targetsNovieLiveRuntime, and optional modelIds",
                )
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut role: Option<TaskRole> = None;
                let mut sensitivity: Option<DataSensitivity> = None;
                let mut targets_novie_live_runtime: Option<bool> = None;
                let mut model_ids_seen = false;
                let mut model_ids: Option<Vec<String>> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "role" => {
                            if role.is_some() {
                                return Err(de::Error::duplicate_field("role"));
                            }
                            role = Some(map.next_value()?);
                        }
                        "sensitivity" => {
                            if sensitivity.is_some() {
                                return Err(de::Error::duplicate_field("sensitivity"));
                            }
                            sensitivity = Some(map.next_value()?);
                        }
                        "targetsNovieLiveRuntime" => {
                            if targets_novie_live_runtime.is_some() {
                                return Err(de::Error::duplicate_field("targetsNovieLiveRuntime"));
                            }
                            targets_novie_live_runtime = Some(map.next_value()?);
                        }
                        "modelIds" => {
                            if model_ids_seen {
                                return Err(de::Error::duplicate_field("modelIds"));
                            }
                            model_ids_seen = true;
                            model_ids = map.next_value()?;
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(SelectRouteHttpRequest {
                    role: role.ok_or_else(|| de::Error::missing_field("role"))?,
                    sensitivity: sensitivity
                        .ok_or_else(|| de::Error::missing_field("sensitivity"))?,
                    targets_novie_live_runtime: targets_novie_live_runtime
                        .ok_or_else(|| de::Error::missing_field("targetsNovieLiveRuntime"))?,
                    model_ids,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

fn map_route_error(err: UsageRouteError) -> Response<Body> {
    match err {
        UsageRouteError::Disabled => error_response(StatusCode::NOT_FOUND, err.code()),
        UsageRouteError::CloudForbiddenForSensitiveScope
        | UsageRouteError::NovieConsentRequired
        | UsageRouteError::ClaudeBlockedForCodingRole => {
            error_response(StatusCode::FORBIDDEN, err.code())
        }
        UsageRouteError::NoEligibleCandidate | UsageRouteError::ClaudeHardStop => {
            service_unavailable(err.code())
        }
        UsageRouteError::TooManyCandidates => {
            error_response(StatusCode::UNPROCESSABLE_ENTITY, err.code())
        }
        UsageRouteError::StatePoisoned => {
            error_response(StatusCode::INTERNAL_SERVER_ERROR, err.code())
        }
        UsageRouteError::InvalidConfig
        | UsageRouteError::NoCandidates
        | UsageRouteError::DuplicateCandidate
        | UsageRouteError::InvalidModelId
        | UsageRouteError::InvalidQuota => error_response(StatusCode::BAD_REQUEST, err.code()),
    }
}

/// `GET /quota-status`: returns redacted server-owned provider quota headroom and hard-stop
/// flags (zero credentials, tokens, account IDs, or raw timestamps).
/// Strictly OFF by default (`404` + security headers before touching method/auth).
pub async fn serve_quota_status(
    State(state): State<UsageRouterHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::GET {
        return method_not_allowed("GET");
    }
    if let Err(res) = authenticate_and_check_origin_and_csrf(&state, req.headers(), false) {
        return *res;
    }
    let now_ms = (state.clock)();
    match state.store.redacted_status_rows(now_ms) {
        Ok(providers) => json_response(
            StatusCode::OK,
            &QuotaStatusHttpResponse {
                providers,
                paid_extra_allowed: false,
                reset_credits_used: false,
            },
        ),
        Err(err) => map_route_error(err),
    }
}

/// `POST /select-route`: selects a model strictly against the server-owned
/// [`QuotaSnapshotStore`] and [`RoutingClock`]. Client-supplied quota snapshots, timestamps,
/// `paidExtraAllowed`, or `resetCreditsUsed` fields are rejected (`400`).
/// Strictly OFF by default (`404` + security headers before touching method/auth/body).
pub async fn serve_select_route(
    State(state): State<UsageRouterHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::POST {
        return method_not_allowed("POST");
    }
    if let Err(res) = authenticate_and_check_origin_and_csrf(&state, req.headers(), true) {
        return *res;
    }
    let parsed: SelectRouteHttpRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };
    let now_ms = (state.clock)();
    let candidates = match state
        .store
        .resolve_candidates(parsed.model_ids.as_deref(), now_ms)
    {
        Ok(c) => c,
        Err(err) => return map_route_error(err),
    };
    let route_req = RouteRequest {
        role: parsed.role,
        sensitivity: parsed.sensitivity,
        targets_novie_live_runtime: parsed.targets_novie_live_runtime,
        candidates,
    };
    match select_route(state.config, &route_req) {
        Ok(decision) => json_response(StatusCode::OK, &decision),
        Err(err) => map_route_error(err),
    }
}

async fn serve_usage_router_not_found() -> Response<Body> {
    error_response(StatusCode::NOT_FOUND, "not_found")
}

/// Build the fail-closed usage-router Axum [`Router`]
/// (NOT wired to any live server route yet).
pub fn usage_router_http_router(state: UsageRouterHttpState) -> Router {
    Router::new()
        .route("/select-route", any(serve_select_route))
        .route("/quota-status", any(serve_quota_status))
        .fallback(serve_usage_router_not_found)
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_cfg() -> UsageRouterConfig {
        UsageRouterConfig { enabled: true }
    }

    fn fresh_quota(used_bps: u64, elapsed_bps: u64, weekly_bps: u64, reserve_bps: u64) -> ProviderQuotaSnapshot {
        ProviderQuotaSnapshot {
            window_used_bps: used_bps,
            window_elapsed_bps: elapsed_bps,
            weekly_used_bps: weekly_bps,
            reserve_bps,
            stale: false,
            reset_credits_available: false,
            paid_extra_enabled: false,
        }
    }

    fn cand(
        id: &str,
        provider: ProviderKind,
        cap: u64,
        quota: ProviderQuotaSnapshot,
    ) -> RouteCandidate {
        RouteCandidate {
            model_id: id.to_owned(),
            provider,
            capability_score_bps: cap,
            quota,
            healthy: true,
        }
    }

    #[test]
    fn config_strictly_off_by_default_and_fails_closed() {
        assert!(!UsageRouterConfig::default().enabled);
        assert_eq!(
            UsageRouterConfig::from_lookup(&|_| None),
            Ok(UsageRouterConfig { enabled: false })
        );
        assert_eq!(
            UsageRouterConfig::from_lookup(&|_| Some(String::new())),
            Ok(UsageRouterConfig { enabled: false })
        );
        assert_eq!(
            UsageRouterConfig::from_lookup(&|_| Some("1".to_owned())),
            Ok(UsageRouterConfig { enabled: true })
        );
        for bad in ["0", "true", "yes", " 1", "1 "] {
            assert_eq!(
                UsageRouterConfig::from_lookup(&|_| Some(bad.to_owned())),
                Err(UsageRouteError::InvalidConfig)
            );
        }

        let req = RouteRequest {
            role: TaskRole::GeneralChat,
            sensitivity: DataSensitivity::Public,
            targets_novie_live_runtime: false,
            candidates: vec![cand("local-1", ProviderKind::Local, 8_000, fresh_quota(0, 0, 0, 0))],
        };
        assert_eq!(
            select_route(UsageRouterConfig::default(), &req),
            Err(UsageRouteError::Disabled)
        );
    }

    #[test]
    fn sensitive_scopes_force_local_only_and_forbid_cloud() -> Result<(), UsageRouteError> {
        for sens in [
            DataSensitivity::Diary,
            DataSensitivity::PrivateHome,
            DataSensitivity::Mail,
            DataSensitivity::Dreams,
            DataSensitivity::Credentials,
            DataSensitivity::Unknown,
        ] {
            let cloud_only = RouteRequest {
                role: TaskRole::GeneralChat,
                sensitivity: sens,
                targets_novie_live_runtime: false,
                candidates: vec![
                    cand("gemini-pro", ProviderKind::Gemini, 9_800, fresh_quota(1_000, 5_000, 1_000, 300)),
                    cand("codex-main", ProviderKind::Codex, 9_500, fresh_quota(1_000, 5_000, 1_000, 300)),
                ],
            };
            assert_eq!(
                select_route(on_cfg(), &cloud_only),
                Err(UsageRouteError::CloudForbiddenForSensitiveScope),
                "expected cloud forbidden for {sens:?}"
            );

            let with_local = RouteRequest {
                role: TaskRole::GeneralChat,
                sensitivity: sens,
                targets_novie_live_runtime: false,
                candidates: vec![
                    cand("gemini-pro", ProviderKind::Gemini, 9_900, fresh_quota(1_000, 5_000, 1_000, 300)),
                    cand("local-qwen", ProviderKind::Local, 6_000, fresh_quota(0, 0, 0, 0)),
                ],
            };
            let dec = select_route(on_cfg(), &with_local)?;
            assert_eq!(dec.provider, ProviderKind::Local);
            assert_eq!(dec.model_id, "local-qwen");
            assert_eq!(dec.target, RouteTarget::LocalOnly);
            assert!(!dec.paid_extra_allowed);
            assert!(!dec.reset_credits_used);
            assert_eq!(dec.skipped.len(), 1);
        }
        Ok(())
    }

    #[test]
    fn claude_hard_stop_99_and_coding_role_block_and_novie_live_runtime_refused(
    ) -> Result<(), UsageRouteError> {
        // Claude blocked for all coding roles regardless of remaining quota.
        for role in [
            TaskRole::CodeBuilder,
            TaskRole::CodeReviewer,
            TaskRole::SecurityAudit,
        ] {
            let req = RouteRequest {
                role,
                sensitivity: DataSensitivity::Public,
                targets_novie_live_runtime: false,
                candidates: vec![cand(
                    "claude-opus",
                    ProviderKind::Claude,
                    10_000,
                    fresh_quota(500, 5_000, 500, 100),
                )],
            };
            assert_eq!(
                select_route(on_cfg(), &req),
                Err(UsageRouteError::ClaudeBlockedForCodingRole)
            );
        }

        // Claude allowed as CouncilSeat below 99% weekly stop, blocked at >= 99% even with resets/paid extra.
        let council_ok = RouteRequest {
            role: TaskRole::CouncilSeat,
            sensitivity: DataSensitivity::Public,
            targets_novie_live_runtime: false,
            candidates: vec![cand(
                "claude-opus",
                ProviderKind::Claude,
                9_500,
                fresh_quota(5_000, 6_000, 9_899, 100),
            )],
        };
        let dec = select_route(on_cfg(), &council_ok)?;
        assert_eq!(dec.provider, ProviderKind::Claude);

        let mut at_stop = council_ok;
        if let Some(c) = at_stop.candidates.first_mut() {
            c.quota.weekly_used_bps = CLAUDE_HARD_STOP_BPS;
            c.quota.reset_credits_available = true;
            c.quota.paid_extra_enabled = true;
        }
        assert_eq!(
            select_route(on_cfg(), &at_stop),
            Err(UsageRouteError::ClaudeHardStop)
        );

        // targets_novie_live_runtime == true ALWAYS refuses silent swap.
        let live_swap = RouteRequest {
            role: TaskRole::GeneralChat,
            sensitivity: DataSensitivity::Public,
            targets_novie_live_runtime: true,
            candidates: vec![cand("local-new", ProviderKind::Local, 9_000, fresh_quota(0, 0, 0, 0))],
        };
        assert_eq!(
            select_route(on_cfg(), &live_swap),
            Err(UsageRouteError::NovieConsentRequired)
        );
        Ok(())
    }

    #[test]
    fn burn_rate_pacing_local_first_bonus_and_validation_bounds() -> Result<(), UsageRouteError> {
        // Projected burn math: 30% used at 20% elapsed -> 150% (15_000 bps).
        assert_eq!(compute_projected_burn_bps(3_000, 2_000), Some(15_000));
        assert_eq!(compute_projected_burn_bps(0, 0), Some(0));
        assert_eq!(compute_projected_burn_bps(100, 0), Some(u64::MAX));
        assert_eq!(compute_projected_burn_bps(10_001, 5_000), None);
        assert_eq!(compute_projected_burn_bps(1_000, 10_001), None);

        // Over-pacing Gemini (projected 150% > 97% budget) gets penalized so paced Codex wins!
        let pacing_req = RouteRequest {
            role: TaskRole::CodeBuilder,
            sensitivity: DataSensitivity::Internal,
            targets_novie_live_runtime: false,
            candidates: vec![
                cand("gemini-fast", ProviderKind::Gemini, 9_200, fresh_quota(3_000, 2_000, 3_000, 300)),
                cand("codex-paced", ProviderKind::Codex, 8_600, fresh_quota(2_000, 5_000, 2_000, 300)),
            ],
        };
        let p_dec = select_route(on_cfg(), &pacing_req)?;
        assert_eq!(p_dec.provider, ProviderKind::Codex);
        assert!(!p_dec.pacing_deferred);
        assert_eq!(p_dec.pacing_penalty_bps, 0);

        // Solo over-pacing cloud still selectable with pacing_deferred == true (if under hard reserve).
        let solo_pace = RouteRequest {
            role: TaskRole::Research,
            sensitivity: DataSensitivity::Public,
            targets_novie_live_runtime: false,
            candidates: vec![cand(
                "gemini-fast",
                ProviderKind::Gemini,
                9_000,
                fresh_quota(3_000, 2_000, 3_000, 300),
            )],
        };
        let s_dec = select_route(on_cfg(), &solo_pace)?;
        assert!(s_dec.pacing_deferred);
        assert_eq!(s_dec.pacing_penalty_bps, PACING_PENALTY_BPS);

        // Local-first bonus: local at 7500 (6/8 T0) beats cloud at 9500!
        let local_first = RouteRequest {
            role: TaskRole::CodeBuilder,
            sensitivity: DataSensitivity::Internal,
            targets_novie_live_runtime: false,
            candidates: vec![
                cand("gemini-pro", ProviderKind::Gemini, 9_500, fresh_quota(2_000, 5_000, 2_000, 300)),
                cand("local-coder", ProviderKind::Local, LOCAL_FIRST_THRESHOLD_BPS, fresh_quota(0, 0, 0, 0)),
            ],
        };
        let lf_dec = select_route(on_cfg(), &local_first)?;
        assert_eq!(lf_dec.provider, ProviderKind::Local);
        assert_eq!(lf_dec.target, RouteTarget::LocalPreferred);
        assert_eq!(lf_dec.local_first_bonus_bps, LOCAL_FIRST_BONUS_BPS);

        // Cloud tie-breaker at 10_000 vs local 7_500 (equal total 12_500) still chooses Local!
        let tie_req = RouteRequest {
            role: TaskRole::Research,
            sensitivity: DataSensitivity::Public,
            targets_novie_live_runtime: false,
            candidates: vec![
                cand("gemini-max", ProviderKind::Gemini, 10_000, fresh_quota(0, 5_000, 0, 0)),
                cand("local-t0", ProviderKind::Local, LOCAL_FIRST_THRESHOLD_BPS, fresh_quota(0, 0, 0, 0)),
            ],
        };
        let tie_dec = select_route(on_cfg(), &tie_req)?;
        assert_eq!(tie_dec.provider, ProviderKind::Local);

        // Reset credits & paid extra NEVER bypass reserve exhaustion.
        let mut exhausted = fresh_quota(9_700, 9_000, 5_000, 300);
        exhausted.reset_credits_available = true;
        exhausted.paid_extra_enabled = true;
        let ex_req = RouteRequest {
            role: TaskRole::Research,
            sensitivity: DataSensitivity::Public,
            targets_novie_live_runtime: false,
            candidates: vec![cand("gemini-ex", ProviderKind::Gemini, 9_500, exhausted)],
        };
        assert_eq!(
            select_route(on_cfg(), &ex_req),
            Err(UsageRouteError::NoEligibleCandidate)
        );

        // Stale cloud quota fails closed.
        let mut stale_q = fresh_quota(1_000, 5_000, 1_000, 300);
        stale_q.stale = true;
        let stale_req = RouteRequest {
            role: TaskRole::Research,
            sensitivity: DataSensitivity::Public,
            targets_novie_live_runtime: false,
            candidates: vec![cand("gemini-stale", ProviderKind::Gemini, 9_500, stale_q)],
        };
        assert_eq!(
            select_route(on_cfg(), &stale_req),
            Err(UsageRouteError::NoEligibleCandidate)
        );

        // Invalid BPS bounds fail closed.
        for bad_cand in [
            cand("bad-cap", ProviderKind::Gemini, 10_001, fresh_quota(0, 0, 0, 0)),
            cand("bad-used", ProviderKind::Gemini, 5_000, fresh_quota(10_001, 5_000, 0, 0)),
            cand("bad-elap", ProviderKind::Gemini, 5_000, fresh_quota(0, 10_001, 0, 0)),
            cand("bad-week", ProviderKind::Gemini, 5_000, fresh_quota(0, 0, 10_001, 0)),
            cand("bad-resv", ProviderKind::Gemini, 5_000, fresh_quota(0, 0, 0, 10_000)),
        ] {
            let bad_req = RouteRequest {
                role: TaskRole::GeneralChat,
                sensitivity: DataSensitivity::Public,
                targets_novie_live_runtime: false,
                candidates: vec![bad_cand],
            };
            assert_eq!(
                select_route(on_cfg(), &bad_req),
                Err(UsageRouteError::InvalidQuota)
            );
        }

        // Duplicate candidate, empty candidates, TooManyCandidates, invalid model ID, serde deny_unknown_fields.
        let dup_req = RouteRequest {
            role: TaskRole::GeneralChat,
            sensitivity: DataSensitivity::Public,
            targets_novie_live_runtime: false,
            candidates: vec![
                cand("same-id", ProviderKind::Gemini, 8_000, fresh_quota(0, 0, 0, 0)),
                cand("same-id", ProviderKind::Gemini, 9_000, fresh_quota(0, 0, 0, 0)),
            ],
        };
        assert_eq!(
            select_route(on_cfg(), &dup_req),
            Err(UsageRouteError::DuplicateCandidate)
        );
        assert_eq!(
            select_route(
                on_cfg(),
                &RouteRequest {
                    role: TaskRole::GeneralChat,
                    sensitivity: DataSensitivity::Public,
                    targets_novie_live_runtime: false,
                    candidates: vec![],
                }
            ),
            Err(UsageRouteError::NoCandidates)
        );
        let too_many: Vec<RouteCandidate> = (0..=MAX_CANDIDATES)
            .map(|i| cand(&format!("m-{i}"), ProviderKind::Local, 5_000, fresh_quota(0, 0, 0, 0)))
            .collect();
        assert_eq!(
            select_route(
                on_cfg(),
                &RouteRequest {
                    role: TaskRole::GeneralChat,
                    sensitivity: DataSensitivity::Public,
                    targets_novie_live_runtime: false,
                    candidates: too_many,
                }
            ),
            Err(UsageRouteError::TooManyCandidates)
        );
        assert_eq!(
            select_route(
                on_cfg(),
                &RouteRequest {
                    role: TaskRole::GeneralChat,
                    sensitivity: DataSensitivity::Public,
                    targets_novie_live_runtime: false,
                    candidates: vec![cand("bad id", ProviderKind::Local, 5_000, fresh_quota(0, 0, 0, 0))],
                }
            ),
            Err(UsageRouteError::InvalidModelId)
        );
        assert!(serde_json::from_str::<RouteRequest>(
            r#"{"role":"general_chat","sensitivity":"public","targetsNovieLiveRuntime":false,"candidates":[],"extra":1}"#
        )
        .is_err());

        // Sub-bps floor-rounding pacing check (exact cross-multiplication catches 9699/9998 > 9700/10000).
        assert_eq!(compute_projected_burn_bps(9_699, 9_998), Some(9_700));
        assert_eq!(is_over_pacing(9_699, 9_998, 300), Some(true));
        let sub_bps_req = RouteRequest {
            role: TaskRole::Research,
            sensitivity: DataSensitivity::Public,
            targets_novie_live_runtime: false,
            candidates: vec![cand(
                "gemini-sub-bps",
                ProviderKind::Gemini,
                9_000,
                fresh_quota(9_699, 9_998, 5_000, 300),
            )],
        };
        assert!(select_route(on_cfg(), &sub_bps_req)?.pacing_deferred);

        // elapsed == 0 with used > 0 triggers pacing_deferred in select_route.
        let zero_elap_req = RouteRequest {
            role: TaskRole::Research,
            sensitivity: DataSensitivity::Public,
            targets_novie_live_runtime: false,
            candidates: vec![cand(
                "gemini-zero-elap",
                ProviderKind::Gemini,
                9_000,
                fresh_quota(100, 0, 100, 300),
            )],
        };
        assert!(select_route(on_cfg(), &zero_elap_req)?.pacing_deferred);

        // Non-Claude weekly_used_bps >= budget_bps exhausted.
        let weekly_ex_req = RouteRequest {
            role: TaskRole::Research,
            sensitivity: DataSensitivity::Public,
            targets_novie_live_runtime: false,
            candidates: vec![cand(
                "gemini-weekly-ex",
                ProviderKind::Gemini,
                9_000,
                fresh_quota(1_000, 5_000, 9_700, 300),
            )],
        };
        assert_eq!(
            select_route(on_cfg(), &weekly_ex_req),
            Err(UsageRouteError::NoEligibleCandidate)
        );

        // UnknownCloud refused under sensitive scope + #[serde(other)] fallback checks.
        let unk_sens: DataSensitivity = serde_json::from_str("\"top_secret\"")
            .map_err(|_| UsageRouteError::InvalidConfig)?;
        assert_eq!(unk_sens, DataSensitivity::Unknown);
        let unk_prov: ProviderKind = serde_json::from_str("\"mystery_cloud\"")
            .map_err(|_| UsageRouteError::InvalidConfig)?;
        assert_eq!(unk_prov, ProviderKind::UnknownCloud);
        assert_eq!(
            select_route(
                on_cfg(),
                &RouteRequest {
                    role: TaskRole::GeneralChat,
                    sensitivity: unk_sens,
                    targets_novie_live_runtime: false,
                    candidates: vec![cand(
                        "mystery-1",
                        unk_prov,
                        9_000,
                        fresh_quota(0, 5_000, 0, 0),
                    )],
                }
            ),
            Err(UsageRouteError::CloudForbiddenForSensitiveScope)
        );
        Ok(())
    }
}
