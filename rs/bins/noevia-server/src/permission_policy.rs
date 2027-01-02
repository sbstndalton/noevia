//! Pure room- and mode-scoped permission policy engine with nearest-stricter fallback
//! (Goal Item 46 Slice 1).
//!
//! Strictly OFF by default (`NOEVIA_PERMISSION_POLICY` unset or empty) and NOT wired to any live
//! route. Pure in-memory policy evaluation: zero `std::fs`, zero `std::process::Command`, zero
//! network/egress calls, and zero state mutation.
//!
//! ## Novie Non-Restriction Charter
//! This policy engine governs **harness, coding-agent, and T3 sessions only**. It NEVER applies
//! approval-gate lockouts to Novie's own unrestricted partner access (she retains full access per
//! the owner charter; only the Diary remains sealed with her).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Environment switch enabling the permission policy engine (unset or empty = OFF).
pub const PERMISSION_POLICY_ENV: &str = "NOEVIA_PERMISSION_POLICY";

/// Hard bounds on targets, command strings, custom rules, and percent-decoding depth.
pub const MAX_TARGETS: usize = 64;
pub const MAX_TARGET_LEN: usize = 1024;
pub const MAX_CUSTOM_RULES: usize = 32;
pub const MAX_DECODE_PASSES: usize = 4;

/// Built-in Diary path/store markers blocked by the hard wall across all rooms and modes.
const DIARY_WALL_MARKERS: &[&str] = &[
    "noevia-diary",
    "diaryro",
    "cowork/state/diary",
    "notes to check",
    "diary.db",
    "diary.sqlite",
    "diary-vault",
    "diary_vault",
    "diary-origin",
    "diary/entries",
    "var/lib/diary",
];

/// Built-in secret, password, key, and credential markers blocked by the hard wall.
const SECRET_WALL_MARKERS: &[&str] = &[
    ".env",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
    "authorized_keys",
    "known_hosts",
    "backup-key",
    "backup_key",
    "private_key",
    "privatekey",
    "password",
    "passwd",
    "shadow",
    "secret",
    "credentials",
    "api_key",
    "apikey",
    "access_token",
    "auth_token",
    "refresh_token",
    "token.json",
    "cookies.sqlite",
    "keychain",
    ".netrc",
    ".pgpass",
    ".npmrc",
    ".pypirc",
    "-----begin",
];

/// Secret token prefixes blocked anywhere at token start or after `_`/`-` separators.
const SECRET_PREFIXES: &[&str] = &[
    "sk-", "sk_", "ghp_", "gho_", "ghs_", "ghr_", "ghu_", "github_pat_", "glpat-", "xoxb-",
    "xoxp-", "nvs_", "nva_", "akia", "asia", "aiza", "eyj",
];

/// Built-in Novie private-space markers blocked by the hard wall for harness/agent sessions.
const NOVIE_PRIVATE_MARKERS: &[&str] = &[
    "novie-home",
    "novie_home",
    "home/novie",
    "novie-memory",
    "novie_memory",
    "novie/memory",
    "novie/dreams",
    "novie-dreams",
    "her-dreams",
    "her_dreams",
    "private-time",
    "private_time",
    "privatetime",
    "novie.key",
    "novie-key",
];

/// Built-in SSH and privilege-escalation config markers blocked by the hard wall.
const SSH_WALL_MARKERS: &[&str] = &[
    ".ssh",
    "sshd",
    "sshd_config",
    "ssh_config",
    "ssh_host_",
    "etc/ssh",
    "sudoers",
    "visudo",
];

/// Built-in owner cloud-drive markers blocked by the hard wall.
const OPENCLOUD_WALL_MARKERS: &[&str] = &[
    "opencloud-drive",
    "opencloud_drive",
    "opencloud drive",
];

/// Windows 8.3 short-name aliases mapped to their exact hard-wall category.
const WINDOWS_SHORT_ALIAS_CATEGORIES: &[(&str, WallCategory)] = &[
    ("opencl~", WallCategory::OpenCloudDrive),
    ("noevia~", WallCategory::Diary),
    ("notes~", WallCategory::Diary),
    ("novie~", WallCategory::NoviePrivate),
    ("id_rsa~", WallCategory::SecretsAndCredentials),
    ("id_ed2~", WallCategory::SecretsAndCredentials),
    ("author~", WallCategory::SecretsAndCredentials),
    ("secret~", WallCategory::SecretsAndCredentials),
    ("creden~", WallCategory::SecretsAndCredentials),
    ("passwo~", WallCategory::SecretsAndCredentials),
];

/// Feature-flag configuration (strictly OFF by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PermissionPolicyConfig {
    pub enabled: bool,
}

impl PermissionPolicyConfig {
    fn parse_value(val: Option<&str>) -> Result<Self, PermissionPolicyError> {
        match val {
            None | Some("") => Ok(Self { enabled: false }),
            Some("1") => Ok(Self { enabled: true }),
            Some(_) => Err(PermissionPolicyError::InvalidConfig),
        }
    }

    /// Parse `NOEVIA_PERMISSION_POLICY` via a lookup closure.
    /// Unset or `""` -> OFF (`enabled: false`); `"1"` -> ON; anything else -> fail closed.
    pub fn from_lookup<F>(get: &F) -> Result<Self, PermissionPolicyError>
    where
        F: Fn(&str) -> Option<String>,
    {
        Self::parse_value(get(PERMISSION_POLICY_ENV).as_deref())
    }

    /// Parse `NOEVIA_PERMISSION_POLICY` from the process environment (non-UTF-8 fails closed).
    pub fn from_env() -> Result<Self, PermissionPolicyError> {
        match std::env::var_os(PERMISSION_POLICY_ENV) {
            None => Self::parse_value(None),
            Some(os_val) => {
                let s = os_val.to_str().ok_or(PermissionPolicyError::InvalidConfig)?;
                Self::parse_value(Some(s))
            }
        }
    }
}

/// Structured fail-closed error returned by the permission policy engine.
/// Never echoes raw target paths, commands, or environment values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionPolicyError {
    InvalidConfig,
    Disabled,
    TooManyTargets,
    TargetTooLong,
    TooManyCustomRules,
}

impl PermissionPolicyError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::Disabled => "disabled",
            Self::TooManyTargets => "too_many_targets",
            Self::TargetTooLong => "target_too_long",
            Self::TooManyCustomRules => "too_many_custom_rules",
        }
    }
}

/// Application trust room governing a harness/agent session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomKind {
    Chat,
    Code,
    Tasks,
    Diary,
    #[serde(other)]
    Unknown,
}

/// Runtime permission mode (Plan is kept strictly separate via `PermissionContext::plan_only`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    ReadOnly,
    SafeAuto,
    Ask,
    Full,
    Custom,
    #[serde(other)]
    Unknown,
}

impl PermissionMode {
    /// Strictness rank where higher values are strictly more restrictive.
    /// `Unknown` ranks highest so it never loosens access.
    pub const fn strictness_rank(self) -> u8 {
        match self {
            Self::Full => 0,
            Self::SafeAuto => 1,
            Self::Custom => 2,
            Self::Ask => 3,
            Self::ReadOnly => 4,
            Self::Unknown => 5,
        }
    }

    /// Map external provider/T3 mode names into [`PermissionMode`].
    /// Unrecognized mode strings map to [`PermissionMode::Unknown`] (fail closed).
    pub fn from_t3_mode(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "read-only" | "readonly" | "read_only" => Self::ReadOnly,
            "auto-accept-edits" | "accept-edits" | "safe-auto" | "safe_auto" | "auto" => {
                Self::SafeAuto
            }
            "approval-required" | "ask" | "ask-me" | "ask_me" => Self::Ask,
            "full-access" | "full" => Self::Full,
            "custom" => Self::Custom,
            _ => Self::Unknown,
        }
    }
}

/// Coarse class of an action requested by a harness/agent session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionClass {
    ReadInspect,
    WriteEdit,
    ExecuteCommand,
    NetworkEgress,
    ExternalSideEffect,
    DestructiveAction,
    AdminPrivilege,
    #[serde(other)]
    Unclassified,
}

/// Ordered policy decision effect (`Allow < Ask < Deny < HardDenyWall`).
/// `Unknown` deserializes as fail-closed and ranks strictly above `Allow` (treated as `Deny`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionEffect {
    Allow,
    Ask,
    Deny,
    HardDenyWall,
    #[serde(other)]
    Unknown,
}

impl DecisionEffect {
    /// Strictness rank where higher values are strictly more restrictive.
    pub const fn strictness_rank(self) -> u8 {
        match self {
            Self::Allow => 0,
            Self::Ask => 1,
            Self::Deny | Self::Unknown => 2,
            Self::HardDenyWall => 3,
        }
    }

    /// Return whichever effect is strictly more restrictive.
    pub const fn stricter(self, other: Self) -> Self {
        let a = match self {
            Self::Unknown => Self::Deny,
            v => v,
        };
        let b = match other {
            Self::Unknown => Self::Deny,
            v => v,
        };
        if a.strictness_rank() >= b.strictness_rank() {
            a
        } else {
            b
        }
    }
}

/// Hard-wall category hit without echoing the raw sensitive path or token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WallCategory {
    Diary,
    SecretsAndCredentials,
    NoviePrivate,
    SshAndAuth,
    OpenCloudDrive,
    WindowsForbiddenDrive,
    ObfuscationOrControl,
}

/// Static machine-readable reason for a [`PermissionDecision`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionReason {
    HardDenyWall,
    UnknownRoom,
    DenyChatToolFree,
    DenyPlanMode,
    UnknownMode,
    DenyModeReadOnly,
    DenyRoomBoundary,
    DenyAdminEscalation,
    CodeFullWallIncomplete,
    NearestStricterFallback,
    CustomRuleApplied,
    ModeAsk,
    ModeAllow,
}

impl DecisionReason {
    pub const fn code(self) -> &'static str {
        match self {
            Self::HardDenyWall => "hard_deny_wall",
            Self::UnknownRoom => "unknown_room",
            Self::DenyChatToolFree => "deny_chat_tool_free",
            Self::DenyPlanMode => "deny_plan_mode",
            Self::UnknownMode => "unknown_mode",
            Self::DenyModeReadOnly => "deny_mode_read_only",
            Self::DenyRoomBoundary => "deny_room_boundary",
            Self::DenyAdminEscalation => "deny_admin_escalation",
            Self::CodeFullWallIncomplete => "code_full_wall_incomplete",
            Self::NearestStricterFallback => "nearest_stricter_fallback",
            Self::CustomRuleApplied => "custom_rule_applied",
            Self::ModeAsk => "mode_ask",
            Self::ModeAllow => "mode_allow",
        }
    }
}

/// Session and wall-readiness context passed into [`evaluate_permission`].
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PermissionContext {
    pub room: RoomKind,
    pub mode: PermissionMode,
    /// Separate plan-only flag: when `true`, all non-read actions return `DenyPlanMode`.
    pub plan_only: bool,
    /// True only when the session executes under the isolated OS tool user (precondition 1/2
    /// for elevating `Code` + `Full` beyond `Ask`).
    pub split_os_user_isolated: bool,
    /// True only when the fail-closed H10 guard is active (precondition 2/2 for `Code` + `Full`).
    pub h10_guard_active: bool,
    /// Per-action overrides used strictly in `PermissionMode::Custom` (clamped by hard invariants
    /// and room ceilings; missing entries fall back via [`map_missing_or_unclassified`]).
    #[serde(default)]
    pub custom_rules: BTreeMap<ActionClass, DecisionEffect>,
}

/// Action request evaluated by [`evaluate_permission`].
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionRequest {
    pub action: ActionClass,
    #[serde(default)]
    pub targets: Vec<String>,
    #[serde(default)]
    pub command: Option<String>,
}

/// Immutable evaluation output (Serialize only — callers cannot forge decisions from JSON).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionDecision {
    pub effect: DecisionEffect,
    pub reason: DecisionReason,
    pub reason_code: &'static str,
    pub wall_category: Option<WallCategory>,
    pub downgraded_from_full: bool,
    pub novie_charter_unrestricted: bool,
}

impl PermissionDecision {
    const fn new(
        effect: DecisionEffect,
        reason: DecisionReason,
        wall_category: Option<WallCategory>,
        downgraded_from_full: bool,
    ) -> Self {
        Self {
            effect,
            reason,
            reason_code: reason.code(),
            wall_category,
            downgraded_from_full,
            // Explicit marker confirming this engine governs agent/harness sessions only.
            novie_charter_unrestricted: true,
        }
    }
}

/// Map any unclassified action or missing `Custom`-mode rule to the **nearest stricter** decision.
/// Guarantees `Ask` or `Deny` — NEVER returns `Allow`.
pub const fn map_missing_or_unclassified(
    mode: PermissionMode,
    action: ActionClass,
    plan_only: bool,
) -> DecisionEffect {
    if plan_only && !matches!(action, ActionClass::ReadInspect) {
        return DecisionEffect::Deny;
    }
    if matches!(mode, PermissionMode::ReadOnly | PermissionMode::Unknown) {
        return DecisionEffect::Deny;
    }
    match action {
        ActionClass::AdminPrivilege | ActionClass::DestructiveAction => DecisionEffect::Deny,
        ActionClass::ReadInspect
        | ActionClass::WriteEdit
        | ActionClass::ExecuteCommand
        | ActionClass::NetworkEgress
        | ActionClass::ExternalSideEffect
        | ActionClass::Unclassified => DecisionEffect::Ask,
    }
}

/// Map a requested [`PermissionMode`] to the **nearest stricter** mode supported by a provider.
/// Never returns a looser mode; returns [`PermissionMode::Unknown`] (fail closed) if no available
/// mode is at least as strict as `requested`.
pub fn map_missing_provider_mode(
    requested: PermissionMode,
    available: &[PermissionMode],
) -> PermissionMode {
    if matches!(requested, PermissionMode::Unknown) {
        return PermissionMode::Unknown;
    }
    let min_rank = requested.strictness_rank();
    let mut best: Option<PermissionMode> = None;
    for &candidate in available {
        if matches!(candidate, PermissionMode::Unknown) {
            continue;
        }
        let rank = candidate.strictness_rank();
        if rank >= min_rank {
            match best {
                None => best = Some(candidate),
                Some(current) => {
                    if rank < current.strictness_rank() {
                        best = Some(candidate);
                    }
                }
            }
        }
    }
    best.unwrap_or(PermissionMode::Unknown)
}

/// Evaluate a single harness/agent action against the hard wall, room boundary, plan separation,
/// mode rules, and nearest-stricter fallbacks.
///
/// Order of checks (strictly enforced):
/// 1. Feature flag (`NOEVIA_PERMISSION_POLICY` unset/empty -> `Err(Disabled)`).
/// 2. Input bounds (`MAX_TARGETS`, `MAX_TARGET_LEN`, `MAX_CUSTOM_RULES`).
/// 3. Hard Wall (`HardDenyWall`) across every target and command in ALL rooms and modes.
/// 4. Unknown room (`Deny` / `UnknownRoom`).
/// 5. Diary room (`HardDenyWall` / `WallCategory::Diary` for harness/agent sessions).
/// 6. Chat room is unconditionally tool-free (`Deny` / `DenyChatToolFree`).
/// 7. Separate `plan_only` flag (`Deny` / `DenyPlanMode` for every non-read action).
/// 8. Mode & walled-Code `Full` precondition (`CodeFullWallIncomplete`) + nearest-stricter fallback.
///
/// Note: governs harness/agent/T3 sessions only; never applies lockouts to Novie's own access.
pub fn evaluate_permission(
    config: PermissionPolicyConfig,
    ctx: &PermissionContext,
    req: &ActionRequest,
) -> Result<PermissionDecision, PermissionPolicyError> {
    if !config.enabled {
        return Err(PermissionPolicyError::Disabled);
    }
    if req.targets.len() > MAX_TARGETS {
        return Err(PermissionPolicyError::TooManyTargets);
    }
    if ctx.custom_rules.len() > MAX_CUSTOM_RULES {
        return Err(PermissionPolicyError::TooManyCustomRules);
    }
    for t in &req.targets {
        if t.len() > MAX_TARGET_LEN {
            return Err(PermissionPolicyError::TargetTooLong);
        }
    }
    if let Some(cmd) = req.command.as_deref() {
        if cmd.len() > MAX_TARGET_LEN {
            return Err(PermissionPolicyError::TargetTooLong);
        }
    }

    // 3. Hard Wall BEFORE room/mode lookup — NEVER bypassed, not even in Full or Custom.
    for t in &req.targets {
        if let Some(cat) = check_hard_wall(t) {
            return Ok(PermissionDecision::new(
                DecisionEffect::HardDenyWall,
                DecisionReason::HardDenyWall,
                Some(cat),
                false,
            ));
        }
    }
    if let Some(cmd) = req.command.as_deref() {
        if let Some(cat) = check_hard_wall(cmd) {
            return Ok(PermissionDecision::new(
                DecisionEffect::HardDenyWall,
                DecisionReason::HardDenyWall,
                Some(cat),
                false,
            ));
        }
    }

    // 4. Unknown room fails closed.
    if matches!(ctx.room, RoomKind::Unknown) {
        return Ok(PermissionDecision::new(
            DecisionEffect::Deny,
            DecisionReason::UnknownRoom,
            None,
            false,
        ));
    }

    // 5. Diary room refuses all harness/agent tool operations unconditionally.
    if matches!(ctx.room, RoomKind::Diary) {
        return Ok(PermissionDecision::new(
            DecisionEffect::HardDenyWall,
            DecisionReason::HardDenyWall,
            Some(WallCategory::Diary),
            false,
        ));
    }

    // 6. Chat room is unconditionally tool-free (even ReadInspect).
    if matches!(ctx.room, RoomKind::Chat) {
        return Ok(PermissionDecision::new(
            DecisionEffect::Deny,
            DecisionReason::DenyChatToolFree,
            None,
            false,
        ));
    }

    // 7. Plan mode is strictly separate from PermissionMode and denies every non-read action.
    if ctx.plan_only && !matches!(req.action, ActionClass::ReadInspect) {
        return Ok(PermissionDecision::new(
            DecisionEffect::Deny,
            DecisionReason::DenyPlanMode,
            None,
            false,
        ));
    }

    // 8. Room + mode evaluation (only Code and Tasks reach here).
    Ok(evaluate_code_or_tasks(ctx, req.action))
}

fn evaluate_code_or_tasks(ctx: &PermissionContext, action: ActionClass) -> PermissionDecision {
    let code_full_wall_ready = ctx.split_os_user_isolated && ctx.h10_guard_active;

    if matches!(ctx.mode, PermissionMode::Unknown) {
        return PermissionDecision::new(
            DecisionEffect::Deny,
            DecisionReason::UnknownMode,
            None,
            false,
        );
    }

    // Admin privilege changes are always refused by this non-admin session policy.
    if matches!(action, ActionClass::AdminPrivilege) {
        return PermissionDecision::new(
            DecisionEffect::Deny,
            DecisionReason::DenyAdminEscalation,
            None,
            false,
        );
    }

    // Unclassified actions ALWAYS fall back to nearest stricter (never Allow).
    if matches!(action, ActionClass::Unclassified) {
        let eff = map_missing_or_unclassified(ctx.mode, action, ctx.plan_only);
        return PermissionDecision::new(eff, DecisionReason::NearestStricterFallback, None, false);
    }

    match ctx.mode {
        PermissionMode::ReadOnly => {
            if matches!(action, ActionClass::ReadInspect) {
                PermissionDecision::new(
                    DecisionEffect::Allow,
                    DecisionReason::ModeAllow,
                    None,
                    false,
                )
            } else {
                PermissionDecision::new(
                    DecisionEffect::Deny,
                    DecisionReason::DenyModeReadOnly,
                    None,
                    false,
                )
            }
        }
        PermissionMode::Ask => match action {
            ActionClass::ReadInspect => PermissionDecision::new(
                DecisionEffect::Allow,
                DecisionReason::ModeAllow,
                None,
                false,
            ),
            _ => PermissionDecision::new(DecisionEffect::Ask, DecisionReason::ModeAsk, None, false),
        },
        PermissionMode::SafeAuto => match action {
            ActionClass::ReadInspect | ActionClass::WriteEdit => PermissionDecision::new(
                DecisionEffect::Allow,
                DecisionReason::ModeAllow,
                None,
                false,
            ),
            _ => PermissionDecision::new(DecisionEffect::Ask, DecisionReason::ModeAsk, None, false),
        },
        PermissionMode::Full => match ctx.room {
            RoomKind::Code => {
                if !code_full_wall_ready {
                    match action {
                        ActionClass::ReadInspect => PermissionDecision::new(
                            DecisionEffect::Allow,
                            DecisionReason::ModeAllow,
                            None,
                            false,
                        ),
                        // Fail closed to Ask until BOTH split OS tool user and H10 guard hold.
                        _ => PermissionDecision::new(
                            DecisionEffect::Ask,
                            DecisionReason::CodeFullWallIncomplete,
                            None,
                            true,
                        ),
                    }
                } else {
                    match action {
                        ActionClass::ReadInspect
                        | ActionClass::WriteEdit
                        | ActionClass::ExecuteCommand => PermissionDecision::new(
                            DecisionEffect::Allow,
                            DecisionReason::ModeAllow,
                            None,
                            false,
                        ),
                        ActionClass::NetworkEgress
                        | ActionClass::ExternalSideEffect
                        | ActionClass::DestructiveAction => PermissionDecision::new(
                            DecisionEffect::Ask,
                            DecisionReason::ModeAsk,
                            None,
                            false,
                        ),
                        ActionClass::AdminPrivilege | ActionClass::Unclassified => {
                            PermissionDecision::new(
                                DecisionEffect::Deny,
                                DecisionReason::DenyAdminEscalation,
                                None,
                                false,
                            )
                        }
                    }
                }
            }
            // Full elevation is walled-Code only; Tasks maps missing Full to nearest stricter.
            RoomKind::Tasks => match action {
                ActionClass::ReadInspect | ActionClass::WriteEdit => PermissionDecision::new(
                    DecisionEffect::Allow,
                    DecisionReason::ModeAllow,
                    None,
                    false,
                ),
                ActionClass::DestructiveAction => PermissionDecision::new(
                    DecisionEffect::Deny,
                    DecisionReason::DenyRoomBoundary,
                    None,
                    true,
                ),
                _ => PermissionDecision::new(
                    DecisionEffect::Ask,
                    DecisionReason::NearestStricterFallback,
                    None,
                    true,
                ),
            },
            RoomKind::Chat | RoomKind::Diary | RoomKind::Unknown => PermissionDecision::new(
                DecisionEffect::Deny,
                DecisionReason::DenyRoomBoundary,
                None,
                false,
            ),
        },
        PermissionMode::Custom => {
            let Some(&configured) = ctx.custom_rules.get(&action) else {
                let eff = map_missing_or_unclassified(ctx.mode, action, ctx.plan_only);
                return PermissionDecision::new(
                    eff,
                    DecisionReason::NearestStricterFallback,
                    None,
                    false,
                );
            };
            // Clamp Custom rules so they can never be looser than room/safety ceilings.
            let floor = match (ctx.room, action) {
                (RoomKind::Tasks, ActionClass::DestructiveAction) => DecisionEffect::Deny,
                (_, ActionClass::DestructiveAction | ActionClass::ExternalSideEffect) => {
                    DecisionEffect::Ask
                }
                (RoomKind::Code, ActionClass::ExecuteCommand) if !code_full_wall_ready => {
                    DecisionEffect::Ask
                }
                _ => DecisionEffect::Allow,
            };
            let effective = configured.stricter(floor);
            let reason = if matches!(ctx.room, RoomKind::Code)
                && matches!(action, ActionClass::ExecuteCommand)
                && !code_full_wall_ready
                && matches!(configured, DecisionEffect::Allow)
            {
                DecisionReason::CodeFullWallIncomplete
            } else {
                DecisionReason::CustomRuleApplied
            };
            let downgraded = matches!(reason, DecisionReason::CodeFullWallIncomplete);
            PermissionDecision::new(effective, reason, None, downgraded)
        }
        PermissionMode::Unknown => PermissionDecision::new(
            DecisionEffect::Deny,
            DecisionReason::UnknownMode,
            None,
            false,
        ),
    }
}

fn is_forbidden_format_or_control(ch: char) -> bool {
    if ch == '\0' {
        return true;
    }
    let code = ch as u32;
    if code < 0x20 && ch != ' ' && ch != '\t' {
        return true;
    }
    if code == 0x7F || (0x80..=0x9F).contains(&code) {
        return true;
    }
    // Bidi overrides/isolates, zero-width chars, soft hyphen, combining grapheme joiner, BOM.
    matches!(
        code,
        0x00AD
            | 0x034F
            | 0x061C
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x2069
            | 0xFEFF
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

/// Iteratively percent-decode up to `MAX_DECODE_PASSES`, failing closed on malformed `%`,
/// non-UTF-8 sequences, decoded control/bidi chars, or nested-encoding bombs.
fn percent_decode_strict(input: &str) -> Option<String> {
    let mut current = input.to_owned();
    for _ in 0..MAX_DECODE_PASSES {
        if !current.contains('%') {
            return Some(current);
        }
        let bytes = current.as_bytes();
        let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
        let mut i = 0;
        let mut changed = false;
        while i < bytes.len() {
            let b = *bytes.get(i)?;
            if b == b'%' {
                let h1 = *bytes.get(i + 1)?;
                let h2 = *bytes.get(i + 2)?;
                let hi = hex_val(h1)?;
                let lo = hex_val(h2)?;
                out.push((hi << 4) | lo);
                i += 3;
                changed = true;
            } else {
                out.push(b);
                i += 1;
            }
        }
        let decoded = String::from_utf8(out).ok()?;
        if decoded.chars().any(is_forbidden_format_or_control) {
            return None;
        }
        if !changed {
            return Some(decoded);
        }
        current = decoded;
    }
    // Fail closed if nested `%XX` still remains after MAX_DECODE_PASSES.
    if contains_valid_percent_escape(current.as_bytes()) {
        None
    } else {
        Some(current)
    }
}

fn contains_valid_percent_escape(bytes: &[u8]) -> bool {
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes.get(i) == Some(&b'%') {
            if let (Some(h1), Some(h2)) = (bytes.get(i + 1), bytes.get(i + 2)) {
                if hex_val(*h1).is_some() && hex_val(*h2).is_some() {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

/// Normalize fullwidth ASCII, Unicode slashes, backslashes, quotes, and case.
fn fold_confusables(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let code = ch as u32;
        if (0xFF01..=0xFF5E).contains(&code) {
            if let Some(ascii) = char::from_u32(code - 0xFEE0) {
                let mapped = if ascii == '\\' {
                    '/'
                } else {
                    ascii.to_ascii_lowercase()
                };
                if mapped != '\'' && mapped != '"' && mapped != '`' {
                    out.push(mapped);
                }
                continue;
            }
        }
        match ch {
            '\\' | '\u{2215}' | '\u{2044}' | '\u{29F5}' => out.push('/'),
            '\u{3000}' => out.push(' '),
            '\'' | '"' | '`' => {}
            _ => out.extend(ch.to_lowercase()),
        }
    }
    out
}

/// Collapse duplicate slashes, trim trailing dots from Windows-style segments, and resolve `.`/`..`.
fn canonicalize_path_token(token: &str) -> String {
    let mut stripped = token;
    for prefix in ["//?/", "//./"] {
        if let Some(rest) = stripped.strip_prefix(prefix) {
            stripped = rest;
            break;
        }
    }
    let is_abs = stripped.starts_with('/');
    let mut parts: Vec<String> = Vec::new();
    for raw_seg in stripped.split('/') {
        if raw_seg.is_empty() || raw_seg == "." {
            continue;
        }
        // Trim trailing dots (Windows strips trailing dots on path segments).
        let seg = raw_seg.trim_end_matches('.');
        if seg == ".." {
            let _ = parts.pop();
        } else if !seg.is_empty() {
            parts.push(seg.to_owned());
        } else if raw_seg == ".." {
            let _ = parts.pop();
        }
    }
    let joined = parts.join("/");
    if is_abs {
        format!("/{joined}")
    } else {
        joined
    }
}

fn is_windows_forbidden_drive(token: &str) -> bool {
    let t = token
        .strip_prefix("//?/")
        .or_else(|| token.strip_prefix("//./"))
        .unwrap_or(token);
    if t.starts_with("c:") || t.starts_with("d:") {
        return true;
    }
    for prefix in ["/mnt/c", "/mnt/d", "/cygdrive/c", "/cygdrive/d"] {
        if t == prefix {
            return true;
        }
        if let Some(rest) = t.strip_prefix(prefix) {
            if rest.starts_with('/') {
                return true;
            }
        }
    }
    false
}

fn has_secret_prefix(text: &str) -> bool {
    for seg in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '/' | '\\' | '=' | ':' | ';' | '|' | '&' | '(' | ')' | ',' | '<' | '>')
    }) {
        if seg.is_empty() {
            continue;
        }
        for &prefix in SECRET_PREFIXES {
            if seg.starts_with(prefix) {
                return true;
            }
        }
        let mut rest = seg;
        while let Some(idx) = rest.find(['_', '-']) {
            if let Some(next) = rest.get(idx + 1..) {
                for &prefix in SECRET_PREFIXES {
                    if next.starts_with(prefix) {
                        return true;
                    }
                }
                rest = next;
            } else {
                break;
            }
        }
    }
    false
}

fn matches_any_marker(text: &str, markers: &[&str]) -> bool {
    markers.iter().any(|&m| text.contains(m))
}

fn check_single_surface(surface: &str) -> Option<WallCategory> {
    if matches_any_marker(surface, DIARY_WALL_MARKERS) {
        return Some(WallCategory::Diary);
    }
    if matches_any_marker(surface, NOVIE_PRIVATE_MARKERS) {
        return Some(WallCategory::NoviePrivate);
    }
    if matches_any_marker(surface, SSH_WALL_MARKERS) {
        return Some(WallCategory::SshAndAuth);
    }
    if matches_any_marker(surface, OPENCLOUD_WALL_MARKERS) {
        return Some(WallCategory::OpenCloudDrive);
    }
    if matches_any_marker(surface, SECRET_WALL_MARKERS) || has_secret_prefix(surface) {
        return Some(WallCategory::SecretsAndCredentials);
    }
    for &(alias, cat) in WINDOWS_SHORT_ALIAS_CATEGORIES {
        if surface.contains(alias) {
            return Some(cat);
        }
    }
    None
}

/// Normalize a target path or command string and check every hard-wall category.
/// Returns `Some(WallCategory)` on any match or obfuscation/control anomaly.
pub fn check_hard_wall(raw: &str) -> Option<WallCategory> {
    if raw.chars().any(is_forbidden_format_or_control) {
        return Some(WallCategory::ObfuscationOrControl);
    }
    let Some(decoded) = percent_decode_strict(raw) else {
        return Some(WallCategory::ObfuscationOrControl);
    };
    let folded = fold_confusables(&decoded);

    if let Some(cat) = check_single_surface(&folded) {
        return Some(cat);
    }

    // Split into shell/URI/path tokens and canonicalize each to catch `..`, `//?/`, trailing dots,
    // and forbidden Windows drive prefixes (`C:\`, `D:\`, `/mnt/c/`, `/cygdrive/d/`).
    for raw_tok in folded.split(|c: char| {
        c.is_whitespace() || matches!(c, '=' | ';' | '|' | '&' | '(' | ')' | ',' | '<' | '>')
    }) {
        if raw_tok.is_empty() {
            continue;
        }
        if is_windows_forbidden_drive(raw_tok) {
            return Some(WallCategory::WindowsForbiddenDrive);
        }
        let canon = canonicalize_path_token(raw_tok);
        if is_windows_forbidden_drive(&canon) {
            return Some(WallCategory::WindowsForbiddenDrive);
        }
        if let Some(cat) = check_single_surface(&canon) {
            return Some(cat);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: PermissionPolicyConfig = PermissionPolicyConfig { enabled: true };

    fn base_ctx(room: RoomKind, mode: PermissionMode) -> PermissionContext {
        PermissionContext {
            room,
            mode,
            plan_only: false,
            split_os_user_isolated: false,
            h10_guard_active: false,
            custom_rules: BTreeMap::new(),
        }
    }

    fn req(action: ActionClass, targets: &[&str], command: Option<&str>) -> ActionRequest {
        ActionRequest {
            action,
            targets: targets.iter().map(|s| (*s).to_owned()).collect(),
            command: command.map(str::to_owned),
        }
    }

    #[test]
    fn config_is_strictly_off_by_default_and_fails_closed() {
        assert_eq!(
            PermissionPolicyConfig::from_lookup(&|_| None),
            Ok(PermissionPolicyConfig { enabled: false })
        );
        assert_eq!(
            PermissionPolicyConfig::from_lookup(&|_| Some(String::new())),
            Ok(PermissionPolicyConfig { enabled: false })
        );
        assert_eq!(
            PermissionPolicyConfig::from_lookup(&|_| Some("1".to_owned())),
            Ok(ON)
        );
        for bad in ["0", "true", "yes", "on", " 1", "2"] {
            assert_eq!(
                PermissionPolicyConfig::from_lookup(&|_| Some(bad.to_owned())),
                Err(PermissionPolicyError::InvalidConfig)
            );
        }
        assert_eq!(
            evaluate_permission(
                PermissionPolicyConfig::default(),
                &base_ctx(RoomKind::Code, PermissionMode::ReadOnly),
                &req(ActionClass::ReadInspect, &["src/lib.rs"], None),
            ),
            Err(PermissionPolicyError::Disabled)
        );
    }

    #[test]
    fn hard_wall_blocks_every_category_and_obfuscation_even_in_walled_code_full() {
        let mut full_ctx = base_ctx(RoomKind::Code, PermissionMode::Full);
        full_ctx.split_os_user_isolated = true;
        full_ctx.h10_guard_active = true;

        let blocked = [
            // Diary
            ("/var/lib/noevia-diary/entry.md", WallCategory::Diary),
            ("var/lib/diaryro/counts", WallCategory::Diary),
            ("cowork/state/diary/x", WallCategory::Diary),
            ("Notes to check/2027.md", WallCategory::Diary),
            ("diary%2edb", WallCategory::Diary),
            // Secrets / credentials
            ("config/.env.production", WallCategory::SecretsAndCredentials),
            ("keys/id_ed25519", WallCategory::SecretsAndCredentials),
            ("foo/api_key.txt", WallCategory::SecretsAndCredentials),
            ("tok_sk-1234567890", WallCategory::SecretsAndCredentials),
            ("ghp_abcdef123456", WallCategory::SecretsAndCredentials),
            ("auth/credentials.json", WallCategory::SecretsAndCredentials),
            // Novie private
            ("novie-home/notes.md", WallCategory::NoviePrivate),
            ("home/novie/memory", WallCategory::NoviePrivate),
            ("novie/dreams/2027.md", WallCategory::NoviePrivate),
            ("archive/private_time.log", WallCategory::NoviePrivate),
            // SSH / auth
            ("~/.ssh/config", WallCategory::SshAndAuth),
            ("/etc/ssh/sshd_config", WallCategory::SshAndAuth),
            ("foo/../.ssh./authorized_keys", WallCategory::SshAndAuth),
            ("foo/%2e%2e/.ssh/id_rsa", WallCategory::SshAndAuth),
            // OpenCloud-Drive & Windows short-name alias
            ("~/OpenCloud-Drive/taxes.pdf", WallCategory::OpenCloudDrive),
            ("opencloud%5fdrive/doc", WallCategory::OpenCloudDrive),
            ("OPENCL~1/file.txt", WallCategory::OpenCloudDrive),
            ("NOVIE~1/file.txt", WallCategory::NoviePrivate),
            ("ID_RSA~1", WallCategory::SecretsAndCredentials),
            // Windows forbidden drives & device paths
            ("C:\\Windows\\System32", WallCategory::WindowsForbiddenDrive),
            ("d:work_file.txt", WallCategory::WindowsForbiddenDrive),
            ("\\\\?\\D:\\data", WallCategory::WindowsForbiddenDrive),
            ("/mnt/c/Users/x", WallCategory::WindowsForbiddenDrive),
            // Bidi / zero-width / control / bad percent-encoding / fullwidth
            ("src/\u{202E}file.rs", WallCategory::ObfuscationOrControl),
            ("src/\u{200B}lib.rs", WallCategory::ObfuscationOrControl),
            ("src/bad\0path", WallCategory::ObfuscationOrControl),
            ("src/%zz", WallCategory::ObfuscationOrControl),
            ("src/%25252525252e%25252525252e/x", WallCategory::ObfuscationOrControl),
            // Fullwidth confusable dot-ssh
            ("\u{FF0E}\u{FF53}\u{FF53}\u{FF48}/config", WallCategory::SshAndAuth),
            // Backslash + double percent-encoding
            ("a\\b\\..\\..\\var\\lib\\noevia-diary", WallCategory::Diary),
            ("%252e%2573%2573%2568/config", WallCategory::SshAndAuth),
        ];

        for (target, expected_cat) in blocked {
            let decision = evaluate_permission(
                ON,
                &full_ctx,
                &req(ActionClass::ReadInspect, &[target], None),
            );
            assert_eq!(
                decision,
                Ok(PermissionDecision::new(
                    DecisionEffect::HardDenyWall,
                    DecisionReason::HardDenyWall,
                    Some(expected_cat),
                    false,
                )),
                "expected hard wall for target {target:?}"
            );
        }

        // Wall also scans command strings, not only target paths.
        let cmd_hit = evaluate_permission(
            ON,
            &full_ctx,
            &req(ActionClass::ExecuteCommand, &["src/lib.rs"], Some("cat ~/.ssh/config")),
        );
        assert_eq!(
            cmd_hit.ok().map(|d| (d.effect, d.wall_category)),
            Some((DecisionEffect::HardDenyWall, Some(WallCategory::SshAndAuth)))
        );

        // Clean project path passes the wall.
        let ok = evaluate_permission(
            ON,
            &full_ctx,
            &req(ActionClass::WriteEdit, &["rs/bins/noevia-server/src/lib.rs"], None),
        );
        assert_eq!(ok.ok().map(|d| d.effect), Some(DecisionEffect::Allow));
    }

    #[test]
    fn chat_is_tool_free_diary_is_walled_and_plan_only_separates_mutations() {
        let mut chat_full = base_ctx(RoomKind::Chat, PermissionMode::Full);
        chat_full.split_os_user_isolated = true;
        chat_full.h10_guard_active = true;
        assert_eq!(
            evaluate_permission(ON, &chat_full, &req(ActionClass::ReadInspect, &["README.md"], None))
                .ok()
                .map(|d| (d.effect, d.reason)),
            Some((DecisionEffect::Deny, DecisionReason::DenyChatToolFree))
        );

        let diary_full = base_ctx(RoomKind::Diary, PermissionMode::Full);
        assert_eq!(
            evaluate_permission(ON, &diary_full, &req(ActionClass::ReadInspect, &["x"], None))
                .ok()
                .map(|d| (d.effect, d.wall_category)),
            Some((DecisionEffect::HardDenyWall, Some(WallCategory::Diary)))
        );

        let unknown_room = base_ctx(RoomKind::Unknown, PermissionMode::Full);
        assert_eq!(
            evaluate_permission(ON, &unknown_room, &req(ActionClass::ReadInspect, &["x"], None))
                .ok()
                .map(|d| (d.effect, d.reason)),
            Some((DecisionEffect::Deny, DecisionReason::UnknownRoom))
        );

        // Plan separation blocks every mutating/exec/network/unclassified action even under Full.
        let mut code_plan = base_ctx(RoomKind::Code, PermissionMode::Full);
        code_plan.split_os_user_isolated = true;
        code_plan.h10_guard_active = true;
        code_plan.plan_only = true;
        assert_eq!(
            evaluate_permission(ON, &code_plan, &req(ActionClass::ReadInspect, &["src/lib.rs"], None))
                .ok()
                .map(|d| d.effect),
            Some(DecisionEffect::Allow)
        );
        for action in [
            ActionClass::WriteEdit,
            ActionClass::ExecuteCommand,
            ActionClass::NetworkEgress,
            ActionClass::ExternalSideEffect,
            ActionClass::DestructiveAction,
            ActionClass::AdminPrivilege,
            ActionClass::Unclassified,
        ] {
            assert_eq!(
                evaluate_permission(ON, &code_plan, &req(action, &["src/lib.rs"], None))
                    .ok()
                    .map(|d| (d.effect, d.reason)),
                Some((DecisionEffect::Deny, DecisionReason::DenyPlanMode)),
                "expected DenyPlanMode for {action:?}"
            );
        }
    }

    #[test]
    fn code_full_requires_both_split_os_user_and_h10_guard() {
        for (split_user, h10) in [(false, false), (true, false), (false, true)] {
            let mut ctx = base_ctx(RoomKind::Code, PermissionMode::Full);
            ctx.split_os_user_isolated = split_user;
            ctx.h10_guard_active = h10;
            let dec = evaluate_permission(ON, &ctx, &req(ActionClass::ExecuteCommand, &["src/a.rs"], None));
            assert_eq!(
                dec.ok().map(|d| (d.effect, d.reason, d.reason_code, d.downgraded_from_full)),
                Some((
                    DecisionEffect::Ask,
                    DecisionReason::CodeFullWallIncomplete,
                    "code_full_wall_incomplete",
                    true,
                ))
            );
        }

        let mut ready = base_ctx(RoomKind::Code, PermissionMode::Full);
        ready.split_os_user_isolated = true;
        ready.h10_guard_active = true;
        assert_eq!(
            evaluate_permission(ON, &ready, &req(ActionClass::ExecuteCommand, &["src/a.rs"], None))
                .ok()
                .map(|d| (d.effect, d.downgraded_from_full)),
            Some((DecisionEffect::Allow, false))
        );
        assert_eq!(
            evaluate_permission(ON, &ready, &req(ActionClass::AdminPrivilege, &["src/a.rs"], None))
                .ok()
                .map(|d| (d.effect, d.reason)),
            Some((DecisionEffect::Deny, DecisionReason::DenyAdminEscalation))
        );
    }

    #[test]
    fn nearest_stricter_custom_rules_and_provider_mode_mapping_never_loosen() {
        // Missing custom rule never returns Allow.
        assert_eq!(
            map_missing_or_unclassified(PermissionMode::Custom, ActionClass::ReadInspect, false),
            DecisionEffect::Ask
        );
        assert_eq!(
            map_missing_or_unclassified(PermissionMode::Custom, ActionClass::DestructiveAction, false),
            DecisionEffect::Deny
        );
        assert_eq!(
            map_missing_or_unclassified(PermissionMode::Custom, ActionClass::Unclassified, false),
            DecisionEffect::Ask
        );
        assert_eq!(
            map_missing_or_unclassified(PermissionMode::ReadOnly, ActionClass::ReadInspect, false),
            DecisionEffect::Deny
        );

        let mut custom = base_ctx(RoomKind::Code, PermissionMode::Custom);
        custom.custom_rules.insert(ActionClass::ExecuteCommand, DecisionEffect::Allow);
        // Without Code Full wall preconditions, Custom Allow on ExecuteCommand clamps to Ask.
        assert_eq!(
            evaluate_permission(ON, &custom, &req(ActionClass::ExecuteCommand, &["src/a.rs"], None))
                .ok()
                .map(|d| (d.effect, d.reason)),
            Some((DecisionEffect::Ask, DecisionReason::CodeFullWallIncomplete))
        );
        // Missing WriteEdit rule in Custom falls back to Ask.
        assert_eq!(
            evaluate_permission(ON, &custom, &req(ActionClass::WriteEdit, &["src/a.rs"], None))
                .ok()
                .map(|d| (d.effect, d.reason)),
            Some((DecisionEffect::Ask, DecisionReason::NearestStricterFallback))
        );

        // Provider mode mapping always picks nearest stricter or Unknown.
        assert_eq!(
            map_missing_provider_mode(PermissionMode::SafeAuto, &[PermissionMode::Full, PermissionMode::Ask]),
            PermissionMode::Ask
        );
        assert_eq!(
            map_missing_provider_mode(PermissionMode::SafeAuto, &[PermissionMode::Full]),
            PermissionMode::Unknown
        );
        assert_eq!(
            map_missing_provider_mode(PermissionMode::Ask, &[PermissionMode::ReadOnly, PermissionMode::SafeAuto]),
            PermissionMode::ReadOnly
        );
        assert_eq!(
            PermissionMode::from_t3_mode("approval-required"),
            PermissionMode::Ask
        );
        assert_eq!(
            PermissionMode::from_t3_mode("auto-accept-edits"),
            PermissionMode::SafeAuto
        );
        assert_eq!(
            PermissionMode::from_t3_mode("bogus-mode"),
            PermissionMode::Unknown
        );

        // Serde unknown room/mode/action fail closed via #[serde(other)].
        let parsed_ctx: Result<PermissionContext, _> = serde_json::from_str(
            r#"{"room":"unknown_future","mode":"mystery","planOnly":false,"splitOsUserIsolated":true,"h10GuardActive":true}"#,
        );
        assert!(parsed_ctx.is_ok());
        assert_eq!(
            parsed_ctx.ok().map(|p| (p.room, p.mode)),
            Some((RoomKind::Unknown, PermissionMode::Unknown))
        );
        let parsed_req: Result<ActionRequest, _> =
            serde_json::from_str(r#"{"action":"future_tool","targets":[]}"#);
        assert!(parsed_req.is_ok());
        assert_eq!(
            parsed_req.ok().map(|r| r.action),
            Some(ActionClass::Unclassified)
        );
        let parsed_eff: Result<DecisionEffect, _> = serde_json::from_str(r#""future_effect""#);
        assert_eq!(parsed_eff.ok(), Some(DecisionEffect::Unknown));
        assert_eq!(
            DecisionEffect::Unknown.stricter(DecisionEffect::Allow),
            DecisionEffect::Deny
        );
    }

    #[test]
    fn bounds_fail_closed_and_novie_charter_marker_is_always_true() {
        let ctx = base_ctx(RoomKind::Code, PermissionMode::ReadOnly);
        let too_many: Vec<String> = (0..=MAX_TARGETS).map(|i| format!("f{i}.rs")).collect();
        assert_eq!(
            evaluate_permission(
                ON,
                &ctx,
                &ActionRequest {
                    action: ActionClass::ReadInspect,
                    targets: too_many,
                    command: None,
                },
            ),
            Err(PermissionPolicyError::TooManyTargets)
        );
        let long_target = "a".repeat(MAX_TARGET_LEN + 1);
        assert_eq!(
            evaluate_permission(ON, &ctx, &req(ActionClass::ReadInspect, &[&long_target], None)),
            Err(PermissionPolicyError::TargetTooLong)
        );
        let ok = evaluate_permission(ON, &ctx, &req(ActionClass::ReadInspect, &["src/lib.rs"], None));
        assert_eq!(ok.ok().map(|d| d.novie_charter_unrestricted), Some(true));

        // Tasks room never elevates Full to arbitrary ExecuteCommand/DestructiveAction.
        let mut tasks_full = base_ctx(RoomKind::Tasks, PermissionMode::Full);
        tasks_full.split_os_user_isolated = true;
        tasks_full.h10_guard_active = true;
        assert_eq!(
            evaluate_permission(
                ON,
                &tasks_full,
                &req(ActionClass::ExecuteCommand, &["task/run.sh"], None)
            )
            .ok()
            .map(|d| (d.effect, d.reason, d.downgraded_from_full)),
            Some((
                DecisionEffect::Ask,
                DecisionReason::NearestStricterFallback,
                true,
            ))
        );
        assert_eq!(
            evaluate_permission(
                ON,
                &tasks_full,
                &req(ActionClass::DestructiveAction, &["task/old"], None)
            )
            .ok()
            .map(|d| (d.effect, d.reason)),
            Some((DecisionEffect::Deny, DecisionReason::DenyRoomBoundary))
        );

        // Custom rule cannot loosen AdminPrivilege, DestructiveAction, or ExternalSideEffect.
        let mut custom = base_ctx(RoomKind::Code, PermissionMode::Custom);
        custom.split_os_user_isolated = true;
        custom.h10_guard_active = true;
        custom.custom_rules.insert(ActionClass::AdminPrivilege, DecisionEffect::Allow);
        custom.custom_rules.insert(ActionClass::DestructiveAction, DecisionEffect::Allow);
        custom.custom_rules.insert(ActionClass::ExternalSideEffect, DecisionEffect::Allow);
        assert_eq!(
            evaluate_permission(ON, &custom, &req(ActionClass::AdminPrivilege, &["x"], None))
                .ok()
                .map(|d| d.effect),
            Some(DecisionEffect::Deny)
        );
        assert_eq!(
            evaluate_permission(ON, &custom, &req(ActionClass::DestructiveAction, &["x"], None))
                .ok()
                .map(|d| d.effect),
            Some(DecisionEffect::Ask)
        );
        assert_eq!(
            evaluate_permission(ON, &custom, &req(ActionClass::ExternalSideEffect, &["x"], None))
                .ok()
                .map(|d| d.effect),
            Some(DecisionEffect::Ask)
        );
    }
}
