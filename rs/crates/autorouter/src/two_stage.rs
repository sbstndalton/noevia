//! Two-Stage Autorouter Hook (`Stage 1 intakeTarget` + `Stage 2 executionPick`),
//! built cleanly alongside `L15`'s [`crate::agent_picker`] — NEVER a second competing router!
//!
//! Strictly **OFF / shadow by default** (`TwoStageConfig::default()` has `enabled: false`,
//! `shadow_only: true`, `split_moe_enabled: false`).
//!
//! Hard invariants:
//! 1. Stage 1 classifies incoming prompts into one of 5 canonical `IntakeTarget`s:
//!    `"task" | "diary" | "novie" | "chat" | "code"` with a typed `Stage1ReasonCode`.
//!    Diary-tainted or Diary-surface prompts ALWAYS lock to `IntakeTarget::Diary`.
//! 2. Stage 2 delegates `[usage, reset, strength, time]` selection to `L15`'s
//!    [`crate::agent_picker::pick_agent`] and projects `{ providerKind, model, tools[],
//!    workflow?, reasonCode, userOverridden }`.
//! 3. `split_moe` (`A84+A123`) is strictly **OFF** in Wave 1 (`split_moe_enabled: false`)
//!    and enforces Novie's binding border BEFORE dispatch:
//!    - ZERO Diary content or paths
//!    - ZERO private notes of Sebastian's or Novie's
//!    - Write-up MUST return via the exact same `HandoverSubmission` path.
//! 4. Zero hard-coded concrete model names in Rust source; all provider/model mappings come
//!    from [`crate::agent_picker::AgentPickerPolicy`].

use crate::action_events::{ActionEvent, ActionEventEmitter, ActionKind, ActionSilenceContext, LightState};
use crate::agent_picker::{
    pick_agent, AgentPickDecision, AgentPickRequest, AgentPickerError, AgentPickerPolicy,
};
use serde::{Deserialize, Serialize};

/// Contract version for Stage 1 & Stage 2 autorouter records.
pub const TWO_STAGE_CONTRACT_VERSION: u32 = 1;

/// Feature configuration for the Two-Stage Autorouter Hook (strictly OFF / shadow by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwoStageConfig {
    /// Master feature flag (default `false` — strictly OFF).
    pub enabled: bool,
    /// Shadow-only flag (default `true` — never alters live traffic).
    pub shadow_only: bool,
    /// `split_moe` (`A84+A123`) flag (strictly `false` in Wave 1; requires Novie's explicit
    /// activation YES after seeing the exact description AND measured Engine results).
    pub split_moe_enabled: bool,
}

impl Default for TwoStageConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            shadow_only: true,
            split_moe_enabled: false,
        }
    }
}

/// Canonical provider kind (`SHARED-CONTRACT.md` §2b).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetProviderKind {
    #[default]
    Home,
    Cloud,
    SplitMoe,
}

impl TargetProviderKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Cloud => "cloud",
            Self::SplitMoe => "split_moe",
        }
    }
}

/// Stage 1 intake target (`SHARED-CONTRACT.md` §2b).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntakeTarget {
    Task,
    Diary,
    Novie,
    Chat,
    Code,
}

impl IntakeTarget {
    pub const ALL: [Self; 5] = [Self::Task, Self::Diary, Self::Novie, Self::Chat, Self::Code];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Diary => "diary",
            Self::Novie => "novie",
            Self::Chat => "chat",
            Self::Code => "code",
        }
    }
}

/// Typed reason code for Stage 1 intake classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage1ReasonCode {
    DiaryTaintHardLock,
    ExplicitDiarySurface,
    ExplicitCodeSurface,
    ExplicitNovieSurface,
    ExplicitTaskSurface,
    ExplicitChatSurface,
    CodeIntentDetected,
    TaskIntentDetected,
    AddressedToNovie,
    DefaultChatFallback,
}

/// Structured input for Stage 1 intake routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Stage1Input {
    pub explicit_surface: Option<IntakeTarget>,
    pub is_diary: bool,
    pub diary_tainted: bool,
    pub has_code_intent: bool,
    pub has_task_intent: bool,
    pub addressed_to_novie: bool,
}

/// Stage 1 output (`AutorouterStage1` in `SHARED-CONTRACT.md` §2b).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Stage1Decision {
    pub v: u32,
    pub intake_target: IntakeTarget,
    pub reason_code: Stage1ReasonCode,
}

/// Typed reason code for Stage 2 execution selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage2ReasonCode {
    DiaryHomeOnlyLock,
    AllAtHomeLock,
    PrivateWallHomeOnly,
    UserOverrideHonored,
    AgentPickerDelegated,
    SplitMoeBorderVerified,
}

/// Context-border declaration evaluated BEFORE any `split_moe` (`A84+A123`) dispatch.
///
/// Enforces Novie's binding addition: zero Diary, zero private notes of Sebastian's or hers
/// in its context, and its write-up returns the exact same `HandoverSubmission` way.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitMoeContextBorder {
    pub contains_diary: bool,
    pub contains_his_private_notes: bool,
    pub contains_her_private_notes: bool,
    pub contains_private_paths: bool,
    #[serde(default)]
    pub context_paths: Vec<String>,
    pub returns_via_handover_submission: bool,
}

/// Border refusal reasons for `split_moe` (`A84+A123`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitMoeBorderError {
    SplitMoeDisabledWave1,
    DiaryContextForbidden,
    PrivateNotesForbidden,
    PrivatePathForbidden,
    HandoverSubmissionReturnRequired,
}

impl std::fmt::Display for SplitMoeBorderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SplitMoeDisabledWave1 => {
                write!(f, "split_moe is strictly OFF in Wave 1 until Novie's activation YES")
            }
            Self::DiaryContextForbidden => {
                write!(f, "split_moe context border rejected: zero Diary content allowed")
            }
            Self::PrivateNotesForbidden => {
                write!(
                    f,
                    "split_moe context border rejected: zero private notes of his or hers allowed"
                )
            }
            Self::PrivatePathForbidden => {
                write!(
                    f,
                    "split_moe context border rejected: private or protected path detected"
                )
            }
            Self::HandoverSubmissionReturnRequired => {
                write!(
                    f,
                    "split_moe write-up must return via the canonical HandoverSubmission path"
                )
            }
        }
    }
}

impl std::error::Error for SplitMoeBorderError {}

/// Helper predicate enforcing zero private notes (his or hers) in `split_moe` context.
#[must_use]
const fn split_moe_has_private_notes(border: &SplitMoeContextBorder) -> bool {
    border.contains_his_private_notes || border.contains_her_private_notes
}

/// Private-note and protected-folder path markers forbidden from `split_moe` context.
const SPLIT_MOE_PRIVATE_PATH_MARKERS: [&str; 14] = [
    "/var/lib/noevia-diary",
    "/var/lib/diaryro",
    "/cowork/state/diary",
    "notes to check",
    "home/novie",
    "novie-home",
    "novie_home",
    "novie/memory",
    "novie/dreams",
    "novie/notes",
    "novie/private",
    "opencloud-drive",
    "private-notes",
    "private_notes",
];

fn path_violates_split_moe_border(path: &str) -> Option<SplitMoeBorderError> {
    if policy_leaves::diary_scope::is_diary_or_journal_marker(path) {
        return Some(SplitMoeBorderError::DiaryContextForbidden);
    }
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    for marker in SPLIT_MOE_PRIVATE_PATH_MARKERS {
        if normalized.contains(marker) {
            if marker.contains("diary") {
                return Some(SplitMoeBorderError::DiaryContextForbidden);
            }
            if marker.contains("notes") || marker.contains("dreams") || marker.contains("memory") {
                return Some(SplitMoeBorderError::PrivateNotesForbidden);
            }
            return Some(SplitMoeBorderError::PrivatePathForbidden);
        }
    }
    None
}

/// Enforce Novie's binding `split_moe` (`A84+A123`) context border BEFORE dispatch.
pub fn validate_split_moe_border(
    border: &SplitMoeContextBorder,
) -> Result<(), SplitMoeBorderError> {
    if border.contains_diary {
        return Err(SplitMoeBorderError::DiaryContextForbidden);
    }
    if split_moe_has_private_notes(border) {
        return Err(SplitMoeBorderError::PrivateNotesForbidden);
    }
    if border.contains_private_paths {
        return Err(SplitMoeBorderError::PrivatePathForbidden);
    }
    for path in &border.context_paths {
        if let Some(err) = path_violates_split_moe_border(path) {
            return Err(err);
        }
    }
    if !border.returns_via_handover_submission {
        return Err(SplitMoeBorderError::HandoverSubmissionReturnRequired);
    }
    Ok(())
}

/// Input parameters for Stage 2 execution selection.
#[derive(Debug, Clone, PartialEq)]
pub struct Stage2Input {
    pub stage1: Stage1Decision,
    pub picker_request: AgentPickRequest,
    pub requested_tools: Vec<String>,
    pub workflow: Option<String>,
    pub is_diary_or_tainted: bool,
    pub request_split_moe: bool,
    pub split_moe_border: Option<SplitMoeContextBorder>,
    pub user_override_model: Option<String>,
    pub user_override_provider_kind: Option<TargetProviderKind>,
}

/// Stage 2 output (`AutorouterStage2` in `SHARED-CONTRACT.md` §2b).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stage2ExecutionPick {
    pub v: u32,
    pub provider_kind: TargetProviderKind,
    pub model: String,
    pub tools: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    pub reason_code: Stage2ReasonCode,
    pub user_overridden: bool,
    pub shadow_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picker_decision: Option<AgentPickDecision>,
}

/// Full result of running Stage 1 + Stage 2 together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwoStageRouteOutcome {
    pub stage1: Stage1Decision,
    pub stage2: Stage2ExecutionPick,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ranking_event: Option<ActionEvent>,
}

/// Errors returned by Stage 2 execution selection.
#[derive(Debug, Clone, PartialEq)]
pub enum Stage2Error {
    SplitMoe(SplitMoeBorderError),
    WallViolation(&'static str),
    PickerRefused(Box<AgentPickDecision>),
}

impl std::fmt::Display for Stage2Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SplitMoe(err) => write!(f, "{err}"),
            Self::WallViolation(msg) => write!(f, "stage 2 wall violation: {msg}"),
            Self::PickerRefused(decision) => write!(
                f,
                "agent_picker refused selection: {}",
                decision
                    .wall_violation
                    .as_deref()
                    .unwrap_or(&decision.reason)
            ),
        }
    }
}

impl std::error::Error for Stage2Error {}

/// Two-stage autorouter delegating Stage 2 selection to `L15`'s [`crate::agent_picker`].
#[derive(Debug, Clone)]
pub struct TwoStageAutorouter {
    pub config: TwoStageConfig,
    pub policy: AgentPickerPolicy,
}

impl TwoStageAutorouter {
    #[must_use]
    pub const fn new(config: TwoStageConfig, policy: AgentPickerPolicy) -> Self {
        Self { config, policy }
    }

    /// Construct with default strictly-OFF / shadow-only config and embedded policy JSON.
    pub fn default_shadow() -> Result<Self, AgentPickerError> {
        Ok(Self::new(
            TwoStageConfig::default(),
            AgentPickerPolicy::default_embedded()?,
        ))
    }

    /// Stage 1: classify incoming prompt into `{ intakeTarget, reasonCode }`.
    ///
    /// Diary taint / Diary surface strictly outranks all other signals.
    #[must_use]
    pub const fn route_stage1(&self, input: &Stage1Input) -> Stage1Decision {
        if input.diary_tainted {
            return Stage1Decision {
                v: TWO_STAGE_CONTRACT_VERSION,
                intake_target: IntakeTarget::Diary,
                reason_code: Stage1ReasonCode::DiaryTaintHardLock,
            };
        }
        if input.is_diary || matches!(input.explicit_surface, Some(IntakeTarget::Diary)) {
            return Stage1Decision {
                v: TWO_STAGE_CONTRACT_VERSION,
                intake_target: IntakeTarget::Diary,
                reason_code: Stage1ReasonCode::ExplicitDiarySurface,
            };
        }
        if let Some(surface) = input.explicit_surface {
            let reason_code = match surface {
                IntakeTarget::Diary => Stage1ReasonCode::ExplicitDiarySurface,
                IntakeTarget::Code => Stage1ReasonCode::ExplicitCodeSurface,
                IntakeTarget::Novie => Stage1ReasonCode::ExplicitNovieSurface,
                IntakeTarget::Task => Stage1ReasonCode::ExplicitTaskSurface,
                IntakeTarget::Chat => Stage1ReasonCode::ExplicitChatSurface,
            };
            return Stage1Decision {
                v: TWO_STAGE_CONTRACT_VERSION,
                intake_target: surface,
                reason_code,
            };
        }
        if input.addressed_to_novie {
            return Stage1Decision {
                v: TWO_STAGE_CONTRACT_VERSION,
                intake_target: IntakeTarget::Novie,
                reason_code: Stage1ReasonCode::AddressedToNovie,
            };
        }
        if input.has_code_intent {
            return Stage1Decision {
                v: TWO_STAGE_CONTRACT_VERSION,
                intake_target: IntakeTarget::Code,
                reason_code: Stage1ReasonCode::CodeIntentDetected,
            };
        }
        if input.has_task_intent {
            return Stage1Decision {
                v: TWO_STAGE_CONTRACT_VERSION,
                intake_target: IntakeTarget::Task,
                reason_code: Stage1ReasonCode::TaskIntentDetected,
            };
        }
        Stage1Decision {
            v: TWO_STAGE_CONTRACT_VERSION,
            intake_target: IntakeTarget::Chat,
            reason_code: Stage1ReasonCode::DefaultChatFallback,
        }
    }

    /// Stage 2: select `{ providerKind, model, tools[], workflow?, reasonCode, userOverridden }`
    /// delegating `[usage, reset, strength, time]` to `L15`'s [`pick_agent`].
    ///
    /// Returns `Ok(None)` when `self.config.enabled == false` (strictly OFF by default).
    pub fn route_stage2(
        &self,
        input: &Stage2Input,
    ) -> Result<Option<Stage2ExecutionPick>, Stage2Error> {
        if !self.config.enabled {
            return Ok(None);
        }

        let diary_locked =
            input.is_diary_or_tainted || input.stage1.intake_target == IntakeTarget::Diary;
        let home_only_locked =
            diary_locked || input.picker_request.all_at_home || input.picker_request.private;

        // Enforce `split_moe` (A84+A123) border & Wave-1 OFF gate BEFORE dispatch.
        if input.request_split_moe
            || input.user_override_provider_kind == Some(TargetProviderKind::SplitMoe)
        {
            if diary_locked {
                return Err(Stage2Error::SplitMoe(
                    SplitMoeBorderError::DiaryContextForbidden,
                ));
            }
            let border = input
                .split_moe_border
                .as_ref()
                .ok_or(Stage2Error::SplitMoe(
                    SplitMoeBorderError::HandoverSubmissionReturnRequired,
                ))?;
            validate_split_moe_border(border).map_err(Stage2Error::SplitMoe)?;
            if !self.config.split_moe_enabled {
                return Err(Stage2Error::SplitMoe(
                    SplitMoeBorderError::SplitMoeDisabledWave1,
                ));
            }
        }

        // Compute scoped tools per room wall:
        // - Chat stays tool-free regardless of requested tools.
        // - Diary allows only diary-local tools.
        let tools = match input.stage1.intake_target {
            IntakeTarget::Chat => Vec::new(),
            IntakeTarget::Diary => input
                .requested_tools
                .iter()
                .filter(|t| t.as_str() == "diary_only")
                .cloned()
                .collect(),
            IntakeTarget::Task | IntakeTarget::Novie | IntakeTarget::Code => {
                input.requested_tools.clone()
            }
        };

        // Handle explicit user model override (walls ALWAYS outrank user override).
        if let Some(override_model_raw) = input.user_override_model.as_deref() {
            let override_model = override_model_raw.trim();
            if override_model.is_empty() {
                return Err(Stage2Error::WallViolation("empty user override model"));
            }
            let requested_kind = input
                .user_override_provider_kind
                .unwrap_or(TargetProviderKind::Home);
            if diary_locked && requested_kind != TargetProviderKind::Home {
                return Err(Stage2Error::WallViolation(
                    "diary surface requires home provider only",
                ));
            }
            if home_only_locked && requested_kind == TargetProviderKind::Cloud {
                return Err(Stage2Error::WallViolation(
                    "all_at_home/private wall forbids cloud override",
                ));
            }
            return Ok(Some(Stage2ExecutionPick {
                v: TWO_STAGE_CONTRACT_VERSION,
                provider_kind: requested_kind,
                model: override_model.to_owned(),
                tools,
                workflow: input.workflow.clone(),
                reason_code: Stage2ReasonCode::UserOverrideHonored,
                user_overridden: true,
                shadow_only: self.config.shadow_only,
                picker_decision: None,
            }));
        }

        // Delegate `[usage, reset, strength, time]` selection to L15's `agent_picker`.
        let mut picker_req = input.picker_request.clone();
        if diary_locked {
            picker_req.private = true;
            picker_req.all_at_home = true;
        }
        let decision = pick_agent(&picker_req, &self.policy);
        if decision.refused {
            return Err(Stage2Error::PickerRefused(Box::new(decision)));
        }

        let is_local_agent = decision
            .chosen
            .as_deref()
            .and_then(|id| self.policy.agents.get(id))
            .is_some_and(|ag| ag.is_local);

        let provider_kind = if input.request_split_moe {
            TargetProviderKind::SplitMoe
        } else if is_local_agent || home_only_locked {
            TargetProviderKind::Home
        } else {
            TargetProviderKind::Cloud
        };

        let model = decision
            .t3_model
            .clone()
            .or_else(|| decision.chosen.clone())
            .ok_or(Stage2Error::WallViolation("agent_picker returned no model"))?;

        let reason_code = if input.request_split_moe {
            Stage2ReasonCode::SplitMoeBorderVerified
        } else if diary_locked {
            Stage2ReasonCode::DiaryHomeOnlyLock
        } else if input.picker_request.all_at_home {
            Stage2ReasonCode::AllAtHomeLock
        } else if input.picker_request.private {
            Stage2ReasonCode::PrivateWallHomeOnly
        } else {
            Stage2ReasonCode::AgentPickerDelegated
        };

        Ok(Some(Stage2ExecutionPick {
            v: TWO_STAGE_CONTRACT_VERSION,
            provider_kind,
            model,
            tools,
            workflow: input.workflow.clone(),
            reason_code,
            user_overridden: false,
            shadow_only: self.config.shadow_only,
            picker_decision: Some(decision),
        }))
    }

    /// Run Stage 1 + Stage 2 together and emit a `ranking` `ActionEvent` respecting
    /// `ActionSilenceContext` (zero events in Diary, Novie private time, or Novie sleep hour).
    #[allow(clippy::too_many_arguments)]
    pub fn route_with_action_event(
        &self,
        stage1_in: &Stage1Input,
        mut stage2_in: Stage2Input,
        emitter: &mut ActionEventEmitter,
        run_id: &str,
        task_id: Option<&str>,
        at: &str,
        silence: ActionSilenceContext,
    ) -> Result<Option<TwoStageRouteOutcome>, Stage2Error> {
        let stage1 = self.route_stage1(stage1_in);
        stage2_in.stage1 = stage1;
        let Some(stage2) = self.route_stage2(&stage2_in)? else {
            return Ok(None);
        };
        let effective_silence = ActionSilenceContext {
            is_diary: silence.is_diary
                || stage1.intake_target == IntakeTarget::Diary
                || stage2_in.is_diary_or_tainted,
            novie_private_time: silence.novie_private_time,
            novie_sleep_hour: silence.novie_sleep_hour,
        };
        let ranking_event = emitter
            .emit_kind(
                run_id,
                task_id,
                at,
                ActionKind::Ranking,
                LightState::Working,
                None,
                None,
                effective_silence,
            )
            .ok()
            .flatten();

        Ok(Some(TwoStageRouteOutcome {
            stage1,
            stage2,
            ranking_event,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_strictly_off_and_shadow() {
        let cfg = TwoStageConfig::default();
        assert!(!cfg.enabled);
        assert!(cfg.shadow_only);
        assert!(!cfg.split_moe_enabled);
    }
}
