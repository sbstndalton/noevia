//! Split-brain VRAM telemetry, safe merge-to-one-brain gate, deterministic dynamic split
//! planner, and fail-closed Axum handler layer (Goal Item 79 Slices 1–2, matching Harness `H118`
//! `splitBrainMerge/` contract).
//!
//! Strictly OFF by default (`NOEVIA_SPLIT_BRAIN_VRAM` unset or empty) and NOT wired to any live
//! HTTP route. Zero `std::fs`, zero GPU or host mutations, zero network calls, zero live Novie edits.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use axum::routing::any;
use axum::Router;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use server_auth::{Credential, Identity, Role};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::Arc;

/// Environment switch enabling split-brain VRAM telemetry & merge gating (unset or empty = OFF).
pub const SPLIT_BRAIN_VRAM_ENV: &str = "NOEVIA_SPLIT_BRAIN_VRAM";

/// Hard minimum free VRAM reserve per GPU card in MiB (1.5 GiB/card; cannot be lowered).
pub const MIN_CARD_RESERVE_MIB: u64 = 1536;

/// Hard upper bounds preventing unbounded memory growth or arithmetic abuse.
pub const MAX_CARDS: usize = 32;
pub const MAX_SPLIT_AGENTS: u32 = 8;
pub const MAX_TRACKED_TASKS: usize = 256;
pub const MAX_ID_LEN: usize = 64;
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
    CapacityExceeded,
    InvalidPlanInput,
    ArithmeticOverflow,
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
            Self::CapacityExceeded => "capacity_exceeded",
            Self::InvalidPlanInput => "invalid_plan_input",
            Self::ArithmeticOverflow => "arithmetic_overflow",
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

/// Shared state for [`split_brain_vram_router`] (NOT mounted to any live server route yet).
#[derive(Clone)]
pub struct SplitBrainVramState {
    pub config: SplitBrainVramConfig,
    /// Exact canonical lowercase HTTPS origin permitted on `POST` requests.
    /// Empty or non-HTTPS fails closed (`403`).
    pub expected_origin: String,
    pub auth: Arc<dyn SplitBrainAuth>,
}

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
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'))
    {
        return false;
    }
    match port {
        None => true,
        Some(p) => {
            !p.is_empty()
                && p.bytes().all(|b| b.is_ascii_digit())
                && p.parse::<u16>().is_ok_and(|n| n > 0 && n != 443)
        }
    }
}

fn has_json_content_type(headers: &HeaderMap) -> bool {
    let Ok(Some(raw)) = single_header_str(headers, header::CONTENT_TYPE.as_str()) else {
        return false;
    };
    let mut parts = raw.split(';').map(|s| s.trim().to_ascii_lowercase());
    let Some(media) = parts.next() else {
        return false;
    };
    if media != "application/json" {
        return false;
    }
    for param in parts {
        if param.is_empty() {
            continue;
        }
        let compact: String = param.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        if compact != "charset=utf-8" {
            return false;
        }
    }
    true
}

fn authenticate_and_check_csrf(
    state: &SplitBrainVramState,
    headers: &HeaderMap,
) -> Result<Identity, Box<Response<Body>>> {
    // Reject any Authorization header outright (prevents Bearer/API-key confusion).
    if headers.contains_key(header::AUTHORIZATION) {
        return Err(Box::new(error_response(
            StatusCode::FORBIDDEN,
            "bearer_forbidden",
        )));
    }
    let identity = state
        .auth
        .authenticate(headers)
        .map_err(|status| Box::new(error_response(status, "unauthorized")))?;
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
            Err(_) => {
                return Err(Box::new(error_response(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "payload_too_large",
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

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SubmittedSplitTask {
    id: String,
    state: TaskState,
    #[serde(default)]
    checkpoint_sha256: Option<String>,
    is_diary_or_private: bool,
    touches_novie_runtime: bool,
    #[serde(default)]
    enqueue_order: Option<u64>,
}

struct MergeGateRequest {
    tasks: Vec<SubmittedSplitTask>,
    novie_consent_receipt: Option<NovieConsentReceipt>,
    now_ms: u64,
}

impl<'de> Deserialize<'de> for MergeGateRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &["tasks", "novieConsentReceipt", "nowMs"];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = MergeGateRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object describing a split-brain merge gate request")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut tasks: Option<Vec<SubmittedSplitTask>> = None;
                let mut novie_consent_receipt: Option<Option<NovieConsentReceipt>> = None;
                let mut now_ms: Option<u64> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "tasks" => {
                            if tasks.is_some() {
                                return Err(de::Error::duplicate_field("tasks"));
                            }
                            tasks = Some(map.next_value()?);
                        }
                        "novieConsentReceipt" => {
                            if novie_consent_receipt.is_some() {
                                return Err(de::Error::duplicate_field("novieConsentReceipt"));
                            }
                            novie_consent_receipt = Some(map.next_value()?);
                        }
                        "nowMs" => {
                            if now_ms.is_some() {
                                return Err(de::Error::duplicate_field("nowMs"));
                            }
                            now_ms = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(MergeGateRequest {
                    tasks: tasks.ok_or_else(|| de::Error::missing_field("tasks"))?,
                    novie_consent_receipt: novie_consent_receipt.unwrap_or(None),
                    now_ms: now_ms.ok_or_else(|| de::Error::missing_field("nowMs"))?,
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
    State(state): State<SplitBrainVramState>,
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

/// `POST /merge-gate`: evaluates [`SplitBrainMergeGate`] against submitted tasks and optional
/// [`NovieConsentReceipt`]:
/// - `403` on `EmptySecondBrainViolation` or `NovieConsentRequired`
/// - `409` with `HeldDraining { remainingTaskIds }` while any task is incomplete
/// - `200` with `ReadyToMerge { serialQueueFifo, maxConcurrentTasks: 1 }` once cleanly drained
pub async fn serve_split_brain_merge_check(
    State(state): State<SplitBrainVramState>,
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
    if parsed.tasks.len() > MAX_TRACKED_TASKS {
        return error_response(
            StatusCode::BAD_REQUEST,
            SplitBrainError::CapacityExceeded.code(),
        );
    }

    let mut gate = SplitBrainMergeGate::new();
    let mut to_queue: Vec<(u64, String)> = Vec::new();
    let mut seen_order: HashSet<u64> = HashSet::new();

    for task in &parsed.tasks {
        if let Err(err) =
            gate.register_running_task(&task.id, task.is_diary_or_private, task.touches_novie_runtime)
        {
            let status = if err == SplitBrainError::EmptySecondBrainViolation {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::BAD_REQUEST
            };
            return error_response(status, err.code());
        }
        match task.state {
            TaskState::Running => {
                if task.checkpoint_sha256.is_some() || task.enqueue_order.is_some() {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        SplitBrainError::InvalidTransition.code(),
                    );
                }
            }
            TaskState::SoftStopped => {
                if task.checkpoint_sha256.is_some() || task.enqueue_order.is_some() {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        SplitBrainError::InvalidTransition.code(),
                    );
                }
                if let Err(err) = gate.mark_soft_stopped(&task.id) {
                    return error_response(StatusCode::BAD_REQUEST, err.code());
                }
            }
            TaskState::CheckpointSaved => {
                if task.enqueue_order.is_some() {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        SplitBrainError::InvalidTransition.code(),
                    );
                }
                let Some(digest) = task.checkpoint_sha256.as_deref() else {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        SplitBrainError::InvalidCheckpointDigest.code(),
                    );
                };
                if let Err(err) = gate
                    .mark_soft_stopped(&task.id)
                    .and_then(|()| gate.save_checkpoint(&task.id, digest))
                {
                    return error_response(StatusCode::BAD_REQUEST, err.code());
                }
            }
            TaskState::QueuedSerial => {
                let Some(digest) = task.checkpoint_sha256.as_deref() else {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        SplitBrainError::InvalidCheckpointDigest.code(),
                    );
                };
                let Some(order) = task.enqueue_order else {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        SplitBrainError::InvalidTransition.code(),
                    );
                };
                if !seen_order.insert(order) {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        SplitBrainError::InvalidTransition.code(),
                    );
                }
                if let Err(err) = gate
                    .mark_soft_stopped(&task.id)
                    .and_then(|()| gate.save_checkpoint(&task.id, digest))
                {
                    return error_response(StatusCode::BAD_REQUEST, err.code());
                }
                to_queue.push((order, task.id.clone()));
            }
        }
    }

    to_queue.sort_by_key(|(order, _)| *order);
    for (_, id) in to_queue {
        if let Err(err) = gate.queue_serial(&id) {
            return error_response(StatusCode::BAD_REQUEST, err.code());
        }
    }

    match gate.request_merge(parsed.novie_consent_receipt.as_ref(), parsed.now_ms) {
        Ok(decision @ MergeDecision::ReadyToMerge { .. }) => {
            json_response(StatusCode::OK, &decision)
        }
        Ok(decision @ MergeDecision::HeldDraining { .. }) => {
            json_response(StatusCode::CONFLICT, &decision)
        }
        Err(err @ (SplitBrainError::EmptySecondBrainViolation | SplitBrainError::NovieConsentRequired)) => {
            error_response(StatusCode::FORBIDDEN, err.code())
        }
        Err(err) => error_response(StatusCode::BAD_REQUEST, err.code()),
    }
}

async fn serve_split_brain_not_found() -> Response<Body> {
    error_response(StatusCode::NOT_FOUND, "not_found")
}

/// Build the fail-closed split-brain VRAM Axum [`Router`] (NOT wired to any live server route yet).
pub fn split_brain_vram_router(state: SplitBrainVramState) -> Router {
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

        // Tight for full 4096 MiB KV (64k * 64 KiB): 11,536 free -> 10,000 usable (< 12,096 needed).
        // 75% compaction (48k = 3072 MiB KV -> 11,072 needed) still too tight;
        // 50% halve (32k = 2048 MiB KV -> 10,048 needed) slightly over; bump usable to 10,048 -> Halve.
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
}
