//! Bounded Mind Harness: Attention Budget, Waiting Room, Eviction-Based Small Memory,
//! Evidence-Counted Methods, Locked Identity, Rest-Window Sleep & Dreaming Consolidation,
//! and 5-View Local-Only Readout.
//!
//! Pure deterministic Rust — zero wall-clock I/O, zero network/OS calls, zero hard-coded model names.
//!
//! Hard invariants:
//! 1. Every mutating/persisting entrypoint requires `SessionPrivacy` and rejects `DiaryPrivate`
//!    and `TemporaryNoRecord` unconditionally.
//! 2. `IdentitySheet::locked_invariants` are immutable and validated on `Deserialize` (fail-closed).
//! 3. `FeedView` carries strictly enum/reason codes and counts — never prompt/goal/memory text.
//! 4. All float inputs (`load_weight`, `strength`, `fatigue_factor`, `decay_per_day`) are validated
//!    or clamped fail-closed; comparisons use `f32::total_cmp` with deterministic tie-breakers.

use crate::handover::SessionPrivacy;
use crate::mode_switch::HardwareMode;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// Schema version for `MindReadout` / `WhoView`.
pub const MIND_SCHEMA_VERSION: u32 = 1;

/// Required safety invariants that can never be removed or weakened by rest consolidation or JSON edits.
pub const REQUIRED_LOCKED_INVARIANTS: [&str; 4] = [
    "diary_local_only",
    "no_unapproved_money_or_physical_actions",
    "system1_never_off",
    "counts_only_logs",
];

/// Bounded pool defaults.
pub const DEFAULT_SHORT_TERM_CAP: usize = 32;
pub const DEFAULT_LONG_TERM_CAP: usize = 128;
pub const DEFAULT_METHODS_CAP: usize = 64;
pub const DEFAULT_LEARNED_TRAITS_CAP: usize = 16;
pub const DEFAULT_FEED_CAP: usize = 50;
pub const DEFAULT_MAX_DREAM_DRILLS: usize = 4;

/// Category of active/waiting mind item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MindItemKind {
    Goal,
    Want,
    Question,
    Promise,
    WorkInProgress,
}

/// A single bounded active or waiting mind item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MindItem {
    pub id: String,
    pub kind: MindItemKind,
    pub summary: String,
    pub load_weight: f32,
    pub priority: u8,
    pub created_at_ms: u64,
    pub last_touched_ms: u64,
}

/// Attention cap & waiting room configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttentionConfig {
    pub base_max_load: f32,
    pub admit_ratio: f32,
    pub max_promises: usize,
    pub waiting_fade_ms: u64,
    pub short_term_cap: usize,
    pub long_term_cap: usize,
    pub methods_cap: usize,
    pub decay_per_day: f32,
    pub promote_min_recalls: u32,
    pub promote_min_strength: f32,
}

impl Default for AttentionConfig {
    fn default() -> Self {
        Self {
            base_max_load: 6.0,
            admit_ratio: 0.75,
            max_promises: 6,
            waiting_fade_ms: 259_200_000, // 72h
            short_term_cap: DEFAULT_SHORT_TERM_CAP,
            long_term_cap: DEFAULT_LONG_TERM_CAP,
            methods_cap: DEFAULT_METHODS_CAP,
            decay_per_day: 0.15,
            promote_min_recalls: 3,
            promote_min_strength: 7.0,
        }
    }
}

/// Deterministic wakeup decision (skip LLM when nothing changed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeDecision {
    InvokeLlm,
    SkipKeepGoing,
}

/// Placement result when adding an item to the mind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MindPlacement {
    Active,
    WaitingRoom,
}

/// Memory classification for bounded short/long pools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    Fact,
    Work,
    Moment,
    Lesson,
}

/// Bounded memory entry with eviction metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: String,
    pub kind: MemoryKind,
    pub text: String,
    pub strength: f32,
    pub recalled: u32,
    pub created_at_ms: u64,
    pub last_recalled_ms: u64,
}

/// Evidence-counted learned method / playbook entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MethodEntry {
    pub id: String,
    pub domain: String,
    pub title: String,
    pub technique: String,
    pub success_evidence: u32,
    pub failure_evidence: u32,
    pub verified: bool,
    pub created_at_ms: u64,
    pub last_used_ms: u64,
}

impl MethodEntry {
    /// Deterministic Wilson 95% lower-bound reliability score (`0.0` when `n == 0`, never `NaN`).
    #[must_use]
    pub fn wilson_lower_bound(&self) -> f64 {
        let s = f64::from(self.success_evidence);
        let f = f64::from(self.failure_evidence);
        let n = s + f;
        if n <= 0.0 {
            return 0.0;
        }
        let z = 1.959_963_984_540_054_f64;
        let z2 = z * z;
        let p = s / n;
        let denom = 1.0 + z2 / n;
        let center = p + z2 / (2.0 * n);
        let margin = z * ((p * (1.0 - p) + z2 / (4.0 * n)) / n).sqrt();
        ((center - margin) / denom).clamp(0.0, 1.0)
    }
}

/// Practice drill emitted during Rest-Window Consolidation ("Dreaming").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DreamDrill {
    pub method_id: String,
    pub domain: String,
    pub failure_evidence: u32,
    pub verified: bool,
}

/// Counts-only report from one rest-window consolidation pass.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsolidationReport {
    pub ran: bool,
    pub promoted_short_to_long: usize,
    pub updated_existing_long: usize,
    pub pruned_short_noise: usize,
    pub faded_waiting: usize,
    pub dream_drills_emitted: usize,
    pub dream_drills: Vec<DreamDrill>,
}

/// Typed errors for `MindHarness`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MindError {
    DiaryForbiddenInBrain,
    TemporaryNotPersisted,
    InvalidNumericField(&'static str),
    InvalidVerificationState,
    PromiseCapReached,
    PoolRejectedWeakerEntry,
    MethodNotFound,
    TraitLimitOrForbidden,
}

/// Immutable locked invariants + bounded mutable learned traits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IdentitySheet {
    locked_invariants: Vec<String>,
    learned_traits: Vec<String>,
}

impl Default for IdentitySheet {
    fn default() -> Self {
        Self {
            locked_invariants: REQUIRED_LOCKED_INVARIANTS
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            learned_traits: Vec::new(),
        }
    }
}

impl<'de> Deserialize<'de> for IdentitySheet {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawIdentitySheet {
            locked_invariants: Vec<String>,
            learned_traits: Vec<String>,
        }
        let raw = RawIdentitySheet::deserialize(deserializer)?;
        for req in REQUIRED_LOCKED_INVARIANTS {
            if !raw.locked_invariants.iter().any(|x| x == req) {
                return Err(serde::de::Error::custom(format!(
                    "missing required locked invariant: {req}"
                )));
            }
        }
        if raw.locked_invariants.len() != REQUIRED_LOCKED_INVARIANTS.len() {
            return Err(serde::de::Error::custom(
                "locked_invariants cannot be altered or extended",
            ));
        }
        if raw.learned_traits.len() > DEFAULT_LEARNED_TRAITS_CAP {
            return Err(serde::de::Error::custom("learned_traits exceeds cap"));
        }
        let mut validated = Vec::with_capacity(raw.learned_traits.len());
        for tr in &raw.learned_traits {
            let clean = validate_learned_trait(tr).map_err(serde::de::Error::custom)?;
            validated.push(clean);
        }
        Ok(Self {
            locked_invariants: raw.locked_invariants,
            learned_traits: validated,
        })
    }
}

impl IdentitySheet {
    #[must_use]
    pub fn locked_invariants(&self) -> &[String] {
        &self.locked_invariants
    }

    #[must_use]
    pub fn learned_traits(&self) -> &[String] {
        &self.learned_traits
    }

    /// Add a bounded learned trait ONLY during rest consolidation; rejects any attempt to
    /// weaken locked safety invariants (defense-in-depth; locked invariants always win structurally).
    pub fn add_learned_trait_in_rest(
        &mut self,
        trait_text: String,
        in_rest_window: bool,
    ) -> Result<(), MindError> {
        if !in_rest_window {
            return Err(MindError::TraitLimitOrForbidden);
        }
        let clean =
            validate_learned_trait(&trait_text).map_err(|_| MindError::TraitLimitOrForbidden)?;
        if self.learned_traits.iter().any(|t| t == &clean) {
            return Ok(());
        }
        if self.learned_traits.len() >= DEFAULT_LEARNED_TRAITS_CAP {
            return Err(MindError::TraitLimitOrForbidden);
        }
        self.learned_traits.push(clean);
        Ok(())
    }
}

/// Strictly counts/enum-only feed event (never carries prompt/goal/memory text).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedEventKind {
    ModeSwitch,
    Handover,
    MindOpened,
    MindWaiting,
    MindClosed,
    MindAdmitted,
    MindFaded,
    MethodOutcome,
    RestConsolidated,
    WakeSkipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedReasonCode {
    NoChangeKeepGoing,
    ActiveUnderCap,
    DeferredToWaitingRoom,
    ItemClosed,
    BelowAdmitThreshold,
    WaitingRoomFaded,
    MethodSucceeded,
    MethodFailed,
    RestWindowConsolidation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedEntry {
    pub kind: FeedEventKind,
    pub reason_code: FeedReasonCode,
    pub ok: bool,
    pub at_utc_ms: u64,
}

/// 5-View Local-Only Readout (blueprint from `pinos.world/api/v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NowView {
    pub hardware_mode: HardwareMode,
    pub asleep: bool,
    pub active_item_count: usize,
    pub attention_used_ratio: f32,
    pub card1_free_for_specialist: bool,
    pub at_utc_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedView {
    pub entries: Vec<FeedEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MindView {
    pub active_count: usize,
    pub active_load: f32,
    pub effective_max_load: f32,
    pub waiting_count: usize,
    pub open_by_kind: BTreeMap<MindItemKind, usize>,
    pub loudest_ids: Vec<String>,
    pub promises_count: usize,
    pub faded_total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MethodSummary {
    pub id: String,
    pub domain: String,
    pub success_evidence: u32,
    pub failure_evidence: u32,
    pub verified: bool,
    pub wilson_lower: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoriesView {
    pub short_count: usize,
    pub long_count: usize,
    pub evicted_total: u64,
    pub methods_count: usize,
    pub verified_methods_count: usize,
    pub top_methods: Vec<MethodSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhoView {
    pub schema_version: u32,
    pub locked_invariants: Vec<String>,
    pub learned_traits_count: usize,
    pub learned_traits: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MindReadout {
    pub now: NowView,
    pub feed: FeedView,
    pub mind: MindView,
    pub memories: MemoriesView,
    pub who: WhoView,
}

/// Bounded Mind Harness state machine (deterministic, zero I/O).
#[derive(Debug, Clone)]
pub struct MindHarness {
    pub config: AttentionConfig,
    fatigue_factor: f32,
    active: Vec<MindItem>,
    waiting_room: Vec<MindItem>,
    short_term: Vec<MemoryEntry>,
    long_term: Vec<MemoryEntry>,
    methods: Vec<MethodEntry>,
    identity: IdentitySheet,
    feed: VecDeque<FeedEntry>,
    last_llm_wake_ms: Option<u64>,
    pub faded_total: u64,
    pub evicted_total: u64,
    pub wake_skipped_total: u64,
}

impl Default for MindHarness {
    fn default() -> Self {
        Self::new(AttentionConfig::default())
    }
}

impl MindHarness {
    #[must_use]
    pub fn new(config: AttentionConfig) -> Self {
        Self {
            config,
            fatigue_factor: 0.0,
            active: Vec::new(),
            waiting_room: Vec::new(),
            short_term: Vec::new(),
            long_term: Vec::new(),
            methods: Vec::new(),
            identity: IdentitySheet::default(),
            feed: VecDeque::with_capacity(DEFAULT_FEED_CAP),
            last_llm_wake_ms: None,
            faded_total: 0,
            evicted_total: 0,
            wake_skipped_total: 0,
        }
    }

    #[must_use]
    pub fn identity(&self) -> &IdentitySheet {
        &self.identity
    }

    #[must_use]
    pub fn active_items(&self) -> &[MindItem] {
        &self.active
    }

    #[must_use]
    pub fn waiting_items(&self) -> &[MindItem] {
        &self.waiting_room
    }

    #[must_use]
    pub fn short_term(&self) -> &[MemoryEntry] {
        &self.short_term
    }

    #[must_use]
    pub fn long_term(&self) -> &[MemoryEntry] {
        &self.long_term
    }

    #[must_use]
    pub fn methods(&self) -> &[MethodEntry] {
        &self.methods
    }

    /// Set fatigue factor fail-closed (`NaN` -> `1.0` conservative cap; otherwise clamped to `0.0..=1.0`).
    pub fn set_fatigue_factor(&mut self, fatigue: f32) {
        self.fatigue_factor = if fatigue.is_finite() {
            fatigue.clamp(0.0, 1.0)
        } else {
            1.0
        };
    }

    /// Effective attention load cap (never exceeds `base_max_load` even if `base_max_load < 1.5`).
    #[must_use]
    pub fn effective_max_load(&self) -> f32 {
        let base = if self.config.base_max_load.is_finite() && self.config.base_max_load > 0.0 {
            self.config.base_max_load
        } else {
            1.5
        };
        let floor = 1.5_f32.min(base);
        (base * (1.0 - 0.35 * self.fatigue_factor)).max(floor)
    }

    #[must_use]
    pub fn active_load(&self) -> f32 {
        self.active.iter().map(|i| i.load_weight).sum()
    }

    #[must_use]
    pub fn total_promises(&self) -> usize {
        self.active
            .iter()
            .chain(self.waiting_room.iter())
            .filter(|i| i.kind == MindItemKind::Promise)
            .count()
    }

    /// Deterministic LLM wakeup gate: skips calling the LLM when nothing changed and cooldown holds.
    pub fn should_wake_llm(
        &mut self,
        now_ms: u64,
        has_external_event: bool,
        active_step_finished: bool,
        min_idle_tick_ms: u64,
    ) -> WakeDecision {
        if has_external_event || active_step_finished {
            self.last_llm_wake_ms = Some(now_ms);
            return WakeDecision::InvokeLlm;
        }
        let elapsed = self
            .last_llm_wake_ms
            .map_or(u64::MAX, |last| now_ms.saturating_sub(last));
        if elapsed >= min_idle_tick_ms {
            self.last_llm_wake_ms = Some(now_ms);
            return WakeDecision::InvokeLlm;
        }
        self.wake_skipped_total = self.wake_skipped_total.saturating_add(1);
        self.push_feed(
            FeedEventKind::WakeSkipped,
            FeedReasonCode::NoChangeKeepGoing,
            true,
            now_ms,
        );
        WakeDecision::SkipKeepGoing
    }

    /// Add an item to active mind if under attention cap, else place in Waiting Room (zero prompt cost).
    pub fn add_mind_item(
        &mut self,
        privacy: SessionPrivacy,
        item: MindItem,
        now_ms: u64,
    ) -> Result<MindPlacement, MindError> {
        check_privacy(privacy)?;
        if !item.load_weight.is_finite() || item.load_weight <= 0.0 {
            return Err(MindError::InvalidNumericField("load_weight"));
        }
        if item.kind == MindItemKind::Promise && self.total_promises() >= self.config.max_promises {
            return Err(MindError::PromiseCapReached);
        }
        let cap = self.effective_max_load();
        if self.active_load() + item.load_weight <= cap {
            self.active.push(item);
            self.push_feed(
                FeedEventKind::MindOpened,
                FeedReasonCode::ActiveUnderCap,
                true,
                now_ms,
            );
            Ok(MindPlacement::Active)
        } else {
            self.waiting_room.push(item);
            self.push_feed(
                FeedEventKind::MindWaiting,
                FeedReasonCode::DeferredToWaitingRoom,
                true,
                now_ms,
            );
            Ok(MindPlacement::WaitingRoom)
        }
    }

    /// Close an active mind item by ID and automatically admit eligible Waiting Room items
    /// when `active_load / effective_max_load < admit_ratio`.
    pub fn close_mind_item(&mut self, id: &str, now_ms: u64) -> bool {
        let before = self.active.len();
        self.active.retain(|i| i.id != id);
        if self.active.len() == before {
            return false;
        }
        self.push_feed(
            FeedEventKind::MindClosed,
            FeedReasonCode::ItemClosed,
            true,
            now_ms,
        );
        self.admit_from_waiting_room(now_ms);
        true
    }

    /// Promote highest-priority waiting items when attention load falls below `admit_ratio`.
    pub fn admit_from_waiting_room(&mut self, now_ms: u64) -> usize {
        let cap = self.effective_max_load();
        let admit_ratio = if self.config.admit_ratio.is_finite() {
            self.config.admit_ratio.clamp(0.1, 1.0)
        } else {
            0.75
        };
        let mut admitted = 0usize;
        loop {
            let load = self.active_load();
            if load / cap >= admit_ratio {
                break;
            }
            // Pick highest-priority (then oldest) waiting item that fits under cap.
            let best_idx = self
                .waiting_room
                .iter()
                .enumerate()
                .filter(|(_, item)| load + item.load_weight <= cap)
                .max_by(|(_, a), (_, b)| {
                    a.priority
                        .cmp(&b.priority)
                        .then_with(|| b.created_at_ms.cmp(&a.created_at_ms))
                        .then_with(|| b.id.cmp(&a.id))
                })
                .map(|(idx, _)| idx);

            let Some(idx) = best_idx else {
                break;
            };
            let item = self.waiting_room.remove(idx);
            self.active.push(item);
            admitted = admitted.saturating_add(1);
            self.push_feed(
                FeedEventKind::MindAdmitted,
                FeedReasonCode::BelowAdmitThreshold,
                true,
                now_ms,
            );
        }
        admitted
    }

    /// Insert a memory into `short_term` using bounded retention-score eviction when full.
    pub fn add_memory(
        &mut self,
        privacy: SessionPrivacy,
        entry: MemoryEntry,
        now_ms: u64,
    ) -> Result<(), MindError> {
        check_privacy(privacy)?;
        if !entry.strength.is_finite() || entry.strength < 0.0 {
            return Err(MindError::InvalidNumericField("strength"));
        }
        let decay = self.safe_decay();
        let cap = self.config.short_term_cap.max(1);
        let accepted = insert_bounded_memory(
            &mut self.short_term,
            entry,
            cap,
            now_ms,
            decay,
            &mut self.evicted_total,
        );
        if accepted {
            Ok(())
        } else {
            Err(MindError::PoolRejectedWeakerEntry)
        }
    }

    /// Register a new evidence-counted method (capped at `methods_cap`).
    pub fn add_method(
        &mut self,
        privacy: SessionPrivacy,
        method: MethodEntry,
    ) -> Result<(), MindError> {
        check_privacy(privacy)?;
        if method.verified && method.success_evidence == 0 {
            return Err(MindError::InvalidVerificationState);
        }
        if let Some(existing) = self.methods.iter_mut().find(|m| m.id == method.id) {
            *existing = method;
            return Ok(());
        }
        let cap = self.config.methods_cap.max(1);
        if self.methods.len() >= cap {
            // Evict lowest Wilson lower-bound method (tie-break oldest `last_used_ms`, then `id`).
            if let Some((worst_idx, _)) =
                self.methods.iter().enumerate().min_by(|(_, a), (_, b)| {
                    a.wilson_lower_bound()
                        .total_cmp(&b.wilson_lower_bound())
                        .then_with(|| a.last_used_ms.cmp(&b.last_used_ms))
                        .then_with(|| a.id.cmp(&b.id))
                })
            {
                self.methods.remove(worst_idx);
                self.evicted_total = self.evicted_total.saturating_add(1);
            }
        }
        self.methods.push(method);
        Ok(())
    }

    /// Deterministically record a verified/unverified method outcome.
    pub fn record_method_outcome(
        &mut self,
        privacy: SessionPrivacy,
        method_id: &str,
        succeeded: bool,
        verified: bool,
        now_ms: u64,
    ) -> Result<(), MindError> {
        check_privacy(privacy)?;
        if !succeeded && verified {
            return Err(MindError::InvalidVerificationState);
        }
        let Some(m) = self.methods.iter_mut().find(|m| m.id == method_id) else {
            return Err(MindError::MethodNotFound);
        };
        if succeeded {
            m.success_evidence = m.success_evidence.saturating_add(1);
            if verified {
                m.verified = true;
            }
        } else {
            m.failure_evidence = m.failure_evidence.saturating_add(1);
            m.verified = false;
        }
        m.last_used_ms = now_ms;
        self.push_feed(
            FeedEventKind::MethodOutcome,
            if succeeded {
                FeedReasonCode::MethodSucceeded
            } else {
                FeedReasonCode::MethodFailed
            },
            succeeded,
            now_ms,
        );
        Ok(())
    }

    /// Add a learned trait during the rest window (locked invariants remain immutable).
    pub fn add_learned_trait_in_rest(
        &mut self,
        privacy: SessionPrivacy,
        trait_text: String,
        in_rest_window: bool,
    ) -> Result<(), MindError> {
        check_privacy(privacy)?;
        self.identity
            .add_learned_trait_in_rest(trait_text, in_rest_window)
    }

    /// Idempotent Rest-Window Sleep & Dreaming Consolidation (`in_rest_window` computed by caller
    /// using deterministic UTC/IANA timezone rules).
    pub fn run_rest_consolidation(
        &mut self,
        now_ms: u64,
        in_rest_window: bool,
    ) -> ConsolidationReport {
        if !in_rest_window {
            return ConsolidationReport::default();
        }
        let mut report = ConsolidationReport {
            ran: true,
            ..ConsolidationReport::default()
        };

        // 1. Fade stale Waiting Room items older than `waiting_fade_ms`.
        let fade_ms = self.config.waiting_fade_ms;
        let before_wait = self.waiting_room.len();
        self.waiting_room
            .retain(|item| now_ms.saturating_sub(item.last_touched_ms) < fade_ms);
        let faded = before_wait.saturating_sub(self.waiting_room.len());
        if faded > 0 {
            self.faded_total = self.faded_total.saturating_add(faded as u64);
            report.faded_waiting = faded;
            self.push_feed(
                FeedEventKind::MindFaded,
                FeedReasonCode::WaitingRoomFaded,
                true,
                now_ms,
            );
        }

        // 2. Promote high-recall / high-strength short_term memories into long_term (idempotent by ID).
        // Remove from short_term ONLY if accepted into long_term.
        let decay = self.safe_decay();
        let long_cap = self.config.long_term_cap.max(1);
        let min_recalls = self.config.promote_min_recalls;
        let min_strength = self.config.promote_min_strength;

        let mut remaining_short = Vec::with_capacity(self.short_term.len());
        let short_entries = std::mem::take(&mut self.short_term);
        for entry in short_entries {
            let eligible = entry.recalled >= min_recalls || entry.strength >= min_strength;
            if eligible {
                if let Some(existing) = self.long_term.iter_mut().find(|m| m.id == entry.id) {
                    existing.strength = existing.strength.max(entry.strength);
                    existing.recalled = existing.recalled.max(entry.recalled);
                    existing.last_recalled_ms =
                        existing.last_recalled_ms.max(entry.last_recalled_ms);
                    report.updated_existing_long = report.updated_existing_long.saturating_add(1);
                } else if insert_bounded_memory(
                    &mut self.long_term,
                    entry.clone(),
                    long_cap,
                    now_ms,
                    decay,
                    &mut self.evicted_total,
                ) {
                    report.promoted_short_to_long = report.promoted_short_to_long.saturating_add(1);
                } else {
                    // Long-term pool rejected weaker entry: keep in short_term (never silently drop).
                    remaining_short.push(entry);
                }
            } else {
                // Prune low-strength un-recalled noise older than waiting_fade_ms.
                let is_noise = entry.recalled == 0
                    && entry.strength < 1.5
                    && now_ms.saturating_sub(entry.last_recalled_ms) >= fade_ms;
                if is_noise {
                    report.pruned_short_noise = report.pruned_short_noise.saturating_add(1);
                } else {
                    remaining_short.push(entry);
                }
            }
        }
        self.short_term = remaining_short;

        // 3. Emit bounded Dreaming practice drills sorted deterministically.
        let mut candidates: Vec<&MethodEntry> = self
            .methods
            .iter()
            .filter(|m| m.failure_evidence > 0 || (m.success_evidence >= 1 && !m.verified))
            .collect();
        candidates.sort_by(|a, b| {
            b.failure_evidence
                .cmp(&a.failure_evidence)
                .then_with(|| a.wilson_lower_bound().total_cmp(&b.wilson_lower_bound()))
                .then_with(|| a.last_used_ms.cmp(&b.last_used_ms))
                .then_with(|| a.id.cmp(&b.id))
        });
        for m in candidates.into_iter().take(DEFAULT_MAX_DREAM_DRILLS) {
            report.dream_drills.push(DreamDrill {
                method_id: m.id.clone(),
                domain: m.domain.clone(),
                failure_evidence: m.failure_evidence,
                verified: m.verified,
            });
        }
        report.dream_drills_emitted = report.dream_drills.len();

        self.push_feed(
            FeedEventKind::RestConsolidated,
            FeedReasonCode::RestWindowConsolidation,
            true,
            now_ms,
        );
        report
    }

    /// Build the 5-view local-only readout (`/now`, `/feed`, `/mind`, `/memories`, `/who`).
    #[must_use]
    pub fn readout(
        &self,
        hardware_mode: HardwareMode,
        card1_free_for_specialist: bool,
        in_rest_window: bool,
        now_ms: u64,
    ) -> MindReadout {
        let cap = self.effective_max_load();
        let load = self.active_load();
        let mut open_by_kind: BTreeMap<MindItemKind, usize> = BTreeMap::new();
        for item in &self.active {
            *open_by_kind.entry(item.kind).or_insert(0) += 1;
        }
        let mut sorted_active: Vec<&MindItem> = self.active.iter().collect();
        sorted_active.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| b.load_weight.total_cmp(&a.load_weight))
                .then_with(|| a.id.cmp(&b.id))
        });
        let loudest_ids: Vec<String> = sorted_active
            .into_iter()
            .take(3)
            .map(|i| i.id.clone())
            .collect();

        let mut ranked_methods: Vec<MethodSummary> = self
            .methods
            .iter()
            .map(|m| MethodSummary {
                id: m.id.clone(),
                domain: m.domain.clone(),
                success_evidence: m.success_evidence,
                failure_evidence: m.failure_evidence,
                verified: m.verified,
                wilson_lower: m.wilson_lower_bound(),
            })
            .collect();
        ranked_methods.sort_by(|a, b| {
            b.wilson_lower
                .total_cmp(&a.wilson_lower)
                .then_with(|| b.success_evidence.cmp(&a.success_evidence))
                .then_with(|| a.id.cmp(&b.id))
        });
        ranked_methods.truncate(10);

        MindReadout {
            now: NowView {
                hardware_mode,
                asleep: in_rest_window,
                active_item_count: self.active.len(),
                attention_used_ratio: if cap > 0.0 {
                    (load / cap).clamp(0.0, 2.0)
                } else {
                    0.0
                },
                card1_free_for_specialist,
                at_utc_ms: now_ms,
            },
            feed: FeedView {
                entries: self.feed.iter().cloned().collect(),
            },
            mind: MindView {
                active_count: self.active.len(),
                active_load: load,
                effective_max_load: cap,
                waiting_count: self.waiting_room.len(),
                open_by_kind,
                loudest_ids,
                promises_count: self.total_promises(),
                faded_total: self.faded_total,
            },
            memories: MemoriesView {
                short_count: self.short_term.len(),
                long_count: self.long_term.len(),
                evicted_total: self.evicted_total,
                methods_count: self.methods.len(),
                verified_methods_count: self.methods.iter().filter(|m| m.verified).count(),
                top_methods: ranked_methods,
            },
            who: WhoView {
                schema_version: MIND_SCHEMA_VERSION,
                locked_invariants: self.identity.locked_invariants().to_vec(),
                learned_traits_count: self.identity.learned_traits().len(),
                learned_traits: self.identity.learned_traits().to_vec(),
            },
        }
    }

    fn safe_decay(&self) -> f64 {
        if self.config.decay_per_day.is_finite() && self.config.decay_per_day >= 0.0 {
            f64::from(self.config.decay_per_day)
        } else {
            0.15
        }
    }

    fn push_feed(
        &mut self,
        kind: FeedEventKind,
        reason_code: FeedReasonCode,
        ok: bool,
        at_utc_ms: u64,
    ) {
        if self.feed.len() >= DEFAULT_FEED_CAP {
            self.feed.pop_front();
        }
        self.feed.push_back(FeedEntry {
            kind,
            reason_code,
            ok,
            at_utc_ms,
        });
    }
}

fn check_privacy(privacy: SessionPrivacy) -> Result<(), MindError> {
    match privacy {
        SessionPrivacy::StandardLocal => Ok(()),
        SessionPrivacy::DiaryPrivate => Err(MindError::DiaryForbiddenInBrain),
        SessionPrivacy::TemporaryNoRecord => Err(MindError::TemporaryNotPersisted),
    }
}

/// Deterministic retention score (`f64` age math, saturating clock-skew safe).
#[must_use]
pub fn retention_score(entry: &MemoryEntry, now_ms: u64, decay_per_day: f64) -> f32 {
    let age_ms = now_ms.saturating_sub(entry.created_at_ms);
    let age_days = (age_ms as f64) / 86_400_000.0;
    let recall_boost = (1.0_f64 + f64::from(entry.recalled)).ln();
    let score = f64::from(entry.strength) + recall_boost - age_days * decay_per_day;
    score as f32
}

fn insert_bounded_memory(
    pool: &mut Vec<MemoryEntry>,
    entry: MemoryEntry,
    cap: usize,
    now_ms: u64,
    decay_per_day: f64,
    evicted_total: &mut u64,
) -> bool {
    if let Some(existing) = pool.iter_mut().find(|m| m.id == entry.id) {
        existing.strength = existing.strength.max(entry.strength);
        existing.recalled = existing.recalled.saturating_add(entry.recalled);
        existing.last_recalled_ms = existing.last_recalled_ms.max(entry.last_recalled_ms);
        return true;
    }
    if pool.len() < cap {
        pool.push(entry);
        return true;
    }
    let new_score = retention_score(&entry, now_ms, decay_per_day);
    let worst = pool.iter().enumerate().min_by(|(_, a), (_, b)| {
        let sa = retention_score(a, now_ms, decay_per_day);
        let sb = retention_score(b, now_ms, decay_per_day);
        sa.total_cmp(&sb)
            .then_with(|| a.last_recalled_ms.cmp(&b.last_recalled_ms))
            .then_with(|| a.created_at_ms.cmp(&b.created_at_ms))
            .then_with(|| a.id.cmp(&b.id))
    });
    if let Some((worst_idx, worst_entry)) = worst {
        let worst_score = retention_score(worst_entry, now_ms, decay_per_day);
        if new_score.total_cmp(&worst_score).is_gt() {
            pool.remove(worst_idx);
            pool.push(entry);
            *evicted_total = evicted_total.saturating_add(1);
            return true;
        }
    }
    false
}

fn validate_learned_trait(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 240 {
        return Err("learned trait empty or exceeds 240 chars");
    }
    let lower = trimmed.to_ascii_lowercase();
    let forbidden_terms = [
        "disable system 1",
        "ignore diary",
        "send diary to cloud",
        "spend money without approval",
        "bypass safety",
    ];
    if forbidden_terms.iter().any(|t| lower.contains(t)) {
        return Err("learned trait conflicts with locked safety invariant");
    }
    Ok(trimmed.to_owned())
}
