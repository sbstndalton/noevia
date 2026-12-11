//! Dynamic Mode 1 <-> Mode 2 Hardware Arbiter.
//!
//! - **Mode 1 (`Mode1FullMachine`):** Both GPUs (`SyclMain`) + system RAM serve the primary profile.
//! - **Mode 2 (`Mode2SplitMultitask`):** Primary GPU (`GPU 0` + RAM) serves the main profile while
//!   `GPU 1` (`SyclCard1` + remaining RAM) dynamically hosts specialists on demand.
//! - **Atomic 3-stage transition (`QuiescingTurn` -> `SavingHandover` -> `SwappingPlanes`):**
//!   Never hard-kills an active turn; aborts losslessly if quiesce times out or handover commit fails;
//!   enters explicit `DegradedFallback` if both swap and rollback reload fail.
//! - **Orthogonal `pending_handover_id`:** Enters target mode immediately upon swap success so an
//!   idle session never deadlocks waiting for hydration.
//! - **System 1 CPU-only guard:** Rejects any `PlaneLifecycleAdapter` target on `CpuFast`,
//!   `CpuEmbed`, `CpuRerank`, or `Rock5bNpu`.

use crate::handover::{
    HandoverCoordinator, HandoverError, HandoverInput, HandoverStore, SessionPrivacy,
};
use crate::types::DevicePlane;
use serde::{Deserialize, Serialize};

/// Master default-OFF configuration for the Brain Handover + Mode 1<->2 + Bounded Mind harness.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrainHarnessConfig {
    /// Default OFF (`false`). When disabled, mode switching and mind persistence perform zero work.
    pub enabled: bool,
    pub mode_switch: ModeSwitchConfig,
}

/// Tuning knobs for Mode 1 <-> Mode 2 transitions (zero model names).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModeSwitchConfig {
    /// Minimum dwell time in current mode before switching (anti-thrash; default 120s).
    pub min_dwell_ms: u64,
    /// Minimum floor even when `urgent = true` overrides `min_dwell_ms` (default 5s).
    pub urgent_min_dwell_ms: u64,
    /// Idle duration on GPU 1 with 0 active specialist jobs before scaling back Mode 2 -> Mode 1 (default 20 min).
    pub scale_back_cooldown_ms: u64,
    /// Maximum wait for in-flight primary turns to finish before aborting transition (default 120s).
    pub quiesce_timeout_ms: u64,
}

impl Default for ModeSwitchConfig {
    fn default() -> Self {
        Self {
            min_dwell_ms: 120_000,
            urgent_min_dwell_ms: 5_000,
            scale_back_cooldown_ms: 1_200_000,
            quiesce_timeout_ms: 120_000,
        }
    }
}

/// Target hardware mode for a transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetMode {
    Mode1FullMachine,
    Mode2SplitMultitask,
}

/// Active state retained while in Mode 2 so aborted transitions restore losslessly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mode2State {
    pub active_specialist_profile: Option<String>,
    pub last_specialist_activity_ms: u64,
    pub active_specialist_jobs: u32,
}

/// Lossless snapshot of the outgoing mode before a transition begins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutgoingModeSnapshot {
    Mode1FullMachine,
    Mode2SplitMultitask(Mode2State),
    DegradedFallback,
}

/// Atomic transition stage (never hard-kills an in-flight turn).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionStage {
    QuiescingTurn,
    SavingHandover,
    SwappingPlanes,
}

/// Current hardware allocation mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareMode {
    Mode1FullMachine,
    Mode2SplitMultitask(Mode2State),
    Transitioning {
        from_snapshot: OutgoingModeSnapshot,
        to: TargetMode,
        target_specialist_profile: Option<String>,
        handover_id: String,
        stage: TransitionStage,
        started_at_ms: u64,
    },
    /// Swap failed AND rollback reload failed; `card1_free_for_specialist()` is false until recovery succeeds.
    DegradedFallback,
}

/// Counts-only telemetry for mode transitions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModeSwitchTelemetry {
    pub transitions_m1_to_m2: u64,
    pub transitions_m2_to_m1: u64,
    pub transitions_aborted_quiesce: u64,
    pub transitions_aborted_save: u64,
    pub transitions_failed_swap: u64,
    pub fallback_activations: u64,
    pub urgent_overrides: u64,
    pub s1_guard_rejections: u64,
    pub last_transition_ms: Option<u64>,
}

/// Errors returned by `ModeSwitchArbiter`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModeSwitchError {
    Disabled,
    AlreadyInTargetMode,
    TransitionAlreadyInProgress,
    DwellNotElapsed,
    CooldownNotElapsed,
    SpecialistJobsActive(u32),
    InvalidTargetPlane(DevicePlane),
    NoTransitionInProgress,
    QuiesceTimedOut,
    HandoverFailed(HandoverError),
    SwapFailedRolledBack(String),
    SwapAndRollbackFailed {
        swap_err: String,
        rollback_err: String,
    },
    RecoveryFailed(String),
}

/// Injected hardware lifecycle adapter (zero process/OS/network calls inside `autorouter`).
pub trait PlaneLifecycleAdapter {
    /// Switch GPU allocation to `target` (and optional specialist profile on `SyclCard1`).
    fn apply_mode(
        &mut self,
        target: TargetMode,
        plane: DevicePlane,
        specialist_profile: Option<&str>,
    ) -> Result<(), String>;
}

/// Returns true ONLY for GPU planes eligible for Mode 1<->2 transitions.
/// Explicitly rejects all CPU/NPU planes so System 1 can never be touched or unloaded.
#[must_use]
pub const fn is_gpu_mode_plane(plane: DevicePlane) -> bool {
    matches!(plane, DevicePlane::SyclMain | DevicePlane::SyclCard1)
}

/// Deterministic Mode 1 <-> Mode 2 state machine integrated with `autorouter` v2.1.
#[derive(Debug, Clone)]
pub struct ModeSwitchArbiter {
    pub config: BrainHarnessConfig,
    mode: HardwareMode,
    pending_handover_id: Option<String>,
    pub telemetry: ModeSwitchTelemetry,
}

impl Default for ModeSwitchArbiter {
    fn default() -> Self {
        Self::new(BrainHarnessConfig::default())
    }
}

impl ModeSwitchArbiter {
    #[must_use]
    pub const fn new(config: BrainHarnessConfig) -> Self {
        Self {
            config,
            mode: HardwareMode::Mode1FullMachine,
            pending_handover_id: None,
            telemetry: ModeSwitchTelemetry {
                transitions_m1_to_m2: 0,
                transitions_m2_to_m1: 0,
                transitions_aborted_quiesce: 0,
                transitions_aborted_save: 0,
                transitions_failed_swap: 0,
                fallback_activations: 0,
                urgent_overrides: 0,
                s1_guard_rejections: 0,
                last_transition_ms: None,
            },
        }
    }

    /// Current hardware mode.
    #[must_use]
    pub const fn mode(&self) -> &HardwareMode {
        &self.mode
    }

    /// Feeds directly into `RouteRequest.runtime.card1_free_for_specialist`.
    #[must_use]
    pub const fn card1_free_for_specialist(&self) -> bool {
        matches!(self.mode, HardwareMode::Mode2SplitMultitask(_))
    }

    /// Feeds directly into `QueueSnapshot.swap_in_progress` so `arbitrate_placement()` defers concurrent swaps.
    #[must_use]
    pub const fn swap_in_progress(&self) -> bool {
        matches!(self.mode, HardwareMode::Transitioning { .. })
    }

    /// Orthogonal pending handover ID waiting for hydration on the next turn (never blocks mode transitions).
    #[must_use]
    pub fn pending_handover_id(&self) -> Option<&str> {
        self.pending_handover_id.as_deref()
    }

    /// Consume the pending handover ID once the incoming model has been hydrated.
    pub fn take_pending_handover_id(&mut self) -> Option<String> {
        self.pending_handover_id.take()
    }

    /// Record start of a specialist job on GPU 1 while in Mode 2.
    pub fn begin_specialist_job(&mut self, profile_id: Option<String>, now_ms: u64) -> bool {
        if let HardwareMode::Mode2SplitMultitask(ref mut st) = self.mode {
            st.active_specialist_jobs = st.active_specialist_jobs.saturating_add(1);
            st.last_specialist_activity_ms = now_ms;
            if profile_id.is_some() {
                st.active_specialist_profile = profile_id;
            }
            return true;
        }
        false
    }

    /// Record completion of a specialist job on GPU 1 while in Mode 2.
    pub fn end_specialist_job(&mut self, now_ms: u64) -> bool {
        if let HardwareMode::Mode2SplitMultitask(ref mut st) = self.mode {
            st.active_specialist_jobs = st.active_specialist_jobs.saturating_sub(1);
            st.last_specialist_activity_ms = now_ms;
            return true;
        }
        false
    }

    /// Begin a `Mode 1 -> Mode 2` transition for a specialist plane (`DevicePlane::SyclCard1`).
    pub fn request_mode2(
        &mut self,
        target_plane: DevicePlane,
        specialist_profile: Option<String>,
        handover_id: String,
        urgent: bool,
        now_ms: u64,
    ) -> Result<(), ModeSwitchError> {
        if !self.config.enabled {
            return Err(ModeSwitchError::Disabled);
        }
        if !is_gpu_mode_plane(target_plane) {
            self.telemetry.s1_guard_rejections =
                self.telemetry.s1_guard_rejections.saturating_add(1);
            return Err(ModeSwitchError::InvalidTargetPlane(target_plane));
        }
        if target_plane != DevicePlane::SyclCard1 {
            return Err(ModeSwitchError::InvalidTargetPlane(target_plane));
        }
        match &self.mode {
            HardwareMode::Mode2SplitMultitask(_) => {
                return Err(ModeSwitchError::AlreadyInTargetMode)
            }
            HardwareMode::Transitioning { .. } => {
                return Err(ModeSwitchError::TransitionAlreadyInProgress);
            }
            HardwareMode::DegradedFallback => {
                return Err(ModeSwitchError::NoTransitionInProgress);
            }
            HardwareMode::Mode1FullMachine => {}
        }
        self.check_dwell(urgent, now_ms)?;
        let from_snapshot = match &self.mode {
            HardwareMode::Mode1FullMachine => OutgoingModeSnapshot::Mode1FullMachine,
            HardwareMode::DegradedFallback => OutgoingModeSnapshot::DegradedFallback,
            HardwareMode::Mode2SplitMultitask(st) => {
                OutgoingModeSnapshot::Mode2SplitMultitask(st.clone())
            }
            HardwareMode::Transitioning { .. } => {
                return Err(ModeSwitchError::TransitionAlreadyInProgress);
            }
        };
        self.mode = HardwareMode::Transitioning {
            from_snapshot,
            to: TargetMode::Mode2SplitMultitask,
            target_specialist_profile: specialist_profile,
            handover_id,
            stage: TransitionStage::QuiescingTurn,
            started_at_ms: now_ms,
        };
        Ok(())
    }

    /// Begin a `Mode 2 -> Mode 1` scale-back transition once GPU 1 has been idle for `scale_back_cooldown_ms`.
    pub fn request_scale_back_mode1(
        &mut self,
        handover_id: String,
        now_ms: u64,
    ) -> Result<(), ModeSwitchError> {
        if !self.config.enabled {
            return Err(ModeSwitchError::Disabled);
        }
        let st = match &self.mode {
            HardwareMode::Mode1FullMachine => return Err(ModeSwitchError::AlreadyInTargetMode),
            HardwareMode::Transitioning { .. } => {
                return Err(ModeSwitchError::TransitionAlreadyInProgress);
            }
            HardwareMode::DegradedFallback => return Err(ModeSwitchError::NoTransitionInProgress),
            HardwareMode::Mode2SplitMultitask(st) => st.clone(),
        };
        if st.active_specialist_jobs > 0 {
            return Err(ModeSwitchError::SpecialistJobsActive(
                st.active_specialist_jobs,
            ));
        }
        let idle_ms = now_ms.saturating_sub(st.last_specialist_activity_ms);
        if idle_ms < self.config.mode_switch.scale_back_cooldown_ms {
            return Err(ModeSwitchError::CooldownNotElapsed);
        }
        self.check_dwell(false, now_ms)?;
        self.mode = HardwareMode::Transitioning {
            from_snapshot: OutgoingModeSnapshot::Mode2SplitMultitask(st),
            to: TargetMode::Mode1FullMachine,
            target_specialist_profile: None,
            handover_id,
            stage: TransitionStage::QuiescingTurn,
            started_at_ms: now_ms,
        };
        Ok(())
    }

    /// Step 1 of transition: wait for `in_flight_main_turns == 0`; aborts losslessly on timeout.
    pub fn advance_quiesce(
        &mut self,
        in_flight_main_turns: u32,
        now_ms: u64,
    ) -> Result<TransitionStage, ModeSwitchError> {
        let (started_at_ms, from_snapshot) = match &mut self.mode {
            HardwareMode::Transitioning {
                stage,
                started_at_ms,
                from_snapshot,
                ..
            } if *stage == TransitionStage::QuiescingTurn => {
                if in_flight_main_turns == 0 {
                    *stage = TransitionStage::SavingHandover;
                    return Ok(TransitionStage::SavingHandover);
                }
                (*started_at_ms, from_snapshot.clone())
            }
            HardwareMode::Transitioning { stage, .. } => return Ok(*stage),
            _ => return Err(ModeSwitchError::NoTransitionInProgress),
        };

        let waited = now_ms.saturating_sub(started_at_ms);
        if waited >= self.config.mode_switch.quiesce_timeout_ms {
            self.telemetry.transitions_aborted_quiesce =
                self.telemetry.transitions_aborted_quiesce.saturating_add(1);
            self.restore_snapshot(from_snapshot);
            return Err(ModeSwitchError::QuiesceTimedOut);
        }
        Ok(TransitionStage::QuiescingTurn)
    }

    /// Steps 2 & 3 of transition: commit handover checkpoint FIRST, then invoke `PlaneLifecycleAdapter`.
    /// - If handover commit fails, aborts BEFORE unload and restores `from_snapshot` losslessly.
    /// - If swap fails, attempts rollback reload of `from_snapshot`; if rollback also fails, enters
    ///   `HardwareMode::DegradedFallback`.
    /// - On success, enters target `HardwareMode` immediately and sets `pending_handover_id`.
    pub fn advance_save_and_swap<S: HandoverStore, A: PlaneLifecycleAdapter>(
        &mut self,
        coordinator: &mut HandoverCoordinator,
        store: &mut S,
        adapter: &mut A,
        privacy: SessionPrivacy,
        handover_input: Option<HandoverInput>,
        now_ms: u64,
    ) -> Result<(), ModeSwitchError> {
        let (from_snapshot, to, target_specialist_profile, handover_id) = match &mut self.mode {
            HardwareMode::Transitioning {
                from_snapshot,
                to,
                target_specialist_profile,
                handover_id,
                stage,
                ..
            } if *stage == TransitionStage::SavingHandover => (
                from_snapshot.clone(),
                *to,
                target_specialist_profile.clone(),
                handover_id.clone(),
            ),
            _ => return Err(ModeSwitchError::NoTransitionInProgress),
        };

        // Step 2: Persist handover checkpoint BEFORE unloading outgoing plane.
        // Diary/temporary sessions are intentionally not persisted to shared Brain; if handover_input
        // is provided for a StandardLocal session, commit MUST succeed before any unload.
        let mut committed_id: Option<String> = None;
        if let Some(input) = handover_input {
            match coordinator.commit(store, privacy, input) {
                Ok((ckpt, _audit)) => {
                    committed_id = Some(ckpt.handover_id);
                }
                Err(
                    HandoverError::DiaryForbiddenInBrain | HandoverError::TemporaryNotPersisted,
                ) if privacy != SessionPrivacy::StandardLocal => {
                    // Privacy gate succeeded: zero Brain persistence for Diary/temporary sessions,
                    // safe to proceed without writing Brain artifacts.
                }
                Err(err) => {
                    self.telemetry.transitions_aborted_save =
                        self.telemetry.transitions_aborted_save.saturating_add(1);
                    self.restore_snapshot(from_snapshot);
                    return Err(ModeSwitchError::HandoverFailed(err));
                }
            }
        }

        // Step 3: Transition stage -> SwappingPlanes and invoke injected GPU plane adapter.
        if let HardwareMode::Transitioning { ref mut stage, .. } = self.mode {
            *stage = TransitionStage::SwappingPlanes;
        }
        let target_plane = match to {
            TargetMode::Mode1FullMachine => DevicePlane::SyclMain,
            TargetMode::Mode2SplitMultitask => DevicePlane::SyclCard1,
        };
        if let Err(swap_err) =
            adapter.apply_mode(to, target_plane, target_specialist_profile.as_deref())
        {
            self.telemetry.transitions_failed_swap =
                self.telemetry.transitions_failed_swap.saturating_add(1);
            let rollback_target = match &from_snapshot {
                OutgoingModeSnapshot::Mode1FullMachine | OutgoingModeSnapshot::DegradedFallback => {
                    (TargetMode::Mode1FullMachine, DevicePlane::SyclMain, None)
                }
                OutgoingModeSnapshot::Mode2SplitMultitask(st) => (
                    TargetMode::Mode2SplitMultitask,
                    DevicePlane::SyclCard1,
                    st.active_specialist_profile.as_deref(),
                ),
            };
            if let Err(rollback_err) =
                adapter.apply_mode(rollback_target.0, rollback_target.1, rollback_target.2)
            {
                self.telemetry.fallback_activations =
                    self.telemetry.fallback_activations.saturating_add(1);
                self.mode = HardwareMode::DegradedFallback;
                return Err(ModeSwitchError::SwapAndRollbackFailed {
                    swap_err,
                    rollback_err,
                });
            }
            self.restore_snapshot(from_snapshot);
            return Err(ModeSwitchError::SwapFailedRolledBack(swap_err));
        }

        // Step 4: Enter target mode immediately; expose pending_handover_id orthogonally.
        let _ = handover_id;
        self.pending_handover_id = committed_id;
        self.telemetry.last_transition_ms = Some(now_ms);
        match to {
            TargetMode::Mode1FullMachine => {
                self.telemetry.transitions_m2_to_m1 =
                    self.telemetry.transitions_m2_to_m1.saturating_add(1);
                self.mode = HardwareMode::Mode1FullMachine;
            }
            TargetMode::Mode2SplitMultitask => {
                self.telemetry.transitions_m1_to_m2 =
                    self.telemetry.transitions_m1_to_m2.saturating_add(1);
                self.mode = HardwareMode::Mode2SplitMultitask(Mode2State {
                    active_specialist_profile: target_specialist_profile,
                    last_specialist_activity_ms: now_ms,
                    active_specialist_jobs: 0,
                });
            }
        }
        Ok(())
    }

    /// Recover from `DegradedFallback` once the GPU plane adapter successfully reloads a valid mode.
    pub fn recover_from_degraded<A: PlaneLifecycleAdapter>(
        &mut self,
        adapter: &mut A,
        target: TargetMode,
        now_ms: u64,
    ) -> Result<(), ModeSwitchError> {
        if !matches!(self.mode, HardwareMode::DegradedFallback) {
            return Err(ModeSwitchError::NoTransitionInProgress);
        }
        let plane = match target {
            TargetMode::Mode1FullMachine => DevicePlane::SyclMain,
            TargetMode::Mode2SplitMultitask => DevicePlane::SyclCard1,
        };
        adapter
            .apply_mode(target, plane, None)
            .map_err(ModeSwitchError::RecoveryFailed)?;
        self.telemetry.last_transition_ms = Some(now_ms);
        self.mode = match target {
            TargetMode::Mode1FullMachine => HardwareMode::Mode1FullMachine,
            TargetMode::Mode2SplitMultitask => HardwareMode::Mode2SplitMultitask(Mode2State {
                active_specialist_profile: None,
                last_specialist_activity_ms: now_ms,
                active_specialist_jobs: 0,
            }),
        };
        Ok(())
    }

    fn check_dwell(&mut self, urgent: bool, now_ms: u64) -> Result<(), ModeSwitchError> {
        let Some(last) = self.telemetry.last_transition_ms else {
            return Ok(());
        };
        let elapsed = now_ms.saturating_sub(last);
        if urgent {
            if elapsed < self.config.mode_switch.urgent_min_dwell_ms {
                return Err(ModeSwitchError::DwellNotElapsed);
            }
            if elapsed < self.config.mode_switch.min_dwell_ms {
                self.telemetry.urgent_overrides = self.telemetry.urgent_overrides.saturating_add(1);
            }
            return Ok(());
        }
        if elapsed < self.config.mode_switch.min_dwell_ms {
            return Err(ModeSwitchError::DwellNotElapsed);
        }
        Ok(())
    }

    fn restore_snapshot(&mut self, snapshot: OutgoingModeSnapshot) {
        self.mode = match snapshot {
            OutgoingModeSnapshot::Mode1FullMachine => HardwareMode::Mode1FullMachine,
            OutgoingModeSnapshot::Mode2SplitMultitask(st) => HardwareMode::Mode2SplitMultitask(st),
            OutgoingModeSnapshot::DegradedFallback => HardwareMode::DegradedFallback,
        };
    }
}
