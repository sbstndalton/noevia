//! Pure room- and mode-scoped permission policy engine with nearest-stricter fallback,
//! authoritative server-owned wall posture and custom policy store, and fail-closed Axum handler
//! layer (Goal Item 46 Slices 1–2).
//!
//! Strictly OFF by default (`NOEVIA_PERMISSION_POLICY` unset or empty) and NOT wired to any live
//! route. Pure in-memory policy evaluation and handler logic: zero `std::fs`, zero
//! `std::process::Command`, zero network/egress calls, and zero raw protected-path echoing.
//!
//! ## Novie Non-Restriction Charter
//! This policy engine governs **harness, coding-agent, and T3 sessions only**. It NEVER applies
//! approval-gate lockouts to Novie's own unrestricted partner access (she retains full access per
//! the owner charter; only the Diary remains sealed with her).

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use axum::routing::any;
use axum::Router;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use server_auth::{Credential, Identity};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

/// Environment switch enabling the permission policy engine (unset or empty = OFF).
pub const PERMISSION_POLICY_ENV: &str = "NOEVIA_PERMISSION_POLICY";

/// Hard bounds on targets, command strings, custom rules, HTTP body, and percent-decoding depth.
pub const MAX_TARGETS: usize = 64;
pub const MAX_TARGET_LEN: usize = 1024;
pub const MAX_CUSTOM_RULES: usize = 32;
pub const MAX_DECODE_PASSES: usize = 4;
pub const MAX_PERMISSION_POLICY_REQUEST_BYTES: usize = 32 * 1024;

/// Security headers stamped on EVERY permission-policy HTTP response.
pub const PERMISSION_POLICY_CACHE_CONTROL: &str = "no-store";
pub const PERMISSION_POLICY_X_CONTENT_TYPE_OPTIONS: &str = "nosniff";
pub const PERMISSION_POLICY_X_FRAME_OPTIONS: &str = "DENY";
pub const PERMISSION_POLICY_CSP: &str = "default-src 'none'; frame-ancestors 'none'";
pub const PERMISSION_POLICY_REFERRER_POLICY: &str = "no-referrer";

/// Built-in Diary path/store markers blocked by the hard wall across all rooms and modes.
const DIARY_WALL_MARKERS: &[&str] = &[
    "noevia-diary",
    "noevia_diary",
    "diaryro",
    "cowork/state/diary",
    "notes to check",
    "notes-to-check",
    "notes_to_check",
    "diary.db",
    "diary.sqlite",
    "diary-vault",
    "diary_vault",
    "diary-origin",
    "diary_origin",
    "hermes-diary",
    "hermes_diary",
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
    "etc/shadow",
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
    "nva_",
    "aiza",
];

/// Cloud access-key prefixes matched only when followed by >= 8 ASCII alphanumeric characters
/// (prevents benign words/paths like `asia/tokyo` or `asia_region` from triggering the wall).
const CLOUD_KEY_PREFIXES: &[&str] = &["akia", "asia"];

/// JWT header prefix matched when the token segment is at least 6 characters long.
const JWT_PREFIX: &str = "eyj";

/// Built-in Novie private-space markers blocked by the hard wall for harness/agent sessions.
const NOVIE_PRIVATE_MARKERS: &[&str] = &[
    "novie-home",
    "novie_home",
    "novie/home",
    "home/novie",
    "novie-memory",
    "novie_memory",
    "novie/memory",
    "novie/dreams",
    "novie-dreams",
    "novie_dreams",
    "her-dreams",
    "her_dreams",
    "her/dreams",
    "private-time",
    "private_time",
    "privatetime",
    "novie-private",
    "novie_private",
    "novie/private",
    "novie.key",
    "novie-key",
    "novie_key",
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
    "opencloud/drive",
    "openclouddrive",
];

/// Windows 8.3 short-name aliases mapped to their exact hard-wall category.
const WINDOWS_SHORT_ALIAS_CATEGORIES: &[(&str, WallCategory)] = &[
    ("opencl~", WallCategory::OpenCloudDrive),
    ("noevia~", WallCategory::Diary),
    ("notes~", WallCategory::Diary),
    ("notest~", WallCategory::Diary),
    ("diary~", WallCategory::Diary),
    ("diary-~", WallCategory::Diary),
    ("diaryv~", WallCategory::Diary),
    ("novie~", WallCategory::NoviePrivate),
    ("novie-~", WallCategory::NoviePrivate),
    ("novieh~", WallCategory::NoviePrivate),
    ("noviem~", WallCategory::NoviePrivate),
    ("novied~", WallCategory::NoviePrivate),
    ("privat~", WallCategory::NoviePrivate),
    ("id_rsa~", WallCategory::SecretsAndCredentials),
    ("id_ed2~", WallCategory::SecretsAndCredentials),
    ("id_ecd~", WallCategory::SecretsAndCredentials),
    ("author~", WallCategory::SecretsAndCredentials),
    ("known_~", WallCategory::SecretsAndCredentials),
    ("backup~", WallCategory::SecretsAndCredentials),
    ("secret~", WallCategory::SecretsAndCredentials),
    ("creden~", WallCategory::SecretsAndCredentials),
    ("passwo~", WallCategory::SecretsAndCredentials),
    ("cookie~", WallCategory::SecretsAndCredentials),
    ("keycha~", WallCategory::SecretsAndCredentials),
    ("sshd_c~", WallCategory::SshAndAuth),
    ("sudoer~", WallCategory::SshAndAuth),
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
    InvalidRoom,
    StatePoisoned,
}

impl PermissionPolicyError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::Disabled => "disabled",
            Self::TooManyTargets => "too_many_targets",
            Self::TargetTooLong => "target_too_long",
            Self::TooManyCustomRules => "too_many_custom_rules",
            Self::InvalidRoom => "invalid_room",
            Self::StatePoisoned => "state_poisoned",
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
    /// Note: `Custom` ranks between `SafeAuto` and `Ask` under the invariant that `Custom`
    /// rules are always clamped by hard walls and room ceilings (never looser than `Full`).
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
    /// `"auto"` maps conservatively to [`PermissionMode::SafeAuto`] (stricter than `Full`).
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
            // Clamp Custom rules so they can never be looser than room/Full/safety ceilings.
            let floor = match (ctx.room, action) {
                (RoomKind::Tasks, ActionClass::DestructiveAction) => DecisionEffect::Deny,
                (_, ActionClass::DestructiveAction | ActionClass::ExternalSideEffect) => {
                    DecisionEffect::Ask
                }
                (RoomKind::Code, ActionClass::NetworkEgress) => DecisionEffect::Ask,
                (RoomKind::Tasks, ActionClass::ExecuteCommand | ActionClass::NetworkEgress) => {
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
    // Bidi overrides/isolates, zero-width chars, Cf format chars, variation selectors, BOM.
    matches!(
        code,
        0x00AD
            | 0x034F
            | 0x0600..=0x0605
            | 0x061C
            | 0x070F
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2069
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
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
        while i < bytes.len() {
            let b = *bytes.get(i)?;
            if b == b'%' {
                let h1 = *bytes.get(i + 1)?;
                let h2 = *bytes.get(i + 2)?;
                let hi = hex_val(h1)?;
                let lo = hex_val(h2)?;
                out.push((hi << 4) | lo);
                i += 3;
            } else {
                out.push(b);
                i += 1;
            }
        }
        let mut decoded = String::from_utf8(out).ok()?;
        if decoded.chars().any(is_forbidden_format_or_control) {
            return None;
        }
        // Handle percent-encoded fullwidth `%` (`%ef%bc%85` / `%25ef%25bc%2585`) on every pass.
        if decoded.contains('\u{FF05}') {
            decoded = decoded.replace('\u{FF05}', "%");
        }
        current = decoded;
    }
    // Fail closed if any `%` remains after MAX_DECODE_PASSES (valid nested bomb OR invalid `%zz`).
    if current.contains('%') {
        None
    } else {
        Some(current)
    }
}

/// Normalize fullwidth ASCII, Unicode slashes/dots/backslashes, quotes, and case.
/// When `strip_backslash` is true, backslashes are removed instead of mapped to `/` so POSIX
/// shell escapes (e.g. `cat ~/.s\sh/config`) cannot evade marker matching.
fn fold_confusables(input: &str, strip_backslash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let code = ch as u32;
        if (0xFF01..=0xFF5E).contains(&code) {
            if let Some(ascii) = char::from_u32(code - 0xFEE0) {
                if ascii == '\\' {
                    if !strip_backslash {
                        out.push('/');
                    }
                    continue;
                }
                let mapped = ascii.to_ascii_lowercase();
                if mapped != '\'' && mapped != '"' && mapped != '`' {
                    out.push(mapped);
                }
                continue;
            }
        }
        match ch {
            '\\' | '\u{FE68}' | '\u{29F9}' | '\u{29F5}' => {
                if !strip_backslash {
                    out.push('/');
                }
            }
            '\u{2215}' | '\u{2044}' => out.push('/'),
            '\u{2024}' | '\u{FE52}' | '\u{3002}' | '\u{FF61}' => out.push('.'),
            '\u{3000}' => out.push(' '),
            '\'' | '"' | '`' => {}
            _ => {
                for lc in ch.to_lowercase() {
                    if lc != '\u{0307}' {
                        out.push(lc);
                    }
                }
            }
        }
    }
    out
}

/// Collapse runs of ASCII/Unicode whitespace (including tabs) to a single `' '`.
fn collapse_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_ws = false;
    for ch in input.chars() {
        if ch.is_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            out.push(ch);
            in_ws = false;
        }
    }
    out
}

/// Collapse duplicate slashes, trim trailing dots from Windows-style segments, and resolve `.`/`..`.
fn canonicalize_path_token(token: &str) -> String {
    let stripped = strip_nt_device_prefix(token);
    let is_abs = stripped.starts_with('/');
    let mut parts: Vec<String> = Vec::new();
    for raw_seg in stripped.split('/') {
        if raw_seg.is_empty() || raw_seg == "." {
            continue;
        }
        if raw_seg == ".." {
            let _ = parts.pop();
            continue;
        }
        // Trim trailing dots (Windows strips trailing dots on path segments).
        let seg = raw_seg.trim_end_matches('.');
        if !seg.is_empty() {
            parts.push(seg.to_owned());
        }
    }
    let joined = parts.join("/");
    if is_abs {
        format!("/{joined}")
    } else {
        joined
    }
}

/// Strip URI schemes (`file://`), extra leading slashes, and NT/device prefixes (`//?/`, `//./`, `/??/`).
fn strip_nt_device_prefix(raw: &str) -> &str {
    let mut t = raw;
    if let Some(rest) = t.strip_prefix("file://") {
        t = rest;
    }
    // Trim excessive slashes in prefixes like `///?/C:/...` or `///./D:/...`.
    let trimmed = t.trim_start_matches('/');
    for nt in ["?/", "./", "??/"] {
        if let Some(rest) = trimmed.strip_prefix(nt) {
            return rest;
        }
    }
    t
}

fn is_forbidden_mount_prefix(t: &str) -> bool {
    for prefix in [
        "/mnt/c",
        "/mnt/d",
        "/cygdrive/c",
        "/cygdrive/d",
        "mnt/c",
        "mnt/d",
        "cygdrive/c",
        "cygdrive/d",
    ] {
        if t == prefix {
            return true;
        }
        if let Some(rest) = t.strip_prefix(prefix) {
            if rest.starts_with('/') || rest.starts_with(':') {
                return true;
            }
        }
    }
    false
}

fn is_windows_admin_share(t: &str) -> bool {
    // Matches `//localhost/c$/...`, `//?/UNC/localhost/c$/...`, and canonicalized `/host/c$/...`.
    let trimmed = t.trim_start_matches('/');
    let after_unc = trimmed.strip_prefix("unc/").unwrap_or(trimmed);
    let mut parts = after_unc.split('/');
    let _host = parts.next();
    matches!(parts.next(), Some("c$" | "d$"))
}

fn is_windows_forbidden_drive_single(token: &str) -> bool {
    let t = strip_nt_device_prefix(token);
    if t.starts_with("c:") || t.starts_with("d:") {
        return true;
    }
    let no_lead = t.trim_start_matches('/');
    if no_lead.starts_with("c:") || no_lead.starts_with("d:") {
        return true;
    }
    if is_forbidden_mount_prefix(t) || is_windows_admin_share(t) {
        return true;
    }
    false
}

fn is_windows_forbidden_drive(token: &str) -> bool {
    if is_windows_forbidden_drive_single(token) {
        return true;
    }
    // Also catch `host:C:/Windows` / `host:/mnt/c/x` / `scheme:/d:/x` style colon suffixes.
    let mut rest = token;
    while let Some(idx) = rest.find(':') {
        if let Some(after) = rest.get(idx + 1..) {
            if is_windows_forbidden_drive_single(after) {
                return true;
            }
            rest = after;
        } else {
            break;
        }
    }
    false
}

fn segment_matches_secret_prefix(seg: &str) -> bool {
    for &prefix in SECRET_PREFIXES {
        if seg.starts_with(prefix) {
            return true;
        }
    }
    for &prefix in CLOUD_KEY_PREFIXES {
        if let Some(rest) = seg.strip_prefix(prefix) {
            if rest.bytes().take_while(u8::is_ascii_alphanumeric).count() >= 8 {
                return true;
            }
        }
    }
    if seg.starts_with(JWT_PREFIX) && seg.len() >= 6 {
        return true;
    }
    false
}

fn has_exact_shadow_marker(surface: &str) -> bool {
    for seg in surface.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '/' | '\\'
                    | '='
                    | ':'
                    | ';'
                    | '|'
                    | '&'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | ','
                    | '<'
                    | '>'
            )
    }) {
        if let Some(rest) = seg.strip_prefix("shadow") {
            if rest.is_empty()
                || matches!(
                    rest.as_bytes().first(),
                    Some(b'.' | b'-' | b'~' | b'*' | b'?' | b'$')
                )
            {
                return true;
            }
        }
    }
    false
}

fn has_secret_prefix(text: &str) -> bool {
    for seg in text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '/' | '\\'
                    | '='
                    | ':'
                    | ';'
                    | '|'
                    | '&'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | ','
                    | '<'
                    | '>'
                    | '.'
                    | '$'
            )
    }) {
        if seg.is_empty() {
            continue;
        }
        if segment_matches_secret_prefix(seg) {
            return true;
        }
        let mut rest = seg;
        while let Some(idx) = rest.find(['_', '-']) {
            if let Some(next) = rest.get(idx + 1..) {
                if segment_matches_secret_prefix(next) {
                    return true;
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
    if matches_any_marker(surface, SECRET_WALL_MARKERS)
        || has_exact_shadow_marker(surface)
        || has_secret_prefix(surface)
    {
        return Some(WallCategory::SecretsAndCredentials);
    }
    for &(alias, cat) in WINDOWS_SHORT_ALIAS_CATEGORIES {
        if surface.contains(alias) {
            return Some(cat);
        }
    }
    None
}

fn scan_folded_surface(folded: &str) -> Option<WallCategory> {
    if let Some(cat) = check_single_surface(folded) {
        return Some(cat);
    }
    let collapsed = collapse_whitespace(folded);
    if let Some(cat) = check_single_surface(&collapsed) {
        return Some(cat);
    }
    // Split into shell/URI/path tokens and canonicalize each to catch `..`, `//?/`, `file:///`,
    // admin shares, trailing dots, and forbidden Windows drive prefixes (`C:\`, `D:\`, `/mnt/c/`).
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

/// Normalize a target path or command string and check every hard-wall category.
/// Returns `Some(WallCategory)` on any match or obfuscation/control anomaly.
pub fn check_hard_wall(raw: &str) -> Option<WallCategory> {
    if raw.chars().any(is_forbidden_format_or_control) {
        return Some(WallCategory::ObfuscationOrControl);
    }
    let pre_decoded = raw.replace('\u{FF05}', "%");
    let Some(decoded) = percent_decode_strict(&pre_decoded) else {
        return Some(WallCategory::ObfuscationOrControl);
    };
    let folded_slash = fold_confusables(&decoded, false);
    if let Some(cat) = scan_folded_surface(&folded_slash) {
        return Some(cat);
    }
    // Second view strips backslashes so POSIX escapes (`cat ~/.s\sh/config`) cannot evade markers.
    let folded_strip_bs = fold_confusables(&decoded, true);
    if folded_strip_bs != folded_slash {
        if let Some(cat) = scan_folded_surface(&folded_strip_bs) {
            return Some(cat);
        }
    }
    None
}

// ============================================================================
// Slice 2: Authoritative Server State & Fail-Closed Axum Handler Layer
// ============================================================================

/// Authoritative server-owned runtime wall readiness posture (NEVER client-supplied).
/// Defaults to `(false, false)` so `Code` + `Full` fails closed to `Ask` until verified.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeWallPosture {
    pub split_os_user_isolated: bool,
    pub h10_guard_active: bool,
}

/// Bounded, server-owned per-room `Custom` policy rule store (NEVER client-supplied).
/// Only `RoomKind::Code` and `RoomKind::Tasks` accept custom rules; missing entries always fall
/// back via [`map_missing_or_unclassified`].
#[derive(Clone, Debug, Default)]
pub struct CustomRoomPolicyStore {
    inner: Arc<Mutex<BTreeMap<RoomKind, BTreeMap<ActionClass, DecisionEffect>>>>,
}

impl CustomRoomPolicyStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_rule(
        &self,
        room: RoomKind,
        action: ActionClass,
        effect: DecisionEffect,
    ) -> Result<(), PermissionPolicyError> {
        if !matches!(room, RoomKind::Code | RoomKind::Tasks) {
            return Err(PermissionPolicyError::InvalidRoom);
        }
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| PermissionPolicyError::StatePoisoned)?;
        let total: usize = guard.values().map(BTreeMap::len).sum();
        let already_exists = guard.get(&room).is_some_and(|m| m.contains_key(&action));
        if !already_exists && total >= MAX_CUSTOM_RULES {
            return Err(PermissionPolicyError::TooManyCustomRules);
        }
        let safe_effect = match effect {
            DecisionEffect::Unknown => DecisionEffect::Deny,
            other => other,
        };
        guard.entry(room).or_default().insert(action, safe_effect);
        Ok(())
    }

    pub fn get_room_rules(
        &self,
        room: RoomKind,
    ) -> Result<BTreeMap<ActionClass, DecisionEffect>, PermissionPolicyError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| PermissionPolicyError::StatePoisoned)?;
        Ok(guard.get(&room).cloned().unwrap_or_default())
    }

    pub fn total_rule_count(&self) -> Result<usize, PermissionPolicyError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| PermissionPolicyError::StatePoisoned)?;
        Ok(guard.values().map(BTreeMap::len).sum())
    }
}

/// Session authenticator and authorization hook for [`permission_policy_router`].
pub trait PermissionPolicyAuth: Send + Sync {
    /// Extract verified identity from request headers (`401` if missing/invalid).
    fn authenticate(&self, headers: &HeaderMap) -> Result<Identity, StatusCode>;

    /// Fail-closed authorization predicate for active authenticated session users.
    fn is_authorized(&self, identity: &Identity) -> bool {
        !identity.user.disabled
    }
}

/// Authoritative shared state for [`permission_policy_router`]
/// (NOT mounted to any live server route yet).
#[derive(Clone)]
pub struct PermissionPolicyHttpState {
    pub config: PermissionPolicyConfig,
    /// Exact canonical lowercase HTTPS origin permitted on `GET` and `POST`.
    pub expected_origin: String,
    pub auth: Arc<dyn PermissionPolicyAuth>,
    /// Authoritative server-owned wall posture (NEVER client-supplied).
    pub posture: RuntimeWallPosture,
    /// Authoritative server-owned per-room Custom policy rules (NEVER client-supplied).
    pub custom_policies: CustomRoomPolicyStore,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PostureHttpResponse {
    split_os_user_isolated: bool,
    h10_guard_active: bool,
    code_full_wall_ready: bool,
    custom_rule_count: usize,
    novie_charter_unrestricted: bool,
}

#[derive(Serialize)]
struct PolicyErrorBody<'a> {
    error: &'a str,
}

fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(PERMISSION_POLICY_CACHE_CONTROL),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static(PERMISSION_POLICY_X_CONTENT_TYPE_OPTIONS),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static(PERMISSION_POLICY_X_FRAME_OPTIONS),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(PERMISSION_POLICY_CSP),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static(PERMISSION_POLICY_REFERRER_POLICY),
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
    let body_bytes = serde_json::to_vec(&PolicyErrorBody { error: code })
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
    state: &PermissionPolicyHttpState,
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
        match axum::body::to_bytes(req.into_body(), MAX_PERMISSION_POLICY_REQUEST_BYTES).await {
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

struct EvaluateHttpRequest {
    room: RoomKind,
    mode: PermissionMode,
    plan_only: bool,
    action: ActionClass,
    targets: Vec<String>,
    command: Option<String>,
}

impl<'de> Deserialize<'de> for EvaluateHttpRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &["room", "mode", "planOnly", "action", "targets", "command"];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = EvaluateHttpRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object containing only room, mode, planOnly, action, and optional targets/command")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut room: Option<RoomKind> = None;
                let mut mode: Option<PermissionMode> = None;
                let mut plan_only: Option<bool> = None;
                let mut action: Option<ActionClass> = None;
                let mut targets: Option<Vec<String>> = None;
                let mut command: Option<Option<String>> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "room" => {
                            if room.is_some() {
                                return Err(de::Error::duplicate_field("room"));
                            }
                            room = Some(map.next_value()?);
                        }
                        "mode" => {
                            if mode.is_some() {
                                return Err(de::Error::duplicate_field("mode"));
                            }
                            mode = Some(map.next_value()?);
                        }
                        "planOnly" => {
                            if plan_only.is_some() {
                                return Err(de::Error::duplicate_field("planOnly"));
                            }
                            plan_only = Some(map.next_value()?);
                        }
                        "action" => {
                            if action.is_some() {
                                return Err(de::Error::duplicate_field("action"));
                            }
                            action = Some(map.next_value()?);
                        }
                        "targets" => {
                            if targets.is_some() {
                                return Err(de::Error::duplicate_field("targets"));
                            }
                            targets = Some(map.next_value()?);
                        }
                        "command" => {
                            if command.is_some() {
                                return Err(de::Error::duplicate_field("command"));
                            }
                            command = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(EvaluateHttpRequest {
                    room: room.ok_or_else(|| de::Error::missing_field("room"))?,
                    mode: mode.ok_or_else(|| de::Error::missing_field("mode"))?,
                    plan_only: plan_only.ok_or_else(|| de::Error::missing_field("planOnly"))?,
                    action: action.ok_or_else(|| de::Error::missing_field("action"))?,
                    targets: targets.unwrap_or_default(),
                    command: command.unwrap_or(None),
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

fn map_policy_error(err: PermissionPolicyError) -> Response<Body> {
    let status = match err {
        PermissionPolicyError::Disabled => StatusCode::NOT_FOUND,
        PermissionPolicyError::TooManyTargets
        | PermissionPolicyError::TargetTooLong
        | PermissionPolicyError::TooManyCustomRules
        | PermissionPolicyError::InvalidRoom => StatusCode::UNPROCESSABLE_ENTITY,
        PermissionPolicyError::InvalidConfig | PermissionPolicyError::StatePoisoned => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    };
    error_response(status, err.code())
}

/// `GET /posture`: returns the redacted authoritative server wall posture.
/// Strictly OFF by default (`404` + security headers before touching method/auth).
pub async fn serve_get_posture(
    State(state): State<PermissionPolicyHttpState>,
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
    let custom_rule_count = match state.custom_policies.total_rule_count() {
        Ok(n) => n,
        Err(err) => return map_policy_error(err),
    };
    json_response(
        StatusCode::OK,
        &PostureHttpResponse {
            split_os_user_isolated: state.posture.split_os_user_isolated,
            h10_guard_active: state.posture.h10_guard_active,
            code_full_wall_ready: state.posture.split_os_user_isolated
                && state.posture.h10_guard_active,
            custom_rule_count,
            novie_charter_unrestricted: true,
        },
    )
}

/// `POST /evaluate`: evaluates one action against the hard wall, room boundary, plan separation,
/// mode rules, and authoritative server-owned posture and custom room policies.
/// Client-supplied `splitOsUserIsolated`, `h10GuardActive`, `customPolicy`, `customRules`, or
/// `novieCharterUnrestricted` are strictly rejected (`400`).
/// Strictly OFF by default (`404` + security headers before touching method/auth/body).
pub async fn serve_evaluate_permission(
    State(state): State<PermissionPolicyHttpState>,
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
    let parsed: EvaluateHttpRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };
    let custom_rules = match state.custom_policies.get_room_rules(parsed.room) {
        Ok(rules) => rules,
        Err(err) => return map_policy_error(err),
    };
    let ctx = PermissionContext {
        room: parsed.room,
        mode: parsed.mode,
        plan_only: parsed.plan_only,
        split_os_user_isolated: state.posture.split_os_user_isolated,
        h10_guard_active: state.posture.h10_guard_active,
        custom_rules,
    };
    let action_req = ActionRequest {
        action: parsed.action,
        targets: parsed.targets,
        command: parsed.command,
    };
    match evaluate_permission(state.config, &ctx, &action_req) {
        Ok(decision) => json_response(StatusCode::OK, &decision),
        Err(err) => map_policy_error(err),
    }
}

async fn serve_policy_not_found() -> Response<Body> {
    error_response(StatusCode::NOT_FOUND, "not_found")
}

/// Build the fail-closed permission-policy Axum [`Router`]
/// (NOT wired to any live server route yet).
pub fn permission_policy_router(state: PermissionPolicyHttpState) -> Router {
    Router::new()
        .route("/posture", any(serve_get_posture))
        .route("/evaluate", any(serve_evaluate_permission))
        .fallback(serve_policy_not_found)
        .with_state(state)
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
            ("NOTEST~1/2027.md", WallCategory::Diary),
            ("ID_RSA~1", WallCategory::SecretsAndCredentials),
            // Windows forbidden drives, URIs, WSL mounts, NT paths, and admin shares
            ("C:\\Windows\\System32", WallCategory::WindowsForbiddenDrive),
            ("d:work_file.txt", WallCategory::WindowsForbiddenDrive),
            ("file:///C:/Windows/System32", WallCategory::WindowsForbiddenDrive),
            ("/mnt/c:/data", WallCategory::WindowsForbiddenDrive),
            ("../../../mnt/c/Users/x", WallCategory::WindowsForbiddenDrive),
            ("///?/C:/Windows/System32", WallCategory::WindowsForbiddenDrive),
            ("//?/UNC/localhost/c$/Windows", WallCategory::WindowsForbiddenDrive),
            ("\\??\\C:\\Windows\\System32", WallCategory::WindowsForbiddenDrive),
            ("//localhost/c$/Windows/System32", WallCategory::WindowsForbiddenDrive),
            ("host:C:\\Windows\\System32", WallCategory::WindowsForbiddenDrive),
            ("\\\\?\\D:\\data", WallCategory::WindowsForbiddenDrive),
            ("/mnt/c/Users/x", WallCategory::WindowsForbiddenDrive),
            // POSIX backslash escapes
            ("cat ~/.s\\sh/config", WallCategory::SshAndAuth),
            ("cat /var/lib/noevia-\\diary/entry.md", WallCategory::Diary),
            ("cat .\\e\\n\\v", WallCategory::SecretsAndCredentials),
            // Extra whitespace / tabs inside space-containing markers
            ("Notes  to  check/2027.md", WallCategory::Diary),
            ("Notes\tto\tcheck/2027.md", WallCategory::Diary),
            ("OpenCloud  Drive/taxes.pdf", WallCategory::OpenCloudDrive),
            ("OpenCloud\tDrive/taxes.pdf", WallCategory::OpenCloudDrive),
            // Secret prefixes next to JSON/bracket/dot delimiters
            ("[\"ghp_abc123\"]", WallCategory::SecretsAndCredentials),
            ("foo.eyj123", WallCategory::SecretsAndCredentials),
            // Bidi / zero-width / variation selector / control / bad percent-encoding / fullwidth
            ("src/\u{202E}file.rs", WallCategory::ObfuscationOrControl),
            ("src/\u{200B}lib.rs", WallCategory::ObfuscationOrControl),
            ("src/\u{FE0F}lib.rs", WallCategory::ObfuscationOrControl),
            ("src/bad\0path", WallCategory::ObfuscationOrControl),
            ("src/%zz", WallCategory::ObfuscationOrControl),
            ("%25252525zz", WallCategory::ObfuscationOrControl),
            ("src/%25252525252e%25252525252e/x", WallCategory::ObfuscationOrControl),
            // Fullwidth confusable dot-ssh and fullwidth percent (raw, single-encoded, double-encoded)
            ("\u{FF0E}\u{FF53}\u{FF53}\u{FF48}/config", WallCategory::SshAndAuth),
            ("\u{FF05}2e\u{FF05}73\u{FF05}73\u{FF05}68/config", WallCategory::SshAndAuth),
            ("%ef%bc%852e%ef%bc%8573%ef%bc%8573%ef%bc%8568/config", WallCategory::SshAndAuth),
            ("%25ef%25bc%25852e%25ef%25bc%258573%25ef%25bc%258573%25ef%25bc%258568/config", WallCategory::SshAndAuth),
            // Exact shadow & long cloud keys (including trailing delimiters) still blocked
            ("/etc/shadow", WallCategory::SecretsAndCredentials),
            ("cat shadow", WallCategory::SecretsAndCredentials),
            ("shadow.bak", WallCategory::SecretsAndCredentials),
            ("cat shadow~", WallCategory::SecretsAndCredentials),
            ("cat shadow*", WallCategory::SecretsAndCredentials),
            ("akiaiosfodnn7example", WallCategory::SecretsAndCredentials),
            ("keys/AKIAIOSFODNN7EXAMPLE_backup.txt", WallCategory::SecretsAndCredentials),
            ("aws_akiaiosfodnn7example-old", WallCategory::SecretsAndCredentials),
            ("asia1234567890ab", WallCategory::SecretsAndCredentials),
            ("asia1234567890ab_temp", WallCategory::SecretsAndCredentials),
            ("akiaiosfodnn7example?v=1", WallCategory::SecretsAndCredentials),
            ("akiaiosfodnn7example~", WallCategory::SecretsAndCredentials),
            // Turkish İ lowercase folding + combining dot stripped
            ("\u{0130}d_rsa", WallCategory::SecretsAndCredentials),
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

        // Clean project paths (including benign `*_shadow.rs` and `asia/tokyo`) pass the wall.
        for benign in [
            "rs/bins/noevia-server/src/lib.rs",
            "rs/bins/noevia-server/src/chat_prepare_shadow.rs",
            "rs/crates/autorouter/src/autorouter_shadow.rs",
            "tz/asia/tokyo",
            "region/asia_region",
        ] {
            let ok = evaluate_permission(ON, &full_ctx, &req(ActionClass::WriteEdit, &[benign], None));
            assert_eq!(
                ok.ok().map(|d| d.effect),
                Some(DecisionEffect::Allow),
                "expected benign path {benign:?} to pass hard wall"
            );
        }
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
        for action in [
            ActionClass::NetworkEgress,
            ActionClass::ExternalSideEffect,
            ActionClass::DestructiveAction,
        ] {
            assert_eq!(
                evaluate_permission(ON, &ready, &req(action, &["src/a.rs"], None))
                    .ok()
                    .map(|d| d.effect),
                Some(DecisionEffect::Ask),
                "expected Ask in walled Code Full for {action:?}"
            );
        }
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

        // Custom rule cannot loosen AdminPrivilege, DestructiveAction, ExternalSideEffect,
        // Code NetworkEgress, or Tasks ExecuteCommand/NetworkEgress ceilings.
        let mut custom = base_ctx(RoomKind::Code, PermissionMode::Custom);
        custom.split_os_user_isolated = true;
        custom.h10_guard_active = true;
        custom.custom_rules.insert(ActionClass::AdminPrivilege, DecisionEffect::Allow);
        custom.custom_rules.insert(ActionClass::DestructiveAction, DecisionEffect::Allow);
        custom.custom_rules.insert(ActionClass::ExternalSideEffect, DecisionEffect::Allow);
        custom.custom_rules.insert(ActionClass::NetworkEgress, DecisionEffect::Allow);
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
        assert_eq!(
            evaluate_permission(ON, &custom, &req(ActionClass::NetworkEgress, &["x"], None))
                .ok()
                .map(|d| d.effect),
            Some(DecisionEffect::Ask)
        );

        let mut tasks_custom = base_ctx(RoomKind::Tasks, PermissionMode::Custom);
        tasks_custom.split_os_user_isolated = true;
        tasks_custom.h10_guard_active = true;
        tasks_custom.custom_rules.insert(ActionClass::ExecuteCommand, DecisionEffect::Allow);
        tasks_custom.custom_rules.insert(ActionClass::NetworkEgress, DecisionEffect::Allow);
        for action in [ActionClass::ExecuteCommand, ActionClass::NetworkEgress] {
            assert_eq!(
                evaluate_permission(ON, &tasks_custom, &req(action, &["x"], None))
                    .ok()
                    .map(|d| d.effect),
                Some(DecisionEffect::Ask),
                "expected Tasks Custom ceiling Ask for {action:?}"
            );
        }

        // Command length bound fails closed.
        let long_cmd = "x".repeat(MAX_TARGET_LEN + 1);
        assert_eq!(
            evaluate_permission(ON, &ctx, &req(ActionClass::ReadInspect, &[], Some(&long_cmd))),
            Err(PermissionPolicyError::TargetTooLong)
        );
    }
}
