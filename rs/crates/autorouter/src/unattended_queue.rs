//! Waiting Line Step 2 — Unattended Queue Advancing (`H17`, **STRICTLY OFF BY DEFAULT**).
//!
//! Allows queued tasks to advance when all owner devices are closed using a scoped,
//! single-purpose, single-use, memory-only door unlock token (`queue:advance_next_only`),
//! while preserving every Step 1 (`H09`) waiting-line invariant and failing closed on every wall:
//!
//! 1. **Feature Flag OFF by Default:** `NOEVIA_UNATTENDED_QUEUE_ENABLED=1` required
//!    (`UnattendedQueueConfig::default().enabled == false`).
//! 2. **Round-End Invariant (Novie's word):** A queued task NEVER interrupts an active round;
//!    it advances ONLY on an explicit `RoundSignal::RoundEnded` signal (identical for every round)
//!    and always emits `when_free: true`.
//! 3. **Protected Hours (`PIC-2` Mirror):** ZERO advance during quiet hours, Novie's private time,
//!    or Novie's sleep hour.
//! 4. **Task & Queue Safety:** Diary-tainted tasks refused (`DiaryTainted`); unapproved cloud
//!    tasks refused (`CloudApprovalRequired`); command approvals NEVER auto-approved
//!    (`CommandApprovalRequired`); active holder or prior failure halts the line (Step 1 parity).
//! 5. **Scoped Single-Use Token & Stop Fence:** HMAC-SHA256 (RFC 2104 over workspace `sha2`,
//!    constant-time MAC verification), strict TTL cap `<= 24h`, `scope == queue:advance_next_only`,
//!    `max_advances == 1`, exact `{user_id, queue_id, task_id}` binding, atomic single-use nonce
//!    consume (replay-proof), and immediate revocation on owner Stop, Novie pause, or session lock.
//! 6. **Audit Hygiene:** `AdvanceAuditRecord` records IDs, timestamps, and `when_free: true` only —
//!    NEVER task words, Diary text, private-hour reasons, or token secrets.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Environment variable required (`== "1"`) to enable unattended queue advancing.
/// Default is strictly OFF (`false`).
pub const UNATTENDED_QUEUE_ENV_VAR: &str = "NOEVIA_UNATTENDED_QUEUE_ENABLED";

/// Strict upper bound on scoped advance token lifetime: 24 hours in milliseconds.
pub const MAX_TOKEN_TTL_MS: u64 = 24 * 60 * 60 * 1000;

/// Maximum queued tasks per user, matching Step 1 (`tasks.rs` `LINE = 20`).
pub const MAX_QUEUE_LEN: usize = 20;

/// Minimum length in bytes for the in-memory HMAC signing key.
pub const MIN_SIGNING_KEY_LEN: usize = 16;

/// Canonical wire scope string for unattended single-task advancing.
pub const SCOPE_ADVANCE_NEXT_ONLY: &str = "queue:advance_next_only";

/// Domain separation prefix for HMAC-SHA256 token authentication.
const TOKEN_MAC_DOMAIN: &[u8] = b"noevia.h17.unattended_queue.v1";

/// Configuration for unattended queue advancing (`H17`).
///
/// **Strictly OFF by default** (`enabled: false`). Even when compiled in,
/// nothing executes unless `NOEVIA_UNATTENDED_QUEUE_ENABLED=1` is explicitly configured
/// after Security Monday + owner YES + Novie YES.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnattendedQueueConfig {
    /// Master feature flag (`NOEVIA_UNATTENDED_QUEUE_ENABLED=1`). Default: `false`.
    pub enabled: bool,
    /// Maximum allowed token TTL in milliseconds (clamped to [`MAX_TOKEN_TTL_MS`]).
    pub max_ttl_ms: u64,
    /// Maximum waiting-line length (matching Step 1 `LINE = 20`).
    pub max_queue_len: usize,
}

impl Default for UnattendedQueueConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            max_ttl_ms: MAX_TOKEN_TTL_MS,
            max_queue_len: MAX_QUEUE_LEN,
        }
    }
}

impl UnattendedQueueConfig {
    /// Construct configuration from a raw environment variable value.
    ///
    /// Fail-closed: ONLY the exact string `"1"` enables the feature.
    /// `None`, `""`, `"0"`, `"true"`, `"yes"`, or any other value keeps `enabled = false`.
    #[must_use]
    pub fn from_env_value(raw: Option<&str>) -> Self {
        let enabled = matches!(raw.map(str::trim), Some("1"));
        Self {
            enabled,
            ..Self::default()
        }
    }

    /// Construct configuration from the process environment (`NOEVIA_UNATTENDED_QUEUE_ENABLED`).
    #[must_use]
    pub fn from_env() -> Self {
        let raw = std::env::var(UNATTENDED_QUEUE_ENV_VAR).ok();
        Self::from_env_value(raw.as_deref())
    }

    /// Effective TTL cap, guaranteed never to exceed [`MAX_TOKEN_TTL_MS`] (24h).
    #[must_use]
    pub const fn effective_max_ttl_ms(&self) -> u64 {
        if self.max_ttl_ms == 0 || self.max_ttl_ms > MAX_TOKEN_TTL_MS {
            MAX_TOKEN_TTL_MS
        } else {
            self.max_ttl_ms
        }
    }
}

/// Strictly closed scope enum for scoped door unlock tokens.
///
/// Only [`TokenScope::AdvanceNextQueuedOnly`] is valid for unattended queue advancing.
/// Every other capability (Diary, settings, command approval, secrets, arbitrary routes)
/// is explicitly ungrantable through this mechanism.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TokenScope {
    /// Sole permitted scope: `"queue:advance_next_only"`.
    #[serde(rename = "queue:advance_next_only")]
    AdvanceNextQueuedOnly,
    /// Forbidden: Diary reads are never reachable via an unattended queue token.
    #[serde(rename = "diary:read")]
    DiaryRead,
    /// Forbidden: settings mutations are never reachable via an unattended queue token.
    #[serde(rename = "settings:write")]
    SettingsWrite,
    /// Forbidden: command Allow cards require a live human browser tap (§22 guard).
    #[serde(rename = "approval:allow")]
    ApprovalAllow,
    /// Forbidden: passkeys, secrets, and cloud key vault are never reachable.
    #[serde(rename = "secrets:vault")]
    SecretsVault,
    /// Forbidden: arbitrary routes are never reachable.
    #[serde(rename = "route:arbitrary")]
    ArbitraryRoute,
    /// Forward-compatible fail-closed unknown scope.
    #[serde(other)]
    Unknown,
}

impl TokenScope {
    /// Canonical wire string for this scope.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AdvanceNextQueuedOnly => SCOPE_ADVANCE_NEXT_ONLY,
            Self::DiaryRead => "diary:read",
            Self::SettingsWrite => "settings:write",
            Self::ApprovalAllow => "approval:allow",
            Self::SecretsVault => "secrets:vault",
            Self::ArbitraryRoute => "route:arbitrary",
            Self::Unknown => "unknown",
        }
    }

    /// Returns `true` ONLY for the single permitted advance-next scope.
    #[must_use]
    pub const fn is_advance_only(self) -> bool {
        matches!(self, Self::AdvanceNextQueuedOnly)
    }
}

/// Queue task lifecycle states aligned with Step 1 (`tasks.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueTaskState {
    Queued,
    Running,
    Done,
    Stopped,
    Failed,
    NeedsYou,
    Checking,
}

/// Explicit signal describing whether Novie's current round has ended.
///
/// Mirrors Novie's binding word: *"a task from the line waits until her round ends,
/// the same for every round."*
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RoundSignal {
    /// A round is currently active — queued tasks MUST wait.
    Active,
    /// The round has explicitly ended — eligible to evaluate the next queued task.
    RoundEnded {
        round_id: String,
        ended_at_ms: u64,
    },
    /// Round state could not be confirmed — fail closed (do not advance).
    Unknown,
}

/// Protected-time flags blocking unattended advancing (mirroring `PIC-2` & quiet hours).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProtectedHoursState {
    pub quiet_hours_active: bool,
    pub novie_private_time: bool,
    pub novie_sleep_hour: bool,
}

/// Reason a queue or user's pending unattended tokens were revoked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevocationReason {
    OwnerStop,
    NoviePause,
    SessionLockedOrSignedOut,
    FailureHalt,
    QueueEmptied,
}

/// Metadata for the next candidate task in the waiting line.
///
/// Contains identifiers and safety flags ONLY — never raw Diary contents or secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedTaskDescriptor {
    pub user_id: String,
    pub queue_id: String,
    pub task_id: String,
    /// Enqueue-fixed idempotency key from Step 1 (`message_id`).
    pub message_id: String,
    pub state: QueueTaskState,
    /// True if this task or its conversation touched Diary (hard-refused).
    pub diary_tainted: bool,
    /// True if executing this task would send data to a cloud provider.
    pub requires_cloud: bool,
    /// True only if cloud routing for this task was explicitly approved under Fault 2 rules.
    pub cloud_explicitly_approved: bool,
    /// True if starting/continuing this task requires a command Allow approval card.
    pub requires_command_approval: bool,
}

/// Claims bound into a single-use [`ScopedAdvanceToken`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedAdvanceTokenClaims {
    pub scope: TokenScope,
    pub user_id: String,
    pub queue_id: String,
    pub task_id: String,
    pub nonce: String,
    pub max_advances: u32,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
}

impl ScopedAdvanceTokenClaims {
    /// Produce canonical, unambiguous length-prefixed bytes for MAC computation.
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(192);
        buf.extend_from_slice(TOKEN_MAC_DOMAIN);
        push_len_prefixed(&mut buf, self.scope.as_str().as_bytes());
        push_len_prefixed(&mut buf, self.user_id.as_bytes());
        push_len_prefixed(&mut buf, self.queue_id.as_bytes());
        push_len_prefixed(&mut buf, self.task_id.as_bytes());
        push_len_prefixed(&mut buf, self.nonce.as_bytes());
        buf.extend_from_slice(&self.max_advances.to_be_bytes());
        buf.extend_from_slice(&self.issued_at_ms.to_be_bytes());
        buf.extend_from_slice(&self.expires_at_ms.to_be_bytes());
        buf
    }
}

/// Scoped, single-purpose, single-use door unlock token bound to one queued task.
///
/// Sealed with HMAC-SHA256 (`mac`) and verified in constant time. Memory-only by policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedAdvanceToken {
    pub claims: ScopedAdvanceTokenClaims,
    pub mac: [u8; 32],
}

impl ScopedAdvanceToken {
    /// Mint a new single-use scoped advance token enforcing strict scope, TTL cap (`<= 24h`),
    /// `max_advances == 1`, non-empty bindings, and signing key length.
    pub fn mint(
        signing_key: &[u8],
        claims: ScopedAdvanceTokenClaims,
        config: &UnattendedQueueConfig,
    ) -> Result<Self, AdvanceRefusal> {
        if signing_key.len() < MIN_SIGNING_KEY_LEN {
            return Err(AdvanceRefusal::InvalidTokenParameters);
        }
        if !claims.scope.is_advance_only() {
            return Err(AdvanceRefusal::TokenWrongScope);
        }
        if claims.max_advances != 1 {
            return Err(AdvanceRefusal::TokenInvalidMaxAdvances);
        }
        if claims.user_id.trim().is_empty()
            || claims.queue_id.trim().is_empty()
            || claims.task_id.trim().is_empty()
            || claims.nonce.trim().is_empty()
        {
            return Err(AdvanceRefusal::InvalidTokenParameters);
        }
        validate_ttl(claims.issued_at_ms, claims.expires_at_ms, config)?;

        let payload = claims.canonical_bytes();
        let mac = hmac_sha256(signing_key, &payload);
        Ok(Self { claims, mac })
    }

    /// Constant-time HMAC-SHA256 verification of the token MAC against `signing_key`.
    #[must_use]
    pub fn verify_mac(&self, signing_key: &[u8]) -> bool {
        if signing_key.len() < MIN_SIGNING_KEY_LEN {
            return false;
        }
        let expected = hmac_sha256(signing_key, &self.claims.canonical_bytes());
        constant_time_eq(&self.mac, &expected)
    }
}

/// Closed set of fail-closed refusal reasons returned by [`UnattendedQueueAdvancer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdvanceRefusal {
    /// Feature flag `NOEVIA_UNATTENDED_QUEUE_ENABLED` is OFF (default).
    FeatureDisabled,
    /// An active round is in progress (or round state is unknown).
    RoundStillActive,
    /// Quiet hours, Novie private time, or Novie sleep hour (`PIC-2`) is active.
    NovieProtectedHour,
    /// Previous task failed; Step 1 rule halts line until owner presses "Start now".
    QueueHaltedByPriorFailure,
    /// Another task holds the line (`Running`, `NeedsYou`, or `Checking`).
    QueueBusyOrHolderActive,
    /// Candidate task is not in `Queued` state.
    TaskNotQueued,
    /// Diary-tainted task is hard-refused for unattended advance.
    DiaryTainted,
    /// Task requires cloud execution without explicit cloud approval.
    CloudApprovalRequired,
    /// Task requires command approval (`ApprovalCard` stays live human tap only).
    CommandApprovalRequired,
    /// No scoped advance token was supplied.
    TokenMissing,
    /// Token is outside its `[issued_at_ms, expires_at_ms)` validity window.
    TokenExpired,
    /// Token TTL exceeds the strict `<= 24h` cap (or `expires_at_ms <= issued_at_ms`).
    TokenTtlExceedsCap,
    /// Token scope is not `queue:advance_next_only`.
    TokenWrongScope,
    /// Token `max_advances` is not `1` (single-use required).
    TokenInvalidMaxAdvances,
    /// Token `{user_id, queue_id, task_id}` does not match the target queued task.
    TokenBindingMismatch,
    /// Token nonce was already consumed (replay attempt blocked).
    TokenAlreadyConsumed,
    /// Token was invalidated by owner Stop fence, Novie pause, or session lock/sign-out.
    StopFenceRevoked,
    /// Token MAC failed constant-time verification (tampered or wrong key).
    TokenInvalidMac,
    /// Malformed or incomplete token minting parameters.
    InvalidTokenParameters,
}

impl AdvanceRefusal {
    /// Stable canonical wire code for logs/metrics (never contains secrets or private reasons).
    #[must_use]
    pub const fn wire_code(self) -> &'static str {
        match self {
            Self::FeatureDisabled => "unattended_queue_disabled",
            Self::RoundStillActive => "round_still_active",
            Self::NovieProtectedHour => "novie_protected_hour",
            Self::QueueHaltedByPriorFailure => "queue_halted_by_prior_failure",
            Self::QueueBusyOrHolderActive => "queue_busy_or_holder_active",
            Self::TaskNotQueued => "task_not_queued",
            Self::DiaryTainted => "diary_tainted_refused",
            Self::CloudApprovalRequired => "cloud_unapproved_refused",
            Self::CommandApprovalRequired => "command_approval_required",
            Self::TokenMissing => "token_missing",
            Self::TokenExpired => "token_expired",
            Self::TokenTtlExceedsCap => "token_ttl_exceeds_cap",
            Self::TokenWrongScope => "token_wrong_scope",
            Self::TokenInvalidMaxAdvances => "token_invalid_max_advances",
            Self::TokenBindingMismatch => "token_binding_mismatch",
            Self::TokenAlreadyConsumed => "token_already_consumed",
            Self::StopFenceRevoked => "stop_fence_revoked",
            Self::TokenInvalidMac => "token_invalid_mac",
            Self::InvalidTokenParameters => "invalid_token_parameters",
        }
    }
}

/// Counts/IDs-only audit record emitted when an unattended advance succeeds.
///
/// Never contains task text, Diary data, token MACs, or private-hour state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdvanceAuditRecord {
    pub user_id: String,
    pub queue_id: String,
    pub task_id: String,
    pub message_id: String,
    pub consumed_nonce: String,
    pub round_id: String,
    /// Always `true`: unattended advances ALWAYS send `"when_free": true`.
    pub when_free: bool,
    pub advanced_at_ms: u64,
}

/// Successful decision returned after all 6 fail-closed walls pass and the nonce is atomically consumed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdvanceDecision {
    pub next_task_id: String,
    pub next_state: QueueTaskState,
    /// Always `true` for unattended queue advancing.
    pub when_free: bool,
    pub consumed_nonce: String,
    pub audit_record: AdvanceAuditRecord,
}

/// Input bundle for a single unattended queue advance evaluation.
#[derive(Debug, Clone)]
pub struct AdvanceRequest<'a> {
    pub token: Option<&'a ScopedAdvanceToken>,
    pub task: &'a QueuedTaskDescriptor,
    pub round_signal: &'a RoundSignal,
    pub protected_hours: ProtectedHoursState,
    /// Current line holder / last-task state from Step 1 `halts` semantics, if any.
    pub active_holder_state: Option<QueueTaskState>,
    pub now_ms: u64,
}

/// In-memory fail-closed advancer enforcing all 6 walls for Waiting Line Step 2 (`H17`).
#[derive(Debug)]
pub struct UnattendedQueueAdvancer {
    config: UnattendedQueueConfig,
    signing_key: [u8; 32],
    consumed_nonces: BTreeSet<String>,
    revoked_nonces: BTreeSet<String>,
    stop_fenced_queues: BTreeMap<String, RevocationReason>,
    revoked_users_before_ms: BTreeMap<String, u64>,
    active_nonces_by_queue: BTreeMap<String, BTreeSet<String>>,
}

impl Drop for UnattendedQueueAdvancer {
    fn drop(&mut self) {
        for byte in &mut self.signing_key {
            *byte = 0;
        }
    }
}

impl UnattendedQueueAdvancer {
    /// Create a new advancer holding its signing key strictly in volatile memory.
    #[must_use]
    pub fn new(config: UnattendedQueueConfig, signing_key: [u8; 32]) -> Self {
        Self {
            config,
            signing_key,
            consumed_nonces: BTreeSet::new(),
            revoked_nonces: BTreeSet::new(),
            stop_fenced_queues: BTreeMap::new(),
            revoked_users_before_ms: BTreeMap::new(),
            active_nonces_by_queue: BTreeMap::new(),
        }
    }

    /// Borrow the active configuration.
    #[must_use]
    pub const fn config(&self) -> &UnattendedQueueConfig {
        &self.config
    }

    /// Mint a scoped single-use advance token and register its nonce for Stop-fence revocation.
    pub fn mint_token(
        &mut self,
        claims: ScopedAdvanceTokenClaims,
    ) -> Result<ScopedAdvanceToken, AdvanceRefusal> {
        let token = ScopedAdvanceToken::mint(&self.signing_key, claims, &self.config)?;
        self.active_nonces_by_queue
            .entry(token.claims.queue_id.clone())
            .or_default()
            .insert(token.claims.nonce.clone());
        Ok(token)
    }

    /// Immediately revoke all pending tokens for `queue_id` (and for `user_id` on session-wide
    /// revocations) due to owner Stop, Novie pause, lock/sign-out, failure halt, or empty queue.
    pub fn revoke_for_stop_fence(
        &mut self,
        user_id: &str,
        queue_id: &str,
        now_ms: u64,
        reason: RevocationReason,
    ) {
        self.stop_fenced_queues.insert(queue_id.to_owned(), reason);
        if let Some(nonces) = self.active_nonces_by_queue.remove(queue_id) {
            for nonce in nonces {
                self.revoked_nonces.insert(nonce);
            }
        }
        if matches!(
            reason,
            RevocationReason::OwnerStop
                | RevocationReason::NoviePause
                | RevocationReason::SessionLockedOrSignedOut
        ) {
            let entry = self
                .revoked_users_before_ms
                .entry(user_id.to_owned())
                .or_insert(0);
            if now_ms > *entry {
                *entry = now_ms;
            }
        }
    }

    /// Revoke one specific nonce immediately.
    pub fn revoke_nonce(&mut self, nonce: &str) {
        self.revoked_nonces.insert(nonce.to_owned());
    }

    /// Clear a queue-level Stop fence after Sebastian explicitly resumes (e.g., presses "Start now").
    ///
    /// Previously revoked nonces remain permanently revoked and can NEVER be resurrected.
    pub fn clear_stop_fence_on_owner_resume(&mut self, queue_id: &str) {
        self.stop_fenced_queues.remove(queue_id);
    }

    /// Number of nonces atomically consumed so far.
    #[must_use]
    pub fn consumed_count(&self) -> usize {
        self.consumed_nonces.len()
    }

    /// Evaluate an unattended queue advance request against all 6 fail-closed walls.
    pub fn advance_next(
        &mut self,
        req: &AdvanceRequest<'_>,
    ) -> Result<AdvanceDecision, AdvanceRefusal> {
        // Wall 1: Strict default-OFF feature flag.
        if !is_unattended_queue_enabled(&self.config) {
            return Err(AdvanceRefusal::FeatureDisabled);
        }

        // Wall 2: Round-end invariant (Novie's word: waits until her round ends, same for every round).
        let round_id = match req.round_signal {
            RoundSignal::RoundEnded { round_id, .. } if !round_id.trim().is_empty() => {
                round_id.clone()
            }
            RoundSignal::RoundEnded { .. } | RoundSignal::Active | RoundSignal::Unknown => {
                return Err(AdvanceRefusal::RoundStillActive);
            }
        };

        // Wall 3: Quiet hours, Novie private time, and Novie sleep hour (PIC-2 mirror).
        if req.protected_hours.quiet_hours_active
            || req.protected_hours.novie_private_time
            || is_novie_sleep_hour_blocked(req.protected_hours)
        {
            return Err(AdvanceRefusal::NovieProtectedHour);
        }

        // Wall 4: Step 1 queue halts + Diary-taint + cloud approval + never-auto-approve commands.
        if let Some(holder) = req.active_holder_state {
            match holder {
                QueueTaskState::Failed => {
                    return Err(AdvanceRefusal::QueueHaltedByPriorFailure);
                }
                QueueTaskState::Running
                | QueueTaskState::NeedsYou
                | QueueTaskState::Checking => {
                    return Err(AdvanceRefusal::QueueBusyOrHolderActive);
                }
                QueueTaskState::Queued | QueueTaskState::Done | QueueTaskState::Stopped => {}
            }
        }
        if req.task.state != QueueTaskState::Queued {
            return Err(AdvanceRefusal::TaskNotQueued);
        }
        if req.task.diary_tainted {
            return Err(AdvanceRefusal::DiaryTainted);
        }
        if req.task.requires_cloud && !req.task.cloud_explicitly_approved {
            return Err(AdvanceRefusal::CloudApprovalRequired);
        }
        if req.task.requires_command_approval {
            return Err(AdvanceRefusal::CommandApprovalRequired);
        }

        // Wall 5: Scoped token presence, scope, TTL cap, constant-time MAC, binding,
        // Stop-fence revocation, expiry, and single-use replay guard.
        let token = req.token.ok_or(AdvanceRefusal::TokenMissing)?;

        if !token.claims.scope.is_advance_only() {
            return Err(AdvanceRefusal::TokenWrongScope);
        }
        if token.claims.max_advances != 1 {
            return Err(AdvanceRefusal::TokenInvalidMaxAdvances);
        }
        validate_ttl(
            token.claims.issued_at_ms,
            token.claims.expires_at_ms,
            &self.config,
        )?;
        if !token.verify_mac(&self.signing_key) {
            return Err(AdvanceRefusal::TokenInvalidMac);
        }
        if token.claims.user_id != req.task.user_id
            || token.claims.queue_id != req.task.queue_id
            || token.claims.task_id != req.task.task_id
        {
            return Err(AdvanceRefusal::TokenBindingMismatch);
        }

        let user_revoked = self
            .revoked_users_before_ms
            .get(&token.claims.user_id)
            .is_some_and(|cutoff| token.claims.issued_at_ms <= *cutoff);
        if self.stop_fenced_queues.contains_key(&token.claims.queue_id)
            || self.revoked_nonces.contains(&token.claims.nonce)
            || user_revoked
        {
            return Err(AdvanceRefusal::StopFenceRevoked);
        }

        if req.now_ms < token.claims.issued_at_ms || req.now_ms >= token.claims.expires_at_ms {
            return Err(AdvanceRefusal::TokenExpired);
        }

        if is_nonce_already_consumed(&self.consumed_nonces, &token.claims.nonce) {
            return Err(AdvanceRefusal::TokenAlreadyConsumed);
        }

        // Wall 6: Atomic single-use consume + emit `when_free: true` advance decision & clean audit.
        let consumed_nonce = token.claims.nonce.clone();
        self.consumed_nonces.insert(consumed_nonce.clone());
        if let Some(queue_nonces) = self.active_nonces_by_queue.get_mut(&token.claims.queue_id) {
            queue_nonces.remove(&consumed_nonce);
        }

        let audit_record = AdvanceAuditRecord {
            user_id: req.task.user_id.clone(),
            queue_id: req.task.queue_id.clone(),
            task_id: req.task.task_id.clone(),
            message_id: req.task.message_id.clone(),
            consumed_nonce: consumed_nonce.clone(),
            round_id,
            when_free: true,
            advanced_at_ms: req.now_ms,
        };

        Ok(AdvanceDecision {
            next_task_id: req.task.task_id.clone(),
            next_state: QueueTaskState::Running,
            when_free: true,
            consumed_nonce,
            audit_record,
        })
    }
}

/// Wall 1 predicate (feature-flag gate, default OFF).
const fn is_unattended_queue_enabled(config: &UnattendedQueueConfig) -> bool {
    config.enabled
}

/// Wall 3 predicate for Novie's sleep hour (`PIC-2` mirror).
const fn is_novie_sleep_hour_blocked(hours: ProtectedHoursState) -> bool {
    hours.novie_sleep_hour
}

/// Wall 5 predicate for single-use nonce replay detection.
fn is_nonce_already_consumed(consumed: &BTreeSet<String>, nonce: &str) -> bool {
    consumed.contains(nonce)
}

fn validate_ttl(
    issued_at_ms: u64,
    expires_at_ms: u64,
    config: &UnattendedQueueConfig,
) -> Result<(), AdvanceRefusal> {
    if expires_at_ms <= issued_at_ms {
        return Err(AdvanceRefusal::TokenTtlExceedsCap);
    }
    let ttl = expires_at_ms.saturating_sub(issued_at_ms);
    if ttl > config.effective_max_ttl_ms() || ttl > MAX_TOKEN_TTL_MS {
        return Err(AdvanceRefusal::TokenTtlExceedsCap);
    }
    Ok(())
}

fn push_len_prefixed(buf: &mut Vec<u8>, bytes: &[u8]) {
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(bytes);
}

/// RFC 2104 HMAC-SHA256 built directly on workspace `sha2::Sha256` (zero extra crate deps).
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK_LEN: usize = 64;
    let mut key_block = [0u8; BLOCK_LEN];
    if key.len() > BLOCK_LEN {
        let hashed = Sha256::digest(key);
        for (dst, src) in key_block.iter_mut().zip(hashed.iter()) {
            *dst = *src;
        }
    } else {
        for (dst, src) in key_block.iter_mut().zip(key.iter()) {
            *dst = *src;
        }
    }

    let mut o_key_pad = [0x5cu8; BLOCK_LEN];
    let mut i_key_pad = [0x36u8; BLOCK_LEN];
    for (o, k) in o_key_pad.iter_mut().zip(key_block.iter()) {
        *o ^= *k;
    }
    for (i, k) in i_key_pad.iter_mut().zip(key_block.iter()) {
        *i ^= *k;
    }

    let mut inner = Sha256::new();
    inner.update(i_key_pad);
    inner.update(message);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(o_key_pad);
    outer.update(inner_digest);
    let outer_digest = outer.finalize();

    let mut out = [0u8; 32];
    for (dst, src) in out.iter_mut().zip(outer_digest.iter()) {
        *dst = *src;
    }
    out
}

/// Constant-time 32-byte equality check (no early return on first differing byte).
fn constant_time_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    const TEST_KEY: [u8; 32] = [0xA7; 32];
    const ISSUED_AT: u64 = 1_767_196_800_000;
    const EXPIRES_AT: u64 = ISSUED_AT + 3_600_000; // +1h (well within 24h cap)
    const NOW_VALID: u64 = ISSUED_AT + 60_000;

    fn enabled_config() -> UnattendedQueueConfig {
        UnattendedQueueConfig {
            enabled: true,
            ..UnattendedQueueConfig::default()
        }
    }

    fn clean_task() -> QueuedTaskDescriptor {
        QueuedTaskDescriptor {
            user_id: "user-owner-1".to_owned(),
            queue_id: "queue-main-1".to_owned(),
            task_id: "task-001".to_owned(),
            message_id: "msg-write-001".to_owned(),
            state: QueueTaskState::Queued,
            diary_tainted: false,
            requires_cloud: false,
            cloud_explicitly_approved: false,
            requires_command_approval: false,
        }
    }

    fn valid_claims(nonce: &str) -> ScopedAdvanceTokenClaims {
        ScopedAdvanceTokenClaims {
            scope: TokenScope::AdvanceNextQueuedOnly,
            user_id: "user-owner-1".to_owned(),
            queue_id: "queue-main-1".to_owned(),
            task_id: "task-001".to_owned(),
            nonce: nonce.to_owned(),
            max_advances: 1,
            issued_at_ms: ISSUED_AT,
            expires_at_ms: EXPIRES_AT,
        }
    }

    fn ended_round() -> RoundSignal {
        RoundSignal::RoundEnded {
            round_id: "round-42".to_owned(),
            ended_at_ms: NOW_VALID - 1_000,
        }
    }

    fn to_hex(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            let _ = write!(&mut out, "{b:02x}");
        }
        out
    }

    #[test]
    fn hmac_sha256_matches_rfc4231_test_vector_2() {
        // RFC 4231 Section 4.3 Test Case 2:
        // Key  = "Jefe", Data = "what do ya want for nothing?"
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            to_hex(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn config_is_strictly_off_by_default_and_requires_exact_env_1() {
        let def = UnattendedQueueConfig::default();
        assert!(!def.enabled);
        assert_eq!(def.max_ttl_ms, MAX_TOKEN_TTL_MS);
        assert_eq!(def.max_queue_len, MAX_QUEUE_LEN);

        assert!(!UnattendedQueueConfig::from_env_value(None).enabled);
        assert!(!UnattendedQueueConfig::from_env_value(Some("")).enabled);
        assert!(!UnattendedQueueConfig::from_env_value(Some("0")).enabled);
        assert!(!UnattendedQueueConfig::from_env_value(Some("true")).enabled);
        assert!(!UnattendedQueueConfig::from_env_value(Some("yes")).enabled);
        assert!(UnattendedQueueConfig::from_env_value(Some("1")).enabled);
        assert!(UnattendedQueueConfig::from_env_value(Some(" 1 ")).enabled);
    }

    #[test]
    fn refuses_when_feature_flag_disabled_by_default() -> Result<(), String> {
        let mut advancer =
            UnattendedQueueAdvancer::new(UnattendedQueueConfig::default(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-disabled-1"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let task = clean_task();
        let round = ended_round();

        let res = advancer.advance_next(&AdvanceRequest {
            token: Some(&token),
            task: &task,
            round_signal: &round,
            protected_hours: ProtectedHoursState::default(),
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert_eq!(res, Err(AdvanceRefusal::FeatureDisabled));
        assert_eq!(
            AdvanceRefusal::FeatureDisabled.wire_code(),
            "unattended_queue_disabled"
        );
        assert_eq!(advancer.consumed_count(), 0);
        Ok(())
    }

    #[test]
    fn refuses_while_active_round_in_progress() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-active-round"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let task = clean_task();

        let res = advancer.advance_next(&AdvanceRequest {
            token: Some(&token),
            task: &task,
            round_signal: &RoundSignal::Active,
            protected_hours: ProtectedHoursState::default(),
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert_eq!(res, Err(AdvanceRefusal::RoundStillActive));
        assert_eq!(advancer.consumed_count(), 0);
        Ok(())
    }

    #[test]
    fn refuses_when_round_signal_unknown_or_empty_round_id() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-unknown-round"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let task = clean_task();

        let res_unknown = advancer.advance_next(&AdvanceRequest {
            token: Some(&token),
            task: &task,
            round_signal: &RoundSignal::Unknown,
            protected_hours: ProtectedHoursState::default(),
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert_eq!(res_unknown, Err(AdvanceRefusal::RoundStillActive));

        let empty_ended = RoundSignal::RoundEnded {
            round_id: "   ".to_owned(),
            ended_at_ms: NOW_VALID,
        };
        let res_empty = advancer.advance_next(&AdvanceRequest {
            token: Some(&token),
            task: &task,
            round_signal: &empty_ended,
            protected_hours: ProtectedHoursState::default(),
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert_eq!(res_empty, Err(AdvanceRefusal::RoundStillActive));
        assert_eq!(advancer.consumed_count(), 0);
        Ok(())
    }

    #[test]
    fn refuses_during_novie_private_time() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-private-time"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let task = clean_task();
        let round = ended_round();

        let res = advancer.advance_next(&AdvanceRequest {
            token: Some(&token),
            task: &task,
            round_signal: &round,
            protected_hours: ProtectedHoursState {
                quiet_hours_active: false,
                novie_private_time: true,
                novie_sleep_hour: false,
            },
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert_eq!(res, Err(AdvanceRefusal::NovieProtectedHour));
        assert_eq!(advancer.consumed_count(), 0);
        Ok(())
    }

    #[test]
    fn refuses_during_novie_sleep_hour() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-sleep-hour"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let task = clean_task();
        let round = ended_round();

        let res = advancer.advance_next(&AdvanceRequest {
            token: Some(&token),
            task: &task,
            round_signal: &round,
            protected_hours: ProtectedHoursState {
                quiet_hours_active: false,
                novie_private_time: false,
                novie_sleep_hour: true,
            },
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert_eq!(res, Err(AdvanceRefusal::NovieProtectedHour));
        assert_eq!(advancer.consumed_count(), 0);
        Ok(())
    }

    #[test]
    fn refuses_during_quiet_hours() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-quiet-hours"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let task = clean_task();
        let round = ended_round();

        let res = advancer.advance_next(&AdvanceRequest {
            token: Some(&token),
            task: &task,
            round_signal: &round,
            protected_hours: ProtectedHoursState {
                quiet_hours_active: true,
                novie_private_time: false,
                novie_sleep_hour: false,
            },
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert_eq!(res, Err(AdvanceRefusal::NovieProtectedHour));
        assert_eq!(advancer.consumed_count(), 0);
        Ok(())
    }

    #[test]
    fn refuses_diary_tainted_task() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-diary-tainted"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let mut task = clean_task();
        task.diary_tainted = true;
        let round = ended_round();

        let res = advancer.advance_next(&AdvanceRequest {
            token: Some(&token),
            task: &task,
            round_signal: &round,
            protected_hours: ProtectedHoursState::default(),
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert_eq!(res, Err(AdvanceRefusal::DiaryTainted));
        assert_eq!(
            AdvanceRefusal::DiaryTainted.wire_code(),
            "diary_tainted_refused"
        );
        assert_eq!(advancer.consumed_count(), 0);
        Ok(())
    }

    #[test]
    fn refuses_unapproved_cloud_task() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-cloud-unapproved"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let mut task = clean_task();
        task.requires_cloud = true;
        task.cloud_explicitly_approved = false;
        let round = ended_round();

        let res = advancer.advance_next(&AdvanceRequest {
            token: Some(&token),
            task: &task,
            round_signal: &round,
            protected_hours: ProtectedHoursState::default(),
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert_eq!(res, Err(AdvanceRefusal::CloudApprovalRequired));
        assert_eq!(
            AdvanceRefusal::CloudApprovalRequired.wire_code(),
            "cloud_unapproved_refused"
        );
        assert_eq!(advancer.consumed_count(), 0);
        Ok(())
    }

    #[test]
    fn refuses_task_requiring_command_approval() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-cmd-approval"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let mut task = clean_task();
        task.requires_command_approval = true;
        let round = ended_round();

        let res = advancer.advance_next(&AdvanceRequest {
            token: Some(&token),
            task: &task,
            round_signal: &round,
            protected_hours: ProtectedHoursState::default(),
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert_eq!(res, Err(AdvanceRefusal::CommandApprovalRequired));
        assert_eq!(advancer.consumed_count(), 0);
        Ok(())
    }

    #[test]
    fn refuses_when_prior_task_failed_or_holder_active_or_not_queued() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-step1-halts"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let task = clean_task();
        let round = ended_round();

        assert_eq!(
            advancer.advance_next(&AdvanceRequest {
                token: Some(&token),
                task: &task,
                round_signal: &round,
                protected_hours: ProtectedHoursState::default(),
                active_holder_state: Some(QueueTaskState::Failed),
                now_ms: NOW_VALID,
            }),
            Err(AdvanceRefusal::QueueHaltedByPriorFailure)
        );

        for active in [
            QueueTaskState::Running,
            QueueTaskState::NeedsYou,
            QueueTaskState::Checking,
        ] {
            assert_eq!(
                advancer.advance_next(&AdvanceRequest {
                    token: Some(&token),
                    task: &task,
                    round_signal: &round,
                    protected_hours: ProtectedHoursState::default(),
                    active_holder_state: Some(active),
                    now_ms: NOW_VALID,
                }),
                Err(AdvanceRefusal::QueueBusyOrHolderActive)
            );
        }

        let mut already_running = clean_task();
        already_running.state = QueueTaskState::Running;
        assert_eq!(
            advancer.advance_next(&AdvanceRequest {
                token: Some(&token),
                task: &already_running,
                round_signal: &round,
                protected_hours: ProtectedHoursState::default(),
                active_holder_state: None,
                now_ms: NOW_VALID,
            }),
            Err(AdvanceRefusal::TaskNotQueued)
        );
        assert_eq!(advancer.consumed_count(), 0);
        Ok(())
    }

    #[test]
    fn refuses_missing_token() {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let task = clean_task();
        let round = ended_round();

        let res = advancer.advance_next(&AdvanceRequest {
            token: None,
            task: &task,
            round_signal: &round,
            protected_hours: ProtectedHoursState::default(),
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert_eq!(res, Err(AdvanceRefusal::TokenMissing));
    }

    #[test]
    fn refuses_wrong_scope_at_mint_and_advance() {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let task = clean_task();
        let round = ended_round();

        for bad_scope in [
            TokenScope::DiaryRead,
            TokenScope::SettingsWrite,
            TokenScope::ApprovalAllow,
            TokenScope::SecretsVault,
            TokenScope::ArbitraryRoute,
            TokenScope::Unknown,
        ] {
            let mut claims = valid_claims("nonce-bad-scope");
            claims.scope = bad_scope;
            assert_eq!(
                advancer.mint_token(claims.clone()),
                Err(AdvanceRefusal::TokenWrongScope)
            );

            // Even if someone crafted a MAC directly for a forbidden scope, advance_next refuses it.
            let forged_mac = hmac_sha256(&TEST_KEY, &claims.canonical_bytes());
            let forged_token = ScopedAdvanceToken {
                claims,
                mac: forged_mac,
            };
            assert_eq!(
                advancer.advance_next(&AdvanceRequest {
                    token: Some(&forged_token),
                    task: &task,
                    round_signal: &round,
                    protected_hours: ProtectedHoursState::default(),
                    active_holder_state: None,
                    now_ms: NOW_VALID,
                }),
                Err(AdvanceRefusal::TokenWrongScope)
            );
        }
    }

    #[test]
    fn refuses_expired_and_over_24h_ttl_tokens() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let task = clean_task();
        let round = ended_round();

        // Over 24h TTL refused at mint.
        let mut over_ttl = valid_claims("nonce-over-ttl");
        over_ttl.expires_at_ms = ISSUED_AT + MAX_TOKEN_TTL_MS + 1;
        assert_eq!(
            advancer.mint_token(over_ttl),
            Err(AdvanceRefusal::TokenTtlExceedsCap)
        );

        // Zero / negative TTL refused at mint.
        let mut zero_ttl = valid_claims("nonce-zero-ttl");
        zero_ttl.expires_at_ms = ISSUED_AT;
        assert_eq!(
            advancer.mint_token(zero_ttl),
            Err(AdvanceRefusal::TokenTtlExceedsCap)
        );

        // Valid token rejected at or after expires_at_ms and before issued_at_ms.
        let token = advancer
            .mint_token(valid_claims("nonce-expiry-check"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;

        assert_eq!(
            advancer.advance_next(&AdvanceRequest {
                token: Some(&token),
                task: &task,
                round_signal: &round,
                protected_hours: ProtectedHoursState::default(),
                active_holder_state: None,
                now_ms: EXPIRES_AT,
            }),
            Err(AdvanceRefusal::TokenExpired)
        );
        assert_eq!(
            advancer.advance_next(&AdvanceRequest {
                token: Some(&token),
                task: &task,
                round_signal: &round,
                protected_hours: ProtectedHoursState::default(),
                active_holder_state: None,
                now_ms: ISSUED_AT - 1,
            }),
            Err(AdvanceRefusal::TokenExpired)
        );
        Ok(())
    }

    #[test]
    fn refuses_tampered_mac_and_binding_mismatch() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-tamper-check"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let task = clean_task();
        let round = ended_round();

        // Flip 1 bit in MAC -> TokenInvalidMac.
        let mut bad_mac = token.clone();
        if let Some(first) = bad_mac.mac.first_mut() {
            *first ^= 0x01;
        }
        assert_eq!(
            advancer.advance_next(&AdvanceRequest {
                token: Some(&bad_mac),
                task: &task,
                round_signal: &round,
                protected_hours: ProtectedHoursState::default(),
                active_holder_state: None,
                now_ms: NOW_VALID,
            }),
            Err(AdvanceRefusal::TokenInvalidMac)
        );

        // Mutate claim without updating MAC -> TokenInvalidMac.
        let mut mutated_claim = token.clone();
        mutated_claim.claims.task_id = "task-999".to_owned();
        assert_eq!(
            advancer.advance_next(&AdvanceRequest {
                token: Some(&mutated_claim),
                task: &task,
                round_signal: &round,
                protected_hours: ProtectedHoursState::default(),
                active_holder_state: None,
                now_ms: NOW_VALID,
            }),
            Err(AdvanceRefusal::TokenInvalidMac)
        );

        // Validly signed token for task-001 presented against task-002 -> TokenBindingMismatch.
        let mut other_task = clean_task();
        other_task.task_id = "task-002".to_owned();
        assert_eq!(
            advancer.advance_next(&AdvanceRequest {
                token: Some(&token),
                task: &other_task,
                round_signal: &round,
                protected_hours: ProtectedHoursState::default(),
                active_holder_state: None,
                now_ms: NOW_VALID,
            }),
            Err(AdvanceRefusal::TokenBindingMismatch)
        );
        Ok(())
    }

    #[test]
    fn refuses_replayed_single_use_token() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-single-use-1"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let task = clean_task();
        let round = ended_round();

        let first = advancer.advance_next(&AdvanceRequest {
            token: Some(&token),
            task: &task,
            round_signal: &round,
            protected_hours: ProtectedHoursState::default(),
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert!(first.is_ok(), "first presentation must succeed");

        // Exact replay of the same token MUST fail closed.
        let replay = advancer.advance_next(&AdvanceRequest {
            token: Some(&token),
            task: &task,
            round_signal: &round,
            protected_hours: ProtectedHoursState::default(),
            active_holder_state: None,
            now_ms: NOW_VALID + 100,
        });
        assert_eq!(replay, Err(AdvanceRefusal::TokenAlreadyConsumed));
        assert_eq!(advancer.consumed_count(), 1);
        Ok(())
    }

    #[test]
    fn refuses_after_owner_stop_and_novie_pause_revocation() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token_before_stop = advancer
            .mint_token(valid_claims("nonce-pre-stop"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let task = clean_task();
        let round = ended_round();

        // Owner presses Stop -> immediately revokes pending token.
        advancer.revoke_for_stop_fence(
            &task.user_id,
            &task.queue_id,
            NOW_VALID - 500,
            RevocationReason::OwnerStop,
        );

        assert_eq!(
            advancer.advance_next(&AdvanceRequest {
                token: Some(&token_before_stop),
                task: &task,
                round_signal: &round,
                protected_hours: ProtectedHoursState::default(),
                active_holder_state: None,
                now_ms: NOW_VALID,
            }),
            Err(AdvanceRefusal::StopFenceRevoked)
        );
        assert_eq!(
            AdvanceRefusal::StopFenceRevoked.wire_code(),
            "stop_fence_revoked"
        );

        // Even after owner clears the queue-level Stop fence, the previously revoked token stays dead.
        advancer.clear_stop_fence_on_owner_resume(&task.queue_id);
        assert_eq!(
            advancer.advance_next(&AdvanceRequest {
                token: Some(&token_before_stop),
                task: &task,
                round_signal: &round,
                protected_hours: ProtectedHoursState::default(),
                active_holder_state: None,
                now_ms: NOW_VALID,
            }),
            Err(AdvanceRefusal::StopFenceRevoked)
        );

        // A freshly minted token AFTER resume works until Novie pauses.
        let mut fresh_claims = valid_claims("nonce-post-resume");
        fresh_claims.issued_at_ms = NOW_VALID;
        fresh_claims.expires_at_ms = NOW_VALID + 60_000;
        let fresh_token = advancer
            .mint_token(fresh_claims)
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;

        advancer.revoke_for_stop_fence(
            &task.user_id,
            &task.queue_id,
            NOW_VALID + 10,
            RevocationReason::NoviePause,
        );
        assert_eq!(
            advancer.advance_next(&AdvanceRequest {
                token: Some(&fresh_token),
                task: &task,
                round_signal: &round,
                protected_hours: ProtectedHoursState::default(),
                active_holder_state: None,
                now_ms: NOW_VALID + 20,
            }),
            Err(AdvanceRefusal::StopFenceRevoked)
        );
        Ok(())
    }

    #[test]
    fn happy_path_atomic_advance_emits_when_free_and_audit() -> Result<(), String> {
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let token = advancer
            .mint_token(valid_claims("nonce-happy-1"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let mut task = clean_task();
        task.requires_cloud = true;
        task.cloud_explicitly_approved = true;
        let round = ended_round();

        let decision = advancer
            .advance_next(&AdvanceRequest {
                token: Some(&token),
                task: &task,
                round_signal: &round,
                protected_hours: ProtectedHoursState::default(),
                active_holder_state: Some(QueueTaskState::Done),
                now_ms: NOW_VALID,
            })
            .map_err(|e| format!("expected happy-path advance, got {e:?}"))?;

        assert_eq!(decision.next_task_id, "task-001");
        assert_eq!(decision.next_state, QueueTaskState::Running);
        assert!(decision.when_free);
        assert_eq!(decision.consumed_nonce, "nonce-happy-1");
        assert_eq!(decision.audit_record.user_id, "user-owner-1");
        assert_eq!(decision.audit_record.queue_id, "queue-main-1");
        assert_eq!(decision.audit_record.task_id, "task-001");
        assert_eq!(decision.audit_record.message_id, "msg-write-001");
        assert_eq!(decision.audit_record.round_id, "round-42");
        assert!(decision.audit_record.when_free);
        assert_eq!(decision.audit_record.advanced_at_ms, NOW_VALID);
        assert_eq!(advancer.consumed_count(), 1);
        Ok(())
    }

    #[test]
    fn mint_rejects_multi_advance_weak_key_and_empty_fields() {
        let cfg = enabled_config();

        // max_advances != 1 rejected.
        let mut multi = valid_claims("nonce-multi");
        multi.max_advances = 2;
        assert_eq!(
            ScopedAdvanceToken::mint(&TEST_KEY, multi, &cfg),
            Err(AdvanceRefusal::TokenInvalidMaxAdvances)
        );

        // Weak key (< 16 bytes) rejected.
        assert_eq!(
            ScopedAdvanceToken::mint(b"short-key", valid_claims("nonce-short-key"), &cfg),
            Err(AdvanceRefusal::InvalidTokenParameters)
        );

        // Empty nonce rejected.
        assert_eq!(
            ScopedAdvanceToken::mint(&TEST_KEY, valid_claims("   "), &cfg),
            Err(AdvanceRefusal::InvalidTokenParameters)
        );
    }

    #[test]
    fn revoke_single_nonce_and_unknown_wire_scope_fail_closed() -> Result<(), String> {
        // Unknown wire scope deserializes fail-closed to TokenScope::Unknown.
        let parsed: TokenScope = serde_json::from_str("\"admin:root\"")
            .map_err(|e| format!("expected unknown scope deserialize: {e}"))?;
        assert_eq!(parsed, TokenScope::Unknown);
        assert!(!parsed.is_advance_only());

        // Single-nonce revocation blocks that token without fencing other queued tokens.
        let mut advancer = UnattendedQueueAdvancer::new(enabled_config(), TEST_KEY);
        let revoked_tok = advancer
            .mint_token(valid_claims("nonce-revoke-one"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let good_tok = advancer
            .mint_token(valid_claims("nonce-keep-other"))
            .map_err(|e| format!("unexpected mint error: {e:?}"))?;
        let task = clean_task();
        let round = ended_round();

        advancer.revoke_nonce("nonce-revoke-one");
        assert_eq!(
            advancer.advance_next(&AdvanceRequest {
                token: Some(&revoked_tok),
                task: &task,
                round_signal: &round,
                protected_hours: ProtectedHoursState::default(),
                active_holder_state: None,
                now_ms: NOW_VALID,
            }),
            Err(AdvanceRefusal::StopFenceRevoked)
        );

        let ok = advancer.advance_next(&AdvanceRequest {
            token: Some(&good_tok),
            task: &task,
            round_signal: &round,
            protected_hours: ProtectedHoursState::default(),
            active_holder_state: None,
            now_ms: NOW_VALID,
        });
        assert!(ok.is_ok(), "non-revoked token must still advance cleanly");
        Ok(())
    }
}
