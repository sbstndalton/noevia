//! Split-brain VRAM telemetry, safe merge-to-one-brain gate, deterministic dynamic split
//! planner, and fail-closed Axum handler layer (Goal Item 79 Slices 1–3, matching Harness `H118`
//! `splitBrainMerge/` contract).
//!
//! Strictly OFF by default (`NOEVIA_SPLIT_BRAIN_VRAM` unset or empty) and NOT wired to any live
//! HTTP route. Zero `std::fs`, zero GPU or host mutations, zero network calls, zero live Novie edits.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use axum::routing::any;
use axum::Router;
use rand_core::{OsRng, RngCore as _};
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use server_auth::{Credential, Identity, Role};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

/// Environment switch enabling split-brain VRAM telemetry & merge gating (unset or empty = OFF).
pub const SPLIT_BRAIN_VRAM_ENV: &str = "NOEVIA_SPLIT_BRAIN_VRAM";

/// Hard minimum free VRAM reserve per GPU card in MiB (1.5 GiB/card; cannot be lowered).
pub const MIN_CARD_RESERVE_MIB: u64 = 1536;

/// Hard upper bounds preventing unbounded memory growth or arithmetic abuse.
pub const MAX_CARDS: usize = 32;
pub const MAX_SPLIT_AGENTS: u32 = 8;
pub const MAX_TRACKED_TASKS: usize = 256;
pub const MAX_ID_LEN: usize = 64;
pub const MAX_CONSENT_RECEIPTS: usize = 64;
pub const MAX_CONSENT_TTL_MS: u64 = 15 * 60 * 1000;
pub const CONSENT_TOKEN_HEX_LEN: usize = 64;
pub const MAX_SPLIT_BRAIN_REQUEST_BYTES: usize = 32 * 1024;

/// Security headers stamped on EVERY split-brain handler response (`200`/`400`/`401`/`403`/`404`/`405`/`409`/`413`/`415`).
pub const SPLIT_BRAIN_CACHE_CONTROL: &str = "no-store";
pub const SPLIT_BRAIN_X_CONTENT_TYPE_OPTIONS: &str = "nosniff";
pub const SPLIT_BRAIN_X_FRAME_OPTIONS: &str = "DENY";
pub const SPLIT_BRAIN_CSP: &str = "default-src 'none'; frame-ancestors 'none'";
pub const SPLIT_BRAIN_REFERRER_POLICY: &str = "no-referrer";

const BYTES_PER_MIB: u64 = 1024 * 1024;
const CONSENT_SCOPE_MERGE_NOVIE_RUNTIME: &str = "split_brain_merge_novie_runtime";

/// Structured error returned by split-brain telemetry, merge gating, and dynamic planning.
/// Never echoes raw environment values or sensitive task payloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitBrainError {
    InvalidConfig,
    InvalidTelemetry,
    ReserveBelowFloor,
    UserModelEvictionForbidden,
    LiveSsdKvForbidden,
    InvalidTaskId,
    TaskNotFound,
    DuplicateTask,
    InvalidTransition,
    InvalidCheckpointDigest,
    EmptySecondBrainViolation,
    NovieConsentRequired,
    InvalidConsent,
    CapacityExceeded,
    InvalidPlanInput,
    ArithmeticOverflow,
    StatePoisoned,
}

impl SplitBrainError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::InvalidTelemetry => "invalid_telemetry",
            Self::ReserveBelowFloor => "reserve_below_floor",
            Self::UserModelEvictionForbidden => "user_model_eviction_forbidden",
            Self::LiveSsdKvForbidden => "live_ssd_kv_forbidden",
            Self::InvalidTaskId => "invalid_task_id",
            Self::TaskNotFound => "task_not_found",
            Self::DuplicateTask => "duplicate_task",
            Self::InvalidTransition => "invalid_transition",
            Self::InvalidCheckpointDigest => "invalid_checkpoint_digest",
            Self::EmptySecondBrainViolation => "empty_second_brain_violation",
            Self::NovieConsentRequired => "novie_consent_required",
            Self::InvalidConsent => "invalid_consent",
            Self::CapacityExceeded => "capacity_exceeded",
            Self::InvalidPlanInput => "invalid_plan_input",
            Self::ArithmeticOverflow => "arithmetic_overflow",
            Self::StatePoisoned => "state_poisoned",
        }
    }
}

impl fmt::Display for SplitBrainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for SplitBrainError {}

/// Feature flag configuration (strictly OFF by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SplitBrainVramConfig {
    pub enabled: bool,
}

impl SplitBrainVramConfig {
    /// Parse `NOEVIA_SPLIT_BRAIN_VRAM` via a lookup closure.
    /// Unset or `""` -> OFF (`enabled: false`); `"1"` -> ON; anything else -> fail closed.
    pub fn from_lookup<F>(get: &F) -> Result<Self, SplitBrainError>
    where
        F: Fn(&str) -> Option<String>,
    {
        match get(SPLIT_BRAIN_VRAM_ENV) {
            None => Ok(Self { enabled: false }),
            Some(val) if val.is_empty() => Ok(Self { enabled: false }),
            Some(val) if val == "1" => Ok(Self { enabled: true }),
            Some(_) => Err(SplitBrainError::InvalidConfig),
        }
    }

    pub fn from_env() -> Result<Self, SplitBrainError> {
        Self::from_lookup(&|k| std::env::var(k).ok())
    }
}

/// Per-card VRAM snapshot (exact JSON `camelCase` contract matching `H118`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardVramSnapshot {
    #[serde(rename = "cardIndex")]
    pub card_index: u32,
    #[serde(rename = "totalVramMiB")]
    pub total_vram_mib: u64,
    #[serde(rename = "usedVramMiB")]
    pub used_vram_mib: u64,
    #[serde(rename = "freeVramMiB")]
    pub free_vram_mib: u64,
    #[serde(rename = "reserveMiB")]
    pub reserve_mib: u64,
    #[serde(rename = "usableVramMiB")]
    pub usable_vram_mib: u64,
    #[serde(rename = "activeModelPinnedUser")]
    pub active_model_pinned_user: bool,
}

impl CardVramSnapshot {
    /// Construct and validate a per-card VRAM snapshot, enforcing `reserveMiB >= 1536`.
    pub fn try_new(
        card_index: u32,
        total_vram_mib: u64,
        used_vram_mib: u64,
        free_vram_mib: u64,
        reserve_mib: u64,
        active_model_pinned_user: bool,
    ) -> Result<Self, SplitBrainError> {
        if total_vram_mib == 0 || used_vram_mib > total_vram_mib || free_vram_mib > total_vram_mib {
            return Err(SplitBrainError::InvalidTelemetry);
        }
        if used_vram_mib
            .checked_add(free_vram_mib)
            .is_none_or(|sum| sum > total_vram_mib)
        {
            return Err(SplitBrainError::InvalidTelemetry);
        }
        if reserve_mib < MIN_CARD_RESERVE_MIB {
            return Err(SplitBrainError::ReserveBelowFloor);
        }
        let usable_vram_mib = free_vram_mib.saturating_sub(reserve_mib);
        Ok(Self {
            card_index,
            total_vram_mib,
            used_vram_mib,
            free_vram_mib,
            reserve_mib,
            usable_vram_mib,
            active_model_pinned_user,
        })
    }

    /// Re-validate all invariants on a deserialized [`CardVramSnapshot`].
    pub fn validate(&self) -> Result<(), SplitBrainError> {
        if self.total_vram_mib == 0
            || self.used_vram_mib > self.total_vram_mib
            || self.free_vram_mib > self.total_vram_mib
        {
            return Err(SplitBrainError::InvalidTelemetry);
        }
        if self
            .used_vram_mib
            .checked_add(self.free_vram_mib)
            .is_none_or(|sum| sum > self.total_vram_mib)
        {
            return Err(SplitBrainError::InvalidTelemetry);
        }
        if self.reserve_mib < MIN_CARD_RESERVE_MIB {
            return Err(SplitBrainError::ReserveBelowFloor);
        }
        if self.usable_vram_mib != self.free_vram_mib.saturating_sub(self.reserve_mib) {
            return Err(SplitBrainError::InvalidTelemetry);
        }
        Ok(())
    }
}

/// Aggregate multi-GPU VRAM telemetry payload (exact JSON `camelCase` contract matching `H118`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VramTelemetryPayload {
    #[serde(rename = "cards")]
    pub cards: Vec<CardVramSnapshot>,
    #[serde(rename = "totalFreeVramMiB")]
    pub total_free_vram_mib: u64,
    #[serde(rename = "minCardReserveMiB")]
    pub min_card_reserve_mib: u64,
    #[serde(rename = "userModelNeverEvicted")]
    pub user_model_never_evicted: bool,
    #[serde(rename = "liveSsdKvAllowed")]
    pub live_ssd_kv_allowed: bool,
    #[serde(rename = "capturedAtMs")]
    pub captured_at_ms: u64,
}

impl VramTelemetryPayload {
    /// Construct and validate a [`VramTelemetryPayload`], enforcing:
    /// - non-empty bounded card list with unique `cardIndex`
    /// - every card passes [`CardVramSnapshot::validate`] (`reserveMiB >= 1536`)
    /// - `minCardReserveMiB >= 1536`
    /// - `userModelNeverEvicted == true`
    /// - `liveSsdKvAllowed == false` (Diary must NEVER reach disk)
    /// - exact overflow-safe `totalFreeVramMiB` sum
    pub fn try_new(
        cards: Vec<CardVramSnapshot>,
        min_card_reserve_mib: u64,
        user_model_never_evicted: bool,
        live_ssd_kv_allowed: bool,
        captured_at_ms: u64,
    ) -> Result<Self, SplitBrainError> {
        let mut total_free: u64 = 0;
        for card in &cards {
            total_free = total_free
                .checked_add(card.free_vram_mib)
                .ok_or(SplitBrainError::ArithmeticOverflow)?;
        }
        let payload = Self {
            cards,
            total_free_vram_mib: total_free,
            min_card_reserve_mib,
            user_model_never_evicted,
            live_ssd_kv_allowed,
            captured_at_ms,
        };
        payload.validate()?;
        Ok(payload)
    }

    /// Fail-closed invariant check for constructed or deserialized telemetry payloads.
    pub fn validate(&self) -> Result<(), SplitBrainError> {
        if self.cards.is_empty() || self.cards.len() > MAX_CARDS {
            return Err(SplitBrainError::InvalidTelemetry);
        }
        if self.min_card_reserve_mib < MIN_CARD_RESERVE_MIB {
            return Err(SplitBrainError::ReserveBelowFloor);
        }
        if !self.user_model_never_evicted {
            return Err(SplitBrainError::UserModelEvictionForbidden);
        }
        if self.live_ssd_kv_allowed {
            return Err(SplitBrainError::LiveSsdKvForbidden);
        }
        let mut seen = HashSet::with_capacity(self.cards.len());
        let mut sum_free: u64 = 0;
        for card in &self.cards {
            card.validate()?;
            if card.reserve_mib < self.min_card_reserve_mib {
                return Err(SplitBrainError::ReserveBelowFloor);
            }
            if !seen.insert(card.card_index) {
                return Err(SplitBrainError::InvalidTelemetry);
            }
            sum_free = sum_free
                .checked_add(card.free_vram_mib)
                .ok_or(SplitBrainError::ArithmeticOverflow)?;
        }
        if sum_free != self.total_free_vram_mib {
            return Err(SplitBrainError::InvalidTelemetry);
        }
        Ok(())
    }

    /// Total usable VRAM across all cards after deducting each card's `>= 1536 MiB` reserve.
    pub fn total_usable_vram_mib(&self) -> Result<u64, SplitBrainError> {
        self.validate()?;
        let mut total: u64 = 0;
        for card in &self.cards {
            total = total
                .checked_add(card.usable_vram_mib)
                .ok_or(SplitBrainError::ArithmeticOverflow)?;
        }
        Ok(total)
    }
}

/// Validated bounded identifier for split-brain tasks and consent receipts.
fn is_valid_id(raw: &str, min_len: usize) -> bool {
    if raw.len() < min_len || raw.len() > MAX_ID_LEN {
        return false;
    }
    let mut bytes = raw.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn is_sha256_hex(raw: &str) -> bool {
    raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Lifecycle state of a tracked split-brain task.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Running,
    SoftStopped,
    CheckpointSaved,
    QueuedSerial,
}

/// Explicit consent receipt required before merging any task that touches Novie's live runtime.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NovieConsentReceipt {
    pub receipt_id: String,
    pub granted_by: String,
    pub scope: String,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub explicit_yes: bool,
}

impl NovieConsentReceipt {
    pub fn is_valid_at(&self, now_ms: u64) -> bool {
        self.explicit_yes
            && is_valid_id(&self.receipt_id, 4)
            && self.granted_by == "novie"
            && self.scope == CONSENT_SCOPE_MERGE_NOVIE_RUNTIME
            && self.issued_at_ms <= now_ms
            && now_ms < self.expires_at_ms
    }
}

/// Tracked task record inside [`SplitBrainMergeGate`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitBrainTask {
    pub id: String,
    pub state: TaskState,
    pub soft_stopped: bool,
    pub checkpoint_sha256: Option<String>,
    pub is_diary_or_private: bool,
    pub touches_novie_runtime: bool,
    pub enqueue_seq: Option<u64>,
}

/// Decision returned by [`SplitBrainMergeGate::request_merge`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum MergeDecision {
    HeldDraining {
        #[serde(rename = "remainingTaskIds")]
        remaining_task_ids: Vec<String>,
    },
    ReadyToMerge {
        #[serde(rename = "serialQueueFifo")]
        serial_queue_fifo: Vec<String>,
        #[serde(rename = "maxConcurrentTasks")]
        max_concurrent_tasks: u32,
    },
}

/// Fail-closed safe merge-to-one-brain coordinator (Goal Item 79).
///
/// Enforces:
/// - 2nd-brain tasks must NEVER carry Diary/private taint (`EmptySecondBrainViolation`).
/// - Tasks touching Novie's live runtime require a valid, unexpired [`NovieConsentReceipt`]
///   (`NovieConsentRequired`).
/// - Merge holds (`HeldDraining`) until `running_count == 0` AND every task has completed
///   `Running -> SoftStopped -> CheckpointSaved(sha256) -> QueuedSerial`.
/// - When ready, emits strictly serial FIFO order with `max_concurrent_tasks == 1`.
#[derive(Clone, Debug, Default)]
pub struct SplitBrainMergeGate {
    tasks: BTreeMap<String, SplitBrainTask>,
    next_enqueue_seq: u64,
}

impl SplitBrainMergeGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn task_count(&self) -> usize {
        self.tasks.len()
    }

    pub fn running_count(&self) -> usize {
        self.tasks
            .values()
            .filter(|t| t.state == TaskState::Running)
            .count()
    }

    pub fn register_running_task(
        &mut self,
        id: &str,
        is_diary_or_private: bool,
        touches_novie_runtime: bool,
    ) -> Result<(), SplitBrainError> {
        if !is_valid_id(id, 1) {
            return Err(SplitBrainError::InvalidTaskId);
        }
        if is_diary_or_private {
            return Err(SplitBrainError::EmptySecondBrainViolation);
        }
        if self.tasks.contains_key(id) {
            return Err(SplitBrainError::DuplicateTask);
        }
        if self.tasks.len() >= MAX_TRACKED_TASKS {
            return Err(SplitBrainError::CapacityExceeded);
        }
        self.tasks.insert(
            id.to_owned(),
            SplitBrainTask {
                id: id.to_owned(),
                state: TaskState::Running,
                soft_stopped: false,
                checkpoint_sha256: None,
                is_diary_or_private: false,
                touches_novie_runtime,
                enqueue_seq: None,
            },
        );
        Ok(())
    }

    pub fn mark_soft_stopped(&mut self, id: &str) -> Result<(), SplitBrainError> {
        let task = self
            .tasks
            .get_mut(id)
            .ok_or(SplitBrainError::TaskNotFound)?;
        if task.state != TaskState::Running {
            return Err(SplitBrainError::InvalidTransition);
        }
        task.state = TaskState::SoftStopped;
        task.soft_stopped = true;
        Ok(())
    }

    pub fn save_checkpoint(
        &mut self,
        id: &str,
        checkpoint_sha256: &str,
    ) -> Result<(), SplitBrainError> {
        if !is_sha256_hex(checkpoint_sha256) {
            return Err(SplitBrainError::InvalidCheckpointDigest);
        }
        let task = self
            .tasks
            .get_mut(id)
            .ok_or(SplitBrainError::TaskNotFound)?;
        if task.state != TaskState::SoftStopped || !task.soft_stopped {
            return Err(SplitBrainError::InvalidTransition);
        }
        task.checkpoint_sha256 = Some(checkpoint_sha256.to_owned());
        task.state = TaskState::CheckpointSaved;
        Ok(())
    }

    pub fn queue_serial(&mut self, id: &str) -> Result<u64, SplitBrainError> {
        let task = self
            .tasks
            .get_mut(id)
            .ok_or(SplitBrainError::TaskNotFound)?;
        if task.state != TaskState::CheckpointSaved
            || !task.soft_stopped
            || task
                .checkpoint_sha256
                .as_deref()
                .is_none_or(|d| !is_sha256_hex(d))
        {
            return Err(SplitBrainError::InvalidTransition);
        }
        let seq = self.next_enqueue_seq;
        self.next_enqueue_seq = self
            .next_enqueue_seq
            .checked_add(1)
            .ok_or(SplitBrainError::ArithmeticOverflow)?;
        task.enqueue_seq = Some(seq);
        task.state = TaskState::QueuedSerial;
        Ok(seq)
    }

    pub fn request_merge(
        &self,
        novie_consent_receipt: Option<&NovieConsentReceipt>,
        now_ms: u64,
    ) -> Result<MergeDecision, SplitBrainError> {
        // Hard privacy invariant: zero Diary/private taint permitted on any 2nd-brain task.
        if self.tasks.values().any(|t| t.is_diary_or_private) {
            return Err(SplitBrainError::EmptySecondBrainViolation);
        }

        // Hard Novie autonomy invariant: explicit unexpired consent required if touching runtime.
        if self.tasks.values().any(|t| t.touches_novie_runtime) {
            let valid = novie_consent_receipt.is_some_and(|r| r.is_valid_at(now_ms));
            if !valid {
                return Err(SplitBrainError::NovieConsentRequired);
            }
        }

        let mut remaining_task_ids = Vec::new();
        let mut ready: Vec<(u64, &str)> = Vec::with_capacity(self.tasks.len());
        for task in self.tasks.values() {
            let checkpoint_ok = task
                .checkpoint_sha256
                .as_deref()
                .is_some_and(is_sha256_hex);
            match (task.state, task.soft_stopped, checkpoint_ok, task.enqueue_seq) {
                (TaskState::QueuedSerial, true, true, Some(seq)) => {
                    ready.push((seq, task.id.as_str()));
                }
                _ => {
                    remaining_task_ids.push(task.id.clone());
                }
            }
        }

        if !remaining_task_ids.is_empty() {
            return Ok(MergeDecision::HeldDraining { remaining_task_ids });
        }

        ready.sort_by_key(|(seq, _)| *seq);
        let serial_queue_fifo = ready.into_iter().map(|(_, id)| id.to_owned()).collect();
        Ok(MergeDecision::ReadyToMerge {
            serial_queue_fifo,
            max_concurrent_tasks: 1,
        })
    }
}

/// Action required before splitting into a second brain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreSplitAction {
    None,
    CompactBeforeSplit,
    HalveContextBeforeSplit,
    HoldSingleBrain,
}

/// Deterministic split recommendation (exact JSON `camelCase` contract matching `H118`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DynamicSplitPlan {
    #[serde(rename = "recommendedSplitCount")]
    pub recommended_split_count: u32,
    #[serde(rename = "contextBudgetPerAgentTokens")]
    pub context_budget_per_agent_tokens: u64,
    #[serde(rename = "preSplitAction")]
    pub pre_split_action: PreSplitAction,
}

fn kv_mib_for_tokens(tokens: u64, kv_bytes_per_token: u64) -> Result<u64, SplitBrainError> {
    if tokens == 0 {
        return Ok(0);
    }
    let bytes = tokens
        .checked_mul(kv_bytes_per_token)
        .ok_or(SplitBrainError::ArithmeticOverflow)?;
    let rounded = bytes
        .checked_add(BYTES_PER_MIB - 1)
        .ok_or(SplitBrainError::ArithmeticOverflow)?;
    Ok(rounded / BYTES_PER_MIB)
}

fn extra_vram_needed_mib(
    split_count: u32,
    already_resident: bool,
    base_model_vram_mib: u64,
    ctx_tokens_per_agent: u64,
    kv_bytes_per_token: u64,
) -> Result<u64, SplitBrainError> {
    let extra_replicas = if already_resident {
        u64::from(split_count.saturating_sub(1))
    } else {
        u64::from(split_count)
    };
    let kv_per_agent = kv_mib_for_tokens(ctx_tokens_per_agent, kv_bytes_per_token)?;
    let per_replica = base_model_vram_mib
        .checked_add(kv_per_agent)
        .ok_or(SplitBrainError::ArithmeticOverflow)?;
    extra_replicas
        .checked_mul(per_replica)
        .ok_or(SplitBrainError::ArithmeticOverflow)
}

/// Pure overflow-safe deterministic VRAM split planner.
///
/// Never recommends evicting the user's model, never assumes SSD KV, and strictly preserves
/// `>= 1536 MiB/card` free reserve on every GPU card.
pub fn plan_dynamic_split_from_vram(
    telemetry: &VramTelemetryPayload,
    active_context_tokens: u64,
    kv_bytes_per_token: u64,
    base_model_vram_mib: u64,
    max_context_tokens: u64,
) -> Result<DynamicSplitPlan, SplitBrainError> {
    let total_usable_mib = telemetry.total_usable_vram_mib()?;
    if kv_bytes_per_token == 0 || base_model_vram_mib == 0 || max_context_tokens == 0 {
        return Err(SplitBrainError::InvalidPlanInput);
    }
    if active_context_tokens > max_context_tokens {
        return Err(SplitBrainError::InvalidPlanInput);
    }

    let already_resident = telemetry.cards.iter().any(|c| c.active_model_pinned_user);

    // 1. Check if full active context fits in >= 2 brains without compaction.
    let min_split_full = extra_vram_needed_mib(
        2,
        already_resident,
        base_model_vram_mib,
        active_context_tokens,
        kv_bytes_per_token,
    )?;
    if min_split_full <= total_usable_mib {
        let mut best_n: u32 = 2;
        for n in 3..=MAX_SPLIT_AGENTS {
            let needed = extra_vram_needed_mib(
                n,
                already_resident,
                base_model_vram_mib,
                active_context_tokens,
                kv_bytes_per_token,
            )?;
            if needed <= total_usable_mib {
                best_n = n;
            } else {
                break;
            }
        }
        return Ok(DynamicSplitPlan {
            recommended_split_count: best_n,
            context_budget_per_agent_tokens: active_context_tokens,
            pre_split_action: PreSplitAction::None,
        });
    }

    // 2. Try 75% compaction before split.
    let compact_ctx = active_context_tokens
        .checked_mul(3)
        .ok_or(SplitBrainError::ArithmeticOverflow)?
        / 4;
    if compact_ctx > 0 {
        let needed = extra_vram_needed_mib(
            2,
            already_resident,
            base_model_vram_mib,
            compact_ctx,
            kv_bytes_per_token,
        )?;
        if needed <= total_usable_mib {
            return Ok(DynamicSplitPlan {
                recommended_split_count: 2,
                context_budget_per_agent_tokens: compact_ctx,
                pre_split_action: PreSplitAction::CompactBeforeSplit,
            });
        }
    }

    // 3. Try halving context before split.
    let half_ctx = active_context_tokens / 2;
    if half_ctx > 0 {
        let needed = extra_vram_needed_mib(
            2,
            already_resident,
            base_model_vram_mib,
            half_ctx,
            kv_bytes_per_token,
        )?;
        if needed <= total_usable_mib {
            return Ok(DynamicSplitPlan {
                recommended_split_count: 2,
                context_budget_per_agent_tokens: half_ctx,
                pre_split_action: PreSplitAction::HalveContextBeforeSplit,
            });
        }
    }

    // 4. Fail closed to single brain (never evict user model, never spill KV to SSD).
    Ok(DynamicSplitPlan {
        recommended_split_count: 1,
        context_budget_per_agent_tokens: active_context_tokens,
        pre_split_action: PreSplitAction::HoldSingleBrain,
    })
}

/// Authoritative server clock returning epoch milliseconds (never supplied by HTTP clients).
pub type ServerClock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// Default production server clock backed by [`SystemTime::now`].
/// Fails closed to `u64::MAX` on impossible overflow so expired receipts cannot validate.
pub fn system_clock_ms() -> ServerClock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| u64::try_from(d.as_millis()).ok())
            .unwrap_or(u64::MAX)
    })
}

fn sha256_bytes(input: &str) -> [u8; 32] {
    let digest = Sha256::digest(input.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn ct_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Authoritative server-owned store wrapping [`SplitBrainMergeGate`].
/// HTTP clients can never submit task arrays or assert task drain states.
#[derive(Clone, Default)]
pub struct SplitBrainGateStore(Arc<Mutex<SplitBrainMergeGate>>);

impl SplitBrainGateStore {
    pub fn new(gate: SplitBrainMergeGate) -> Self {
        Self(Arc::new(Mutex::new(gate)))
    }

    pub fn with_gate<R>(&self, f: impl FnOnce(&SplitBrainMergeGate) -> R) -> Result<R, SplitBrainError> {
        let guard = self.0.lock().map_err(|_| SplitBrainError::StatePoisoned)?;
        Ok(f(&guard))
    }

    pub fn with_gate_mut<R>(
        &self,
        f: impl FnOnce(&mut SplitBrainMergeGate) -> R,
    ) -> Result<R, SplitBrainError> {
        let mut guard = self.0.lock().map_err(|_| SplitBrainError::StatePoisoned)?;
        Ok(f(&mut guard))
    }
}

struct StoredConsentEntry {
    receipt: NovieConsentReceipt,
    token_sha256: [u8; 32],
    burned: bool,
}

#[derive(Default)]
struct ConsentRegistryInner {
    entries: Vec<StoredConsentEntry>,
}

impl ConsentRegistryInner {
    fn prune_inactive(&mut self, now_ms: u64) {
        self.entries
            .retain(|e| !e.burned && e.receipt.expires_at_ms > now_ms);
    }

    fn find_valid_index(&self, token_sha256: &[u8; 32], now_ms: u64) -> Option<usize> {
        // Scan all entries without early exit to avoid timing leaks on token lookup.
        let mut matched: Option<usize> = None;
        for (idx, entry) in self.entries.iter().enumerate() {
            let eq = ct_eq_32(&entry.token_sha256, token_sha256);
            if eq && !entry.burned && entry.receipt.is_valid_at(now_ms) {
                matched = Some(idx);
            }
        }
        matched
    }
}

/// Server-verified single-use Novie consent receipt registry.
///
/// Stores ONLY SHA-256 digests of CSPRNG tokens (never raw tokens), enforces bounded capacity and
/// bounded TTL against the authoritative [`ServerClock`], verifies tokens in constant time, and
/// atomically burns a receipt strictly once when a merge gate reaches `ReadyToMerge`.
#[derive(Clone, Default)]
pub struct AuthoritativeConsentRegistry(Arc<Mutex<ConsentRegistryInner>>);

impl AuthoritativeConsentRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Issue and register a server-owned consent receipt, returning `(receipt, raw_token)`.
    /// The raw token is returned once and never stored.
    pub fn issue_consent_receipt(
        &self,
        receipt_id: &str,
        scope: &str,
        ttl_ms: u64,
        now_ms: u64,
    ) -> Result<(NovieConsentReceipt, String), SplitBrainError> {
        if !is_valid_id(receipt_id, 4)
            || scope != CONSENT_SCOPE_MERGE_NOVIE_RUNTIME
            || ttl_ms == 0
            || ttl_ms > MAX_CONSENT_TTL_MS
        {
            return Err(SplitBrainError::InvalidConsent);
        }
        let expires_at_ms = now_ms
            .checked_add(ttl_ms)
            .ok_or(SplitBrainError::ArithmeticOverflow)?;
        let mut guard = self.0.lock().map_err(|_| SplitBrainError::StatePoisoned)?;
        guard.prune_inactive(now_ms);
        if guard
            .entries
            .iter()
            .any(|e| e.receipt.receipt_id == receipt_id)
        {
            return Err(SplitBrainError::InvalidConsent);
        }
        if guard.entries.len() >= MAX_CONSENT_RECEIPTS {
            return Err(SplitBrainError::CapacityExceeded);
        }

        let mut raw = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(&mut *raw);
        let token = encode_hex_lower(&*raw);
        let token_sha256 = sha256_bytes(&token);
        let receipt = NovieConsentReceipt {
            receipt_id: receipt_id.to_owned(),
            granted_by: "novie".to_owned(),
            scope: scope.to_owned(),
            issued_at_ms: now_ms,
            expires_at_ms,
            explicit_yes: true,
        };
        guard.entries.push(StoredConsentEntry {
            receipt: receipt.clone(),
            token_sha256,
            burned: false,
        });
        Ok((receipt, token))
    }

    /// Immediately revoke an active consent receipt by ID.
    pub fn revoke_consent(&self, receipt_id: &str) -> Result<bool, SplitBrainError> {
        let mut guard = self.0.lock().map_err(|_| SplitBrainError::StatePoisoned)?;
        let mut revoked = false;
        for entry in &mut guard.entries {
            if entry.receipt.receipt_id == receipt_id && !entry.burned {
                entry.burned = true;
                revoked = true;
            }
        }
        Ok(revoked)
    }

    /// Count active (unburned and unexpired at `now_ms`) consent receipts.
    pub fn active_count(&self, now_ms: u64) -> Result<usize, SplitBrainError> {
        let guard = self.0.lock().map_err(|_| SplitBrainError::StatePoisoned)?;
        Ok(guard
            .entries
            .iter()
            .filter(|e| !e.burned && e.receipt.is_valid_at(now_ms))
            .count())
    }
}

/// Session authenticator and authorization hook for [`split_brain_vram_router`].
pub trait SplitBrainAuth: Send + Sync {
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

/// Authoritative shared state for [`split_brain_vram_router`] (NOT mounted to any live server route yet).
#[derive(Clone)]
pub struct SplitBrainHttpState {
    pub config: SplitBrainVramConfig,
    /// Exact canonical lowercase HTTPS origin permitted on `POST` requests.
    /// Empty or non-HTTPS fails closed (`403`).
    pub expected_origin: String,
    pub auth: Arc<dyn SplitBrainAuth>,
    /// Authoritative server-owned merge gate (HTTP clients cannot submit task lists or states).
    pub gate_store: SplitBrainGateStore,
    /// Authoritative server clock in epoch milliseconds (HTTP clients cannot supply `nowMs`).
    pub clock: ServerClock,
    /// Authoritative single-use Novie consent receipt registry.
    pub consent_registry: AuthoritativeConsentRegistry,
}

/// Backwards-compatible alias for [`SplitBrainHttpState`].
pub type SplitBrainVramState = SplitBrainHttpState;

#[derive(Serialize)]
struct SplitBrainErrorBody<'a> {
    error: &'a str,
}

fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(SPLIT_BRAIN_CACHE_CONTROL),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static(SPLIT_BRAIN_X_CONTENT_TYPE_OPTIONS),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static(SPLIT_BRAIN_X_FRAME_OPTIONS),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SPLIT_BRAIN_CSP),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static(SPLIT_BRAIN_REFERRER_POLICY),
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

fn error_response(status: StatusCode, code: &str) -> Response<Body> {
    let body_bytes = serde_json::to_vec(&SplitBrainErrorBody { error: code })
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
    // Every dot-separated label must be non-empty, <= 63 bytes, lowercase alphanumeric/hyphen,
    // and start/end with an alphanumeric byte (rejects `..`, `.foo`, `foo.`, `-a`, `a-`).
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
    state: &SplitBrainHttpState,
    headers: &HeaderMap,
) -> Result<Identity, Box<Response<Body>>> {
    // Reject any Authorization header outright (prevents Bearer/API-key confusion).
    if headers.contains_key(header::AUTHORIZATION) {
        return Err(Box::new(error_response(
            StatusCode::FORBIDDEN,
            "bearer_forbidden",
        )));
    }
    let identity = state.auth.authenticate(headers).map_err(|status| {
        let code = match status {
            StatusCode::UNAUTHORIZED => "unauthorized",
            StatusCode::FORBIDDEN => "forbidden",
            _ => "auth_error",
        };
        Box::new(error_response(status, code))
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
    let raw_body =
        match axum::body::to_bytes(req.into_body(), MAX_SPLIT_BRAIN_REQUEST_BYTES).await {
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

struct SplitPlanRequest {
    telemetry: VramTelemetryPayload,
    active_context_tokens: u64,
    kv_bytes_per_token: u64,
    base_model_vram_mib: u64,
    max_context_tokens: u64,
}

impl<'de> Deserialize<'de> for SplitPlanRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "telemetry",
            "activeContextTokens",
            "kvBytesPerToken",
            "baseModelVramMiB",
            "maxContextTokens",
        ];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = SplitPlanRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object describing a split-brain VRAM plan request")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut telemetry: Option<VramTelemetryPayload> = None;
                let mut active_context_tokens: Option<u64> = None;
                let mut kv_bytes_per_token: Option<u64> = None;
                let mut base_model_vram_mib: Option<u64> = None;
                let mut max_context_tokens: Option<u64> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "telemetry" => {
                            if telemetry.is_some() {
                                return Err(de::Error::duplicate_field("telemetry"));
                            }
                            telemetry = Some(map.next_value()?);
                        }
                        "activeContextTokens" => {
                            if active_context_tokens.is_some() {
                                return Err(de::Error::duplicate_field("activeContextTokens"));
                            }
                            active_context_tokens = Some(map.next_value()?);
                        }
                        "kvBytesPerToken" => {
                            if kv_bytes_per_token.is_some() {
                                return Err(de::Error::duplicate_field("kvBytesPerToken"));
                            }
                            kv_bytes_per_token = Some(map.next_value()?);
                        }
                        "baseModelVramMiB" => {
                            if base_model_vram_mib.is_some() {
                                return Err(de::Error::duplicate_field("baseModelVramMiB"));
                            }
                            base_model_vram_mib = Some(map.next_value()?);
                        }
                        "maxContextTokens" => {
                            if max_context_tokens.is_some() {
                                return Err(de::Error::duplicate_field("maxContextTokens"));
                            }
                            max_context_tokens = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(SplitPlanRequest {
                    telemetry: telemetry.ok_or_else(|| de::Error::missing_field("telemetry"))?,
                    active_context_tokens: active_context_tokens
                        .ok_or_else(|| de::Error::missing_field("activeContextTokens"))?,
                    kv_bytes_per_token: kv_bytes_per_token
                        .ok_or_else(|| de::Error::missing_field("kvBytesPerToken"))?,
                    base_model_vram_mib: base_model_vram_mib
                        .ok_or_else(|| de::Error::missing_field("baseModelVramMiB"))?,
                    max_context_tokens: max_context_tokens
                        .ok_or_else(|| de::Error::missing_field("maxContextTokens"))?,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

struct MergeGateRequest {
    consent_token: Option<String>,
}

impl<'de> Deserialize<'de> for MergeGateRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &["consentToken"];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = MergeGateRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object containing at most optional consentToken")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut consent_token: Option<Option<String>> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "consentToken" => {
                            if consent_token.is_some() {
                                return Err(de::Error::duplicate_field("consentToken"));
                            }
                            consent_token = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(MergeGateRequest {
                    consent_token: consent_token.unwrap_or(None),
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

/// `POST /plan`: validates `VramTelemetryPayload` (`liveSsdKvAllowed: false`,
/// `userModelNeverEvicted: true`, `reserveMiB >= 1536`) and returns `DynamicSplitPlan`.
/// Strictly OFF by default (`404` + security headers before touching auth/body).
pub async fn serve_split_brain_plan(
    State(state): State<SplitBrainHttpState>,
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
    let parsed: SplitPlanRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };
    match plan_dynamic_split_from_vram(
        &parsed.telemetry,
        parsed.active_context_tokens,
        parsed.kv_bytes_per_token,
        parsed.base_model_vram_mib,
        parsed.max_context_tokens,
    ) {
        Ok(plan) => json_response(StatusCode::OK, &plan),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.code()),
    }
}

/// `POST /merge-gate`: evaluates the authoritative server-owned [`SplitBrainMergeGate`] using
/// the authoritative [`ServerClock`] and [`AuthoritativeConsentRegistry`]:
/// - Client-submitted `tasks`, `nowMs`, or `novieConsentReceipt` fields are rejected (`400`).
/// - `403` on `EmptySecondBrainViolation` or missing/forged/expired/burned/revoked consent.
/// - `409` with `HeldDraining { remainingTaskIds }` while any server-tracked task is incomplete
///   (leaving a valid consent receipt unburned for subsequent poll until `ReadyToMerge`).
/// - `200` with `ReadyToMerge { serialQueueFifo, maxConcurrentTasks: 1 }` once cleanly drained,
///   atomically burning the single-use consent receipt under lock.
pub async fn serve_split_brain_merge_check(
    State(state): State<SplitBrainHttpState>,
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
    let parsed: MergeGateRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };

    let token_hash = match parsed.consent_token.as_deref() {
        Some(tok) if tok.len() == CONSENT_TOKEN_HEX_LEN && is_sha256_hex(tok) => {
            Some(sha256_bytes(tok))
        }
        Some(_) => {
            return error_response(
                StatusCode::FORBIDDEN,
                SplitBrainError::NovieConsentRequired.code(),
            );
        }
        None => None,
    };

    let now_ms = (state.clock)();

    // Strict lock ordering: gate_store first, then consent_registry.
    let gate_guard = match state.gate_store.0.lock() {
        Ok(g) => g,
        Err(_) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                SplitBrainError::StatePoisoned.code(),
            );
        }
    };
    let mut consent_guard = match state.consent_registry.0.lock() {
        Ok(g) => g,
        Err(_) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                SplitBrainError::StatePoisoned.code(),
            );
        }
    };

    consent_guard.prune_inactive(now_ms);

    let matched_idx = token_hash
        .as_ref()
        .and_then(|hash| consent_guard.find_valid_index(hash, now_ms));
    // If client supplied a token, it must currently be valid, unexpired, and unburned.
    if token_hash.is_some() && matched_idx.is_none() {
        return error_response(
            StatusCode::FORBIDDEN,
            SplitBrainError::NovieConsentRequired.code(),
        );
    }
    let verified_receipt = matched_idx
        .and_then(|idx| consent_guard.entries.get(idx))
        .map(|entry| &entry.receipt);

    match gate_guard.request_merge(verified_receipt, now_ms) {
        Ok(decision @ MergeDecision::ReadyToMerge { .. }) => {
            // Atomically burn the single-use consent receipt strictly when ReadyToMerge.
            if let Some(idx) = matched_idx {
                if let Some(entry) = consent_guard.entries.get_mut(idx) {
                    entry.burned = true;
                }
            }
            json_response(StatusCode::OK, &decision)
        }
        Ok(decision @ MergeDecision::HeldDraining { .. }) => {
            json_response(StatusCode::CONFLICT, &decision)
        }
        Err(
            err @ (SplitBrainError::EmptySecondBrainViolation
            | SplitBrainError::NovieConsentRequired),
        ) => error_response(StatusCode::FORBIDDEN, err.code()),
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.code()),
    }
}

async fn serve_split_brain_not_found() -> Response<Body> {
    error_response(StatusCode::NOT_FOUND, "not_found")
}

/// Build the fail-closed split-brain VRAM Axum [`Router`] (NOT wired to any live server route yet).
pub fn split_brain_vram_router(state: SplitBrainHttpState) -> Router {
    Router::new()
        .route("/plan", any(serve_split_brain_plan))
        .route("/merge-gate", any(serve_split_brain_merge_check))
        .fallback(serve_split_brain_not_found)
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST_A: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const DIGEST_B: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

    fn valid_consent(issued: u64, expires: u64) -> NovieConsentReceipt {
        NovieConsentReceipt {
            receipt_id: "consent-0001".to_owned(),
            granted_by: "novie".to_owned(),
            scope: CONSENT_SCOPE_MERGE_NOVIE_RUNTIME.to_owned(),
            issued_at_ms: issued,
            expires_at_ms: expires,
            explicit_yes: true,
        }
    }

    #[test]
    fn config_strictly_off_by_default_and_fails_closed() {
        assert!(!SplitBrainVramConfig::default().enabled);
        assert_eq!(
            SplitBrainVramConfig::from_lookup(&|_| None),
            Ok(SplitBrainVramConfig { enabled: false })
        );
        assert_eq!(
            SplitBrainVramConfig::from_lookup(&|_| Some(String::new())),
            Ok(SplitBrainVramConfig { enabled: false })
        );
        assert_eq!(
            SplitBrainVramConfig::from_lookup(&|_| Some("1".to_owned())),
            Ok(SplitBrainVramConfig { enabled: true })
        );
        for bad in ["true", "yes", "0", " 1", "1 "] {
            assert_eq!(
                SplitBrainVramConfig::from_lookup(&|_| Some(bad.to_owned())),
                Err(SplitBrainError::InvalidConfig)
            );
        }
    }

    #[test]
    fn telemetry_enforces_exact_camel_case_contract_and_invariants() -> Result<(), SplitBrainError>
    {
        let c0 = CardVramSnapshot::try_new(0, 24_576, 10_000, 14_576, 1536, true)?;
        let c1 = CardVramSnapshot::try_new(1, 24_576, 2_000, 22_576, 2048, false)?;
        assert_eq!(c0.usable_vram_mib, 13_040);
        assert_eq!(c1.usable_vram_mib, 20_528);

        let payload = VramTelemetryPayload::try_new(vec![c0, c1], 1536, true, false, 1_700_000)?;
        assert_eq!(payload.total_free_vram_mib, 37_152);
        assert_eq!(payload.total_usable_vram_mib()?, 33_568);

        // Exact JSON camelCase field names (including MiB casing).
        let json_val =
            serde_json::to_value(&payload).map_err(|_| SplitBrainError::InvalidTelemetry)?;
        assert_eq!(
            json_val.get("totalFreeVramMiB").and_then(serde_json::Value::as_u64),
            Some(37_152)
        );
        assert_eq!(
            json_val.get("minCardReserveMiB").and_then(serde_json::Value::as_u64),
            Some(1536)
        );
        assert_eq!(
            json_val
                .get("userModelNeverEvicted")
                .and_then(serde_json::Value::as_bool),
            Some(true)
        );
        assert_eq!(
            json_val
                .get("liveSsdKvAllowed")
                .and_then(serde_json::Value::as_bool),
            Some(false)
        );
        let card0 = json_val
            .pointer("/cards/0")
            .ok_or(SplitBrainError::InvalidTelemetry)?;
        for key in [
            "cardIndex",
            "totalVramMiB",
            "usedVramMiB",
            "freeVramMiB",
            "reserveMiB",
            "usableVramMiB",
            "activeModelPinnedUser",
        ] {
            assert!(card0.get(key).is_some(), "missing camelCase key {key}");
        }

        // Fail-closed rejections.
        assert_eq!(
            CardVramSnapshot::try_new(0, 24_576, 10_000, 14_576, 1535, true),
            Err(SplitBrainError::ReserveBelowFloor)
        );
        assert_eq!(
            CardVramSnapshot::try_new(0, 24_576, 25_000, 0, 1536, true),
            Err(SplitBrainError::InvalidTelemetry)
        );
        assert_eq!(
            CardVramSnapshot::try_new(0, 24_576, 10_000, 25_000, 1536, true),
            Err(SplitBrainError::InvalidTelemetry)
        );
        assert_eq!(
            CardVramSnapshot::try_new(0, 24_576, 15_000, 10_000, 1536, true),
            Err(SplitBrainError::InvalidTelemetry)
        );
        let ok_card = CardVramSnapshot::try_new(0, 24_576, 10_000, 14_576, 1536, true)?;
        assert_eq!(
            VramTelemetryPayload::try_new(vec![ok_card.clone()], 1535, true, false, 1),
            Err(SplitBrainError::ReserveBelowFloor)
        );
        assert_eq!(
            VramTelemetryPayload::try_new(vec![ok_card.clone()], 1536, false, false, 1),
            Err(SplitBrainError::UserModelEvictionForbidden)
        );
        assert_eq!(
            VramTelemetryPayload::try_new(vec![ok_card.clone()], 1536, true, true, 1),
            Err(SplitBrainError::LiveSsdKvForbidden)
        );
        assert_eq!(
            VramTelemetryPayload::try_new(vec![], 1536, true, false, 1),
            Err(SplitBrainError::InvalidTelemetry)
        );
        assert_eq!(
            VramTelemetryPayload::try_new(vec![ok_card.clone(), ok_card], 1536, true, false, 1),
            Err(SplitBrainError::InvalidTelemetry)
        );
        Ok(())
    }

    #[test]
    fn merge_gate_enforces_drain_checkpoint_fifo_diary_and_novie_consent(
    ) -> Result<(), SplitBrainError> {
        let mut gate = SplitBrainMergeGate::new();

        // Diary/private taint is rejected outright on 2nd-brain registration.
        assert_eq!(
            gate.register_running_task("diary-task", true, false),
            Err(SplitBrainError::EmptySecondBrainViolation)
        );

        gate.register_running_task("task-a", false, false)?;
        gate.register_running_task("task-b", false, true)?;
        assert_eq!(gate.running_count(), 2);

        // Missing / invalid / expired consent fails closed when any task touches Novie runtime.
        assert_eq!(
            gate.request_merge(None, 100),
            Err(SplitBrainError::NovieConsentRequired)
        );
        let expired = valid_consent(10, 50);
        assert_eq!(
            gate.request_merge(Some(&expired), 100),
            Err(SplitBrainError::NovieConsentRequired)
        );
        let consent = valid_consent(10, 500);

        // While running, merge holds draining.
        assert_eq!(
            gate.request_merge(Some(&consent), 100)?,
            MergeDecision::HeldDraining {
                remaining_task_ids: vec!["task-a".to_owned(), "task-b".to_owned()],
            }
        );

        // Skipping states fails closed.
        assert_eq!(
            gate.save_checkpoint("task-a", DIGEST_A),
            Err(SplitBrainError::InvalidTransition)
        );
        assert_eq!(
            gate.queue_serial("task-a"),
            Err(SplitBrainError::InvalidTransition)
        );

        // Bad checkpoint digest fails closed.
        gate.mark_soft_stopped("task-a")?;
        assert_eq!(
            gate.save_checkpoint("task-a", "not-a-sha256"),
            Err(SplitBrainError::InvalidCheckpointDigest)
        );
        gate.save_checkpoint("task-a", DIGEST_A)?;

        // Enqueue task-b FIRST, then task-a -> FIFO preserves enqueue order [task-b, task-a].
        gate.mark_soft_stopped("task-b")?;
        gate.save_checkpoint("task-b", DIGEST_B)?;
        gate.queue_serial("task-b")?;

        // task-a still not queued -> still HeldDraining.
        assert_eq!(
            gate.request_merge(Some(&consent), 100)?,
            MergeDecision::HeldDraining {
                remaining_task_ids: vec!["task-a".to_owned()],
            }
        );

        gate.queue_serial("task-a")?;
        assert_eq!(gate.running_count(), 0);

        // All drained, checkpointed, queued serial + valid consent -> ReadyToMerge (max_concurrent_tasks == 1).
        assert_eq!(
            gate.request_merge(Some(&consent), 100)?,
            MergeDecision::ReadyToMerge {
                serial_queue_fifo: vec!["task-b".to_owned(), "task-a".to_owned()],
                max_concurrent_tasks: 1,
            }
        );

        // Defensive check: even if Diary taint were injected directly into gate state, merge refuses.
        if let Some(t) = gate.tasks.get_mut("task-a") {
            t.is_diary_or_private = true;
        }
        assert_eq!(
            gate.request_merge(Some(&consent), 100),
            Err(SplitBrainError::EmptySecondBrainViolation)
        );
        Ok(())
    }

    #[test]
    fn dynamic_split_planner_is_deterministic_overflow_safe_and_respects_reserves(
    ) -> Result<(), SplitBrainError> {
        let make_tel = |free_mib: u64, pinned: bool| -> Result<VramTelemetryPayload, SplitBrainError> {
            let total = 32_768;
            let used = total - free_mib;
            let c0 = CardVramSnapshot::try_new(0, total, used, free_mib, MIN_CARD_RESERVE_MIB, pinned)?;
            VramTelemetryPayload::try_new(vec![c0], MIN_CARD_RESERVE_MIB, true, false, 1)
        };

        // 16 KiB/token KV: 32,768 tokens = 512 MiB KV; base model = 8000 MiB -> extra replica = 8512 MiB.
        let kv_bpt = 16 * 1024;
        let base_mib = 8_000;

        // Abundant free VRAM (20,000 free -> 18,464 usable): fits 2 extra replicas (3 total brains).
        let p_multi = plan_dynamic_split_from_vram(
            &make_tel(20_000, true)?,
            32_768,
            kv_bpt,
            base_mib,
            65_536,
        )?;
        assert_eq!(p_multi.recommended_split_count, 3);
        assert_eq!(p_multi.context_budget_per_agent_tokens, 32_768);
        assert_eq!(p_multi.pre_split_action, PreSplitAction::None);

        // Tight for full 4096 MiB KV (64k * 64 KiB): 12,608 free -> 11,072 usable fits 75% compaction;
        // 11,584 free -> 10,048 usable fits 50% halve.
        let kv_big = 64 * 1024;
        let p_compact = plan_dynamic_split_from_vram(
            &make_tel(11_072 + MIN_CARD_RESERVE_MIB, true)?,
            65_536,
            kv_big,
            base_mib,
            65_536,
        )?;
        assert_eq!(p_compact.recommended_split_count, 2);
        assert_eq!(p_compact.context_budget_per_agent_tokens, 49_152);
        assert_eq!(p_compact.pre_split_action, PreSplitAction::CompactBeforeSplit);

        let p_halve = plan_dynamic_split_from_vram(
            &make_tel(10_048 + MIN_CARD_RESERVE_MIB, true)?,
            65_536,
            kv_big,
            base_mib,
            65_536,
        )?;
        assert_eq!(p_halve.recommended_split_count, 2);
        assert_eq!(p_halve.context_budget_per_agent_tokens, 32_768);
        assert_eq!(
            p_halve.pre_split_action,
            PreSplitAction::HalveContextBeforeSplit
        );

        // Insufficient VRAM even after halving -> HoldSingleBrain (never evicts user model / no SSD KV).
        let p_hold = plan_dynamic_split_from_vram(
            &make_tel(5_000, true)?,
            65_536,
            kv_big,
            base_mib,
            65_536,
        )?;
        assert_eq!(p_hold.recommended_split_count, 1);
        assert_eq!(p_hold.context_budget_per_agent_tokens, 65_536);
        assert_eq!(p_hold.pre_split_action, PreSplitAction::HoldSingleBrain);

        // Exact JSON camelCase on DynamicSplitPlan.
        let plan_json =
            serde_json::to_value(&p_hold).map_err(|_| SplitBrainError::InvalidPlanInput)?;
        assert_eq!(
            plan_json
                .get("recommendedSplitCount")
                .and_then(serde_json::Value::as_u64),
            Some(1)
        );
        assert_eq!(
            plan_json
                .get("contextBudgetPerAgentTokens")
                .and_then(serde_json::Value::as_u64),
            Some(65_536)
        );
        assert_eq!(
            plan_json
                .get("preSplitAction")
                .and_then(serde_json::Value::as_str),
            Some("hold_single_brain")
        );

        // Overflow safety fails closed instead of wrapping.
        assert_eq!(
            plan_dynamic_split_from_vram(&make_tel(20_000, true)?, u64::MAX, 2, 8_000, u64::MAX),
            Err(SplitBrainError::ArithmeticOverflow)
        );
        // Active > max context rejected.
        assert_eq!(
            plan_dynamic_split_from_vram(&make_tel(20_000, true)?, 100, kv_bpt, base_mib, 50),
            Err(SplitBrainError::InvalidPlanInput)
        );
        Ok(())
    }

    #[test]
    fn authoritative_consent_registry_enforces_ttl_bounds_revocation_and_sha256_only(
    ) -> Result<(), SplitBrainError> {
        let reg = AuthoritativeConsentRegistry::new();
        // Zero / excessive TTL or wrong scope or bad receipt ID rejected.
        assert_eq!(
            reg.issue_consent_receipt("bad", CONSENT_SCOPE_MERGE_NOVIE_RUNTIME, 1000, 10),
            Err(SplitBrainError::InvalidConsent)
        );
        assert_eq!(
            reg.issue_consent_receipt("consent-001", "wrong_scope", 1000, 10),
            Err(SplitBrainError::InvalidConsent)
        );
        assert_eq!(
            reg.issue_consent_receipt("consent-001", CONSENT_SCOPE_MERGE_NOVIE_RUNTIME, 0, 10),
            Err(SplitBrainError::InvalidConsent)
        );
        assert_eq!(
            reg.issue_consent_receipt(
                "consent-001",
                CONSENT_SCOPE_MERGE_NOVIE_RUNTIME,
                MAX_CONSENT_TTL_MS + 1,
                10
            ),
            Err(SplitBrainError::InvalidConsent)
        );

        let (receipt, token) = reg.issue_consent_receipt(
            "consent-001",
            CONSENT_SCOPE_MERGE_NOVIE_RUNTIME,
            5_000,
            1_000,
        )?;
        assert_eq!(token.len(), CONSENT_TOKEN_HEX_LEN);
        assert!(is_sha256_hex(&token));
        assert_eq!(receipt.issued_at_ms, 1_000);
        assert_eq!(receipt.expires_at_ms, 6_000);
        assert_eq!(reg.active_count(1_000)?, 1);
        assert_eq!(reg.active_count(6_000)?, 0);

        // Duplicate active receipt_id rejected.
        assert_eq!(
            reg.issue_consent_receipt("consent-001", CONSENT_SCOPE_MERGE_NOVIE_RUNTIME, 5_000, 1_000),
            Err(SplitBrainError::InvalidConsent)
        );

        // Revocation invalidates immediately.
        assert!(reg.revoke_consent("consent-001")?);
        assert_eq!(reg.active_count(1_500)?, 0);
        assert!(!reg.revoke_consent("consent-001")?);

        // Bounded capacity enforced.
        for i in 0..MAX_CONSENT_RECEIPTS {
            let id = format!("cap-{i:04}");
            let _ = reg.issue_consent_receipt(&id, CONSENT_SCOPE_MERGE_NOVIE_RUNTIME, 5_000, 10_000)?;
        }
        assert_eq!(
            reg.issue_consent_receipt("cap-overflow", CONSENT_SCOPE_MERGE_NOVIE_RUNTIME, 5_000, 10_000),
            Err(SplitBrainError::CapacityExceeded)
        );
        Ok(())
    }

    #[test]
    fn origin_and_content_type_validators_reject_non_canonical_inputs() {
        assert!(is_valid_https_origin("https://engine.example.test"));
        assert!(is_valid_https_origin("https://engine.example.test:8443"));
        for bad in [
            "",
            "http://engine.example.test",
            "https://Engine.example.test",
            "https://engine.example.test:443",
            "https://engine.example.test:08443",
            "https://engine.example.test:0",
            "https://..",
            "https://-a.example.test",
            "https://a-.example.test",
            "https://a..b.example.test",
            "https://engine.example.test/path",
        ] {
            assert!(!is_valid_https_origin(bad), "expected reject for {bad}");
        }

        for good_ct in ["application/json", "application/json; charset=utf-8"] {
            let mut h = HeaderMap::new();
            h.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(good_ct),
            );
            assert!(has_json_content_type(&h), "expected accept for {good_ct}");
        }
        for bad_ct in [
            "text/plain",
            "application/json;",
            "application/json; charset=utf-8; charset=utf-8",
            "application/json; char set = utf-8",
            "application/json; charset=latin1",
        ] {
            let mut h = HeaderMap::new();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static(bad_ct));
            assert!(!has_json_content_type(&h), "expected reject for {bad_ct}");
        }
    }
}
