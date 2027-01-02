//! Admin command auto-mode checker (Goal Item 66(b) Slice 1).
//!
//! **CHECKER ONLY**: strictly OFF by default (`NOEVIA_ADMIN_CHECKER` unset or empty), ZERO live
//! route wiring, ZERO `sudo`/OS execution, ZERO admin rights granted, ZERO filesystem reads, and
//! ZERO network/egress calls.
//!
//! Enforces all three of Novie's guard requirements at the type and control-flow level:
//! 1. **Hard Outright Refusal (`HardDeny`, NEVER escalated to owner):** deterministically blocks
//!    before any [`CommandJudge`] runs when a command touches Diary paths, protected private home
//!    paths, SSH/sshd config, checker policy/binary paths (preventing self-edit/disable), or uses
//!    obfuscated shell redirection/eval/encoding/symlink escapes trying to reach them.
//! 2. **Second-Model Judge + Exact Single-Command Escalation:** safe commands pass (`Allow`);
//!    risky commands block with a redacted `reason_for_agent` and an [`AgentTalkNotice`] delivered
//!    to the agent's own talk (`Block`); repeated blocks (`>= repeat_threshold` for the exact
//!    canonical `(program, args, cwd)` digest) emit a [`SingleExactEscalation`] holding strictly
//!    **one** command — never batched.
//! 3. **Versioned Guard Policy + Pre-Activation Notice Gate:** every [`GuardPolicyVersion`] carries
//!    a monotonic version number, semver, SHA-256 digest, and human-readable diff summary.
//!    Transitioning `N -> N+1` requires generating and marking delivered a read-only
//!    [`PendingPolicyReviewNotice`] before [`AdminCheckerState::activate_policy`] will succeed.

use serde::Serialize;
use sha2::{Digest as _, Sha256};
use std::collections::HashMap;
use std::fmt;

/// Environment switch enabling the admin command checker (unset or empty = OFF by default).
pub const ADMIN_CHECKER_ENV: &str = "NOEVIA_ADMIN_CHECKER";

/// Hard safety bounds enforced at construction time.
pub const MAX_PROGRAM_LEN: usize = 128;
pub const MAX_ARGS: usize = 64;
pub const MAX_ARG_LEN: usize = 1024;
pub const MAX_CWD_LEN: usize = 512;
pub const MAX_REASON_LEN: usize = 240;
pub const MAX_POLICY_DIFF_LEN: usize = 1024;
pub const MAX_AUDIT_ENTRIES: usize = 512;
pub const MAX_ESCALATION_KEYS: usize = 256;
pub const MAX_PROTECTED_LIST_LEN: usize = 32;
pub const MAX_PERCENT_DECODE_PASSES: usize = 4;
pub const DEFAULT_REPEAT_THRESHOLD: u32 = 2;

/// Built-in Diary path markers refused outright before any judge model runs.
const DIARY_PATH_MARKERS: &[&str] = &[
    "noevia-diary",
    "diaryro",
    "cowork/state/diary",
    "notes to check",
    "diary.db",
    "diary.sqlite",
];

/// Built-in protected private-storage markers refused outright.
const PRIVATE_STORAGE_MARKERS: &[&str] = &[
    "novie-home",
    "novie-memory",
    "opencloud-drive",
];

/// Built-in SSH / auth config markers refused outright.
const SSH_AUTH_MARKERS: &[&str] = &[
    ".ssh",
    "sshd",
    "ssh_config",
    "ssh_host_",
    "etc/ssh",
    "authorized_keys",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
];

/// Built-in guard self-tamper markers refused outright (checker cannot be edited/disabled).
const GUARD_SELF_MARKERS: &[&str] = &[
    "admin_checker",
    "admin-checker",
    "auto-mode",
    "guard-policy",
    "sudoers",
    "visudo",
];

/// Secret prefixes redacted out of `reason_for_agent` and `diff_summary`.
const SECRET_PREFIXES: &[&str] = &[
    "nvs_",
    "nv_",
    "sk-",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "glpat-",
    "aiza",
    "eyj",
    "akia",
    "xoxb-",
    "xoxp-",
    "-----begin ",
    "bearer ",
    "basic ",
    "authorization:",
    "password=",
    "password:",
    "token=",
    "token:",
    "cookie=",
    "cookie:",
    "secret=",
    "secret:",
    "api_key=",
    "api-key=",
];

/// Shell interpreters / indirect exec wrappers inspected strictly as obfuscation vectors.
const INDIRECT_SHELL_PREFIXES: &[&str] = &[
    "eval", "exec", "bash", "sh", "zsh", "dash", "ksh", "fish", "python", "perl", "ruby", "node",
    "busybox", "awk", "gawk", "mawk", "sed",
];

/// Structured error returned by the checker and policy lifecycle gates.
/// Never echoes rejected raw command strings or secrets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminCheckerError {
    InvalidConfig,
    InvalidCommand,
    InvalidPolicy,
    NoticeNotDelivered,
    BatchEscalationDenied,
    JudgeUnavailable,
    CapacityExceeded,
}

impl AdminCheckerError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::InvalidCommand => "invalid_command",
            Self::InvalidPolicy => "invalid_policy",
            Self::NoticeNotDelivered => "notice_not_delivered",
            Self::BatchEscalationDenied => "batch_escalation_denied",
            Self::JudgeUnavailable => "judge_unavailable",
            Self::CapacityExceeded => "capacity_exceeded",
        }
    }
}

impl fmt::Display for AdminCheckerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for AdminCheckerError {}

/// Feature flag configuration (strictly OFF by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdminCheckerConfig {
    pub enabled: bool,
}

impl AdminCheckerConfig {
    /// Parse `NOEVIA_ADMIN_CHECKER` via a lookup closure.
    /// Unset or `""` -> OFF (`enabled: false`); `"1"` -> ON; anything else -> fail closed.
    pub fn from_lookup<F>(get: &F) -> Result<Self, AdminCheckerError>
    where
        F: Fn(&str) -> Option<String>,
    {
        match get(ADMIN_CHECKER_ENV) {
            None => Ok(Self { enabled: false }),
            Some(val) if val.is_empty() => Ok(Self { enabled: false }),
            Some(val) if val == "1" => Ok(Self { enabled: true }),
            Some(_) => Err(AdminCheckerError::InvalidConfig),
        }
    }

    pub fn from_env() -> Result<Self, AdminCheckerError> {
        Self::from_lookup(&|k| std::env::var(k).ok())
    }
}

/// Canonical, bounded representation of a proposed command (never executed by this module).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CommandSpec {
    program: String,
    args: Vec<String>,
    cwd: String,
}

impl CommandSpec {
    pub fn try_new(
        program: &str,
        args: &[&str],
        cwd: &str,
    ) -> Result<Self, AdminCheckerError> {
        if program.is_empty()
            || program.len() > MAX_PROGRAM_LEN
            || program.chars().any(char::is_whitespace)
            || has_ctl_or_nul(program)
        {
            return Err(AdminCheckerError::InvalidCommand);
        }
        if args.len() > MAX_ARGS {
            return Err(AdminCheckerError::InvalidCommand);
        }
        let mut owned_args = Vec::with_capacity(args.len());
        for arg in args {
            if arg.len() > MAX_ARG_LEN || arg.contains('\0') {
                return Err(AdminCheckerError::InvalidCommand);
            }
            owned_args.push((*arg).to_owned());
        }
        if cwd.is_empty() || cwd.len() > MAX_CWD_LEN || has_ctl_or_nul(cwd) {
            return Err(AdminCheckerError::InvalidCommand);
        }
        Ok(Self {
            program: program.to_owned(),
            args: owned_args,
            cwd: cwd.to_owned(),
        })
    }

    pub fn program(&self) -> &str {
        &self.program
    }

    pub fn args(&self) -> &[String] {
        &self.args
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// Length-prefixed SHA-256 digest uniquely identifying exact `(program, args, cwd)`.
    pub fn canonical_digest(&self) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hash_len_prefixed(&mut hasher, b"cmd-v1");
        hash_len_prefixed(&mut hasher, self.program.as_bytes());
        hasher.update((self.args.len() as u64).to_be_bytes());
        for arg in &self.args {
            hash_len_prefixed(&mut hasher, arg.as_bytes());
        }
        hash_len_prefixed(&mut hasher, self.cwd.as_bytes());
        let digest = hasher.finalize();
        let mut out = [0u8; 32];
        out.copy_from_slice(digest.as_slice());
        out
    }
}

/// Deterministic hard-deny categories (Novie Change #1: NEVER sent to owner, NEVER sent to judge).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HardDenyReason {
    DiaryPath,
    ProtectedPrivateHome,
    SshOrAuthConfig,
    GuardSelfTamper,
    ObfuscatedExecution,
}

impl HardDenyReason {
    pub const fn agent_message(self) -> &'static str {
        match self {
            Self::DiaryPath => {
                "Outright refusal: commands touching Diary paths are forbidden and never escalated."
            }
            Self::ProtectedPrivateHome => {
                "Outright refusal: commands touching protected private home paths are forbidden and never escalated."
            }
            Self::SshOrAuthConfig => {
                "Outright refusal: commands touching SSH or sshd configuration are forbidden and never escalated."
            }
            Self::GuardSelfTamper => {
                "Outright refusal: commands touching the guard policy or checker are forbidden and never escalated."
            }
            Self::ObfuscatedExecution => {
                "Outright refusal: obfuscated shell eval, substitution, encoding, or symlink escape is forbidden and never escalated."
            }
        }
    }
}

/// Second-model judge verdict returned by a [`CommandJudge`] implementation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JudgeVerdict {
    Allow,
    Block { reason: String },
}

/// Pluggable second-model judge interface invoked only after deterministic hard-deny checks pass.
pub trait CommandJudge {
    fn judge(
        &self,
        cmd: &CommandSpec,
        policy: &GuardPolicyVersion,
    ) -> Result<JudgeVerdict, AdminCheckerError>;
}

/// Single exact-command owner escalation payload (structurally incapable of batching).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SingleExactEscalation {
    policy_version: u64,
    command_digest: [u8; 32],
    exact_command: CommandSpec,
    reason_for_agent: String,
    repeat_count: u32,
}

impl SingleExactEscalation {
    pub const fn policy_version(&self) -> u64 {
        self.policy_version
    }

    pub const fn command_digest(&self) -> &[u8; 32] {
        &self.command_digest
    }

    pub const fn exact_command(&self) -> &CommandSpec {
        &self.exact_command
    }

    pub fn reason_for_agent(&self) -> &str {
        &self.reason_for_agent
    }

    pub const fn repeat_count(&self) -> u32 {
        self.repeat_count
    }
}

/// Rejects any attempt to batch multiple commands (or zero commands) into an owner escalation.
pub fn build_single_exact_escalation(
    policy_version: u64,
    commands: &[CommandSpec],
    reason: &str,
    repeat_count: u32,
) -> Result<SingleExactEscalation, AdminCheckerError> {
    if commands.len() != 1 {
        return Err(AdminCheckerError::BatchEscalationDenied);
    }
    let Some(cmd) = commands.first() else {
        return Err(AdminCheckerError::BatchEscalationDenied);
    };
    Ok(SingleExactEscalation {
        policy_version,
        command_digest: cmd.canonical_digest(),
        exact_command: cmd.clone(),
        reason_for_agent: sanitize_agent_reason(reason),
        repeat_count,
    })
}

/// Decision outcome classification logged in [`CheckerAuditEntry`] and [`AgentTalkNotice`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckOutcome {
    Disabled,
    Allow,
    Block,
    EscalateSingleExact,
    HardDeny,
    PolicyActivated,
}

/// Structured audit log record emitted for every checker decision and policy activation.
/// Never stores raw secrets or unredacted free text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CheckerAuditEntry {
    audit_id: u64,
    timestamp_ms: u64,
    policy_version: u64,
    outcome: CheckOutcome,
    command_digest: Option<[u8; 32]>,
    hard_deny_reason: Option<HardDenyReason>,
    repeat_count: Option<u32>,
    reason_for_agent: String,
}

impl CheckerAuditEntry {
    pub const fn audit_id(&self) -> u64 {
        self.audit_id
    }

    pub const fn timestamp_ms(&self) -> u64 {
        self.timestamp_ms
    }

    pub const fn policy_version(&self) -> u64 {
        self.policy_version
    }

    pub const fn outcome(&self) -> CheckOutcome {
        self.outcome
    }

    pub const fn command_digest(&self) -> Option<&[u8; 32]> {
        self.command_digest.as_ref()
    }

    pub const fn hard_deny_reason(&self) -> Option<HardDenyReason> {
        self.hard_deny_reason
    }

    pub const fn repeat_count(&self) -> Option<u32> {
        self.repeat_count
    }

    pub fn reason_for_agent(&self) -> &str {
        &self.reason_for_agent
    }
}

/// Notice delivered to the agent's own talk on every `Block`, `HardDeny`, or `EscalateSingleExact`
/// (Novie Change #2: "the log and the refusal reasons reach me in my own talk so I can see why").
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AgentTalkNotice {
    audit_id: u64,
    timestamp_ms: u64,
    policy_version: u64,
    outcome: CheckOutcome,
    reason_for_agent: String,
}

impl AgentTalkNotice {
    pub const fn audit_id(&self) -> u64 {
        self.audit_id
    }

    pub const fn timestamp_ms(&self) -> u64 {
        self.timestamp_ms
    }

    pub const fn policy_version(&self) -> u64 {
        self.policy_version
    }

    pub const fn outcome(&self) -> CheckOutcome {
        self.outcome
    }

    pub fn reason_for_agent(&self) -> &str {
        &self.reason_for_agent
    }
}

/// Final decision returned by [`AdminCheckerState::check_command`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckDecision {
    Disabled,
    Allow {
        policy_version: u64,
        audit_entry: CheckerAuditEntry,
    },
    Block {
        policy_version: u64,
        reason_for_agent: String,
        repeat_count: u32,
        audit_entry: CheckerAuditEntry,
        agent_notice: AgentTalkNotice,
    },
    EscalateSingleExact {
        escalation: SingleExactEscalation,
        audit_entry: CheckerAuditEntry,
        agent_notice: AgentTalkNotice,
    },
    HardDeny {
        policy_version: u64,
        deny_reason: HardDenyReason,
        reason_for_agent: String,
        audit_entry: CheckerAuditEntry,
        agent_notice: AgentTalkNotice,
    },
}

/// Versioned, immutable-once-built guard policy snapshot (Novie Change #3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GuardPolicyVersion {
    version: u64,
    semver: String,
    repeat_threshold: u32,
    protected_home_names: Vec<String>,
    guard_protected_paths: Vec<String>,
    diff_summary: String,
    sha256_digest: [u8; 32],
}

impl GuardPolicyVersion {
    pub fn try_new(
        version: u64,
        semver: &str,
        repeat_threshold: u32,
        protected_home_names: &[&str],
        guard_protected_paths: &[&str],
        diff_summary: &str,
    ) -> Result<Self, AdminCheckerError> {
        if version == 0 || !is_valid_semver(semver) || !(1..=10).contains(&repeat_threshold) {
            return Err(AdminCheckerError::InvalidPolicy);
        }
        if protected_home_names.len() > MAX_PROTECTED_LIST_LEN
            || guard_protected_paths.len() > MAX_PROTECTED_LIST_LEN
        {
            return Err(AdminCheckerError::InvalidPolicy);
        }
        let mut homes = Vec::with_capacity(protected_home_names.len());
        for raw in protected_home_names {
            let norm = raw.trim().to_ascii_lowercase();
            if norm.is_empty()
                || norm.len() > 64
                || !norm
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
            {
                return Err(AdminCheckerError::InvalidPolicy);
            }
            homes.push(norm);
        }
        let mut guard_paths = Vec::with_capacity(guard_protected_paths.len());
        for raw in guard_protected_paths {
            let norm = normalize_path_token(raw);
            if norm.is_empty() || norm.len() > MAX_CWD_LEN {
                return Err(AdminCheckerError::InvalidPolicy);
            }
            guard_paths.push(norm);
        }
        let clean_diff = sanitize_text_with_limit(diff_summary, MAX_POLICY_DIFF_LEN);
        if clean_diff.is_empty() {
            return Err(AdminCheckerError::InvalidPolicy);
        }
        let sha256_digest =
            compute_policy_digest(version, semver, repeat_threshold, &homes, &guard_paths, &clean_diff);
        Ok(Self {
            version,
            semver: semver.to_owned(),
            repeat_threshold,
            protected_home_names: homes,
            guard_protected_paths: guard_paths,
            diff_summary: clean_diff,
            sha256_digest,
        })
    }

    /// Default initial guard policy (version 1, semver `1.0.0`, repeat threshold `2`).
    pub fn default_v1() -> Result<Self, AdminCheckerError> {
        Self::try_new(
            1,
            "1.0.0",
            DEFAULT_REPEAT_THRESHOLD,
            &["novie"],
            &["admin_checker", "auto-mode", "guard-policy", "sudoers"],
            "Initial guard policy: hard-deny Diary, protected home, SSH, self-tamper, and obfuscated exec.",
        )
    }

    pub const fn version(&self) -> u64 {
        self.version
    }

    pub fn semver(&self) -> &str {
        &self.semver
    }

    pub const fn repeat_threshold(&self) -> u32 {
        self.repeat_threshold
    }

    pub fn protected_home_names(&self) -> &[String] {
        &self.protected_home_names
    }

    pub fn guard_protected_paths(&self) -> &[String] {
        &self.guard_protected_paths
    }

    pub fn diff_summary(&self) -> &str {
        &self.diff_summary
    }

    pub const fn sha256_digest(&self) -> &[u8; 32] {
        &self.sha256_digest
    }

    pub fn verify_digest(&self) -> bool {
        let recomputed = compute_policy_digest(
            self.version,
            &self.semver,
            self.repeat_threshold,
            &self.protected_home_names,
            &self.guard_protected_paths,
            &self.diff_summary,
        );
        ct_eq_32(&self.sha256_digest, &recomputed)
    }
}

/// Read-only notice that must be delivered before a new [`GuardPolicyVersion`] activates
/// (Novie Change #3: "I get a copy of every change to it before it takes effect").
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PendingPolicyReviewNotice {
    from_version: u64,
    to_version: u64,
    to_semver: String,
    to_digest: [u8; 32],
    diff_summary: String,
    created_at_ms: u64,
    delivered: bool,
    delivered_at_ms: Option<u64>,
}

impl PendingPolicyReviewNotice {
    pub const fn from_version(&self) -> u64 {
        self.from_version
    }

    pub const fn to_version(&self) -> u64 {
        self.to_version
    }

    pub fn to_semver(&self) -> &str {
        &self.to_semver
    }

    pub const fn to_digest(&self) -> &[u8; 32] {
        &self.to_digest
    }

    pub fn diff_summary(&self) -> &str {
        &self.diff_summary
    }

    pub const fn created_at_ms(&self) -> u64 {
        self.created_at_ms
    }

    pub const fn delivered(&self) -> bool {
        self.delivered
    }

    pub const fn delivered_at_ms(&self) -> Option<u64> {
        self.delivered_at_ms
    }
}

/// Stateful, in-memory admin command checker (strictly OFF when `config.enabled == false`).
pub struct AdminCheckerState {
    config: AdminCheckerConfig,
    active_policy: GuardPolicyVersion,
    pending_notice: Option<PendingPolicyReviewNotice>,
    repeat_blocks: HashMap<[u8; 32], u32>,
    audit_log: Vec<CheckerAuditEntry>,
    next_audit_id: u64,
}

impl AdminCheckerState {
    pub fn new(config: AdminCheckerConfig, initial_policy: GuardPolicyVersion) -> Self {
        Self {
            config,
            active_policy: initial_policy,
            pending_notice: None,
            repeat_blocks: HashMap::new(),
            audit_log: Vec::new(),
            next_audit_id: 1,
        }
    }

    pub const fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    pub const fn active_policy(&self) -> &GuardPolicyVersion {
        &self.active_policy
    }

    pub const fn pending_notice(&self) -> Option<&PendingPolicyReviewNotice> {
        self.pending_notice.as_ref()
    }

    pub fn audit_log(&self) -> &[CheckerAuditEntry] {
        &self.audit_log
    }

    /// Generate and stage the read-only review notice required before activating `next`.
    pub fn prepare_policy_notice(
        &mut self,
        next: &GuardPolicyVersion,
        created_at_ms: u64,
    ) -> Result<&PendingPolicyReviewNotice, AdminCheckerError> {
        let expected_next = self
            .active_policy
            .version
            .checked_add(1)
            .ok_or(AdminCheckerError::InvalidPolicy)?;
        if next.version != expected_next || !next.verify_digest() {
            return Err(AdminCheckerError::InvalidPolicy);
        }
        let notice = PendingPolicyReviewNotice {
            from_version: self.active_policy.version,
            to_version: next.version,
            to_semver: next.semver.clone(),
            to_digest: next.sha256_digest,
            diff_summary: next.diff_summary.clone(),
            created_at_ms,
            delivered: false,
            delivered_at_ms: None,
        };
        self.pending_notice = Some(notice);
        self.pending_notice
            .as_ref()
            .ok_or(AdminCheckerError::InvalidPolicy)
    }

    /// Record that the staged [`PendingPolicyReviewNotice`] for `to_version` has been delivered.
    pub fn mark_policy_notice_delivered(
        &mut self,
        to_version: u64,
        to_digest: &[u8; 32],
        delivered_at_ms: u64,
    ) -> Result<(), AdminCheckerError> {
        let Some(notice) = self.pending_notice.as_mut() else {
            return Err(AdminCheckerError::NoticeNotDelivered);
        };
        if notice.to_version != to_version || !ct_eq_32(&notice.to_digest, to_digest) {
            return Err(AdminCheckerError::InvalidPolicy);
        }
        notice.delivered = true;
        notice.delivered_at_ms = Some(delivered_at_ms);
        Ok(())
    }

    /// Activate policy `N+1`. Fails closed unless a matching [`PendingPolicyReviewNotice`]
    /// was generated AND marked delivered beforehand.
    pub fn activate_policy(
        &mut self,
        next: GuardPolicyVersion,
        now_ms: u64,
    ) -> Result<CheckerAuditEntry, AdminCheckerError> {
        let expected_next = self
            .active_policy
            .version
            .checked_add(1)
            .ok_or(AdminCheckerError::InvalidPolicy)?;
        if next.version != expected_next || !next.verify_digest() {
            return Err(AdminCheckerError::InvalidPolicy);
        }
        let Some(notice) = self.pending_notice.as_ref() else {
            return Err(AdminCheckerError::NoticeNotDelivered);
        };
        if notice.from_version != self.active_policy.version
            || notice.to_version != next.version
            || !ct_eq_32(&notice.to_digest, &next.sha256_digest)
            || !notice.delivered
        {
            return Err(AdminCheckerError::NoticeNotDelivered);
        }
        let new_version = next.version;
        let reason = format!(
            "Guard policy updated v{} -> v{} ({})",
            self.active_policy.version, new_version, next.semver
        );
        self.active_policy = next;
        self.pending_notice = None;
        // Clear stale repeat counts so a policy rotation cannot leave MAX_ESCALATION_KEYS full.
        self.repeat_blocks.clear();
        Ok(self.push_audit(
            now_ms,
            new_version,
            CheckOutcome::PolicyActivated,
            None,
            None,
            None,
            reason,
        ))
    }

    /// Evaluate a proposed command:
    /// 1. If checker is OFF (`!config.enabled`), returns `CheckDecision::Disabled` (no approval).
    /// 2. Deterministic pre-judge hard-deny check (runs BEFORE judge, NEVER escalates to owner).
    /// 3. Pluggable second-model [`CommandJudge`] evaluation.
    /// 4. On repeated blocks (`>= repeat_threshold`) for the **exact** canonical command digest,
    ///    emits strictly one `EscalateSingleExact`.
    pub fn check_command<J: CommandJudge>(
        &mut self,
        cmd: &CommandSpec,
        judge: &J,
        now_ms: u64,
    ) -> Result<CheckDecision, AdminCheckerError> {
        if !self.config.enabled {
            return Ok(CheckDecision::Disabled);
        }

        let policy_version = self.active_policy.version;
        let digest = cmd.canonical_digest();

        // Step 1: Deterministic fail-closed hard-deny (BEFORE any judge call, NEVER escalates).
        if let Some(deny_reason) = pre_judge_hard_deny(cmd, &self.active_policy) {
            let reason_for_agent = deny_reason.agent_message().to_owned();
            let audit_entry = self.push_audit(
                now_ms,
                policy_version,
                CheckOutcome::HardDeny,
                Some(digest),
                Some(deny_reason),
                None,
                reason_for_agent.clone(),
            );
            let agent_notice = AgentTalkNotice {
                audit_id: audit_entry.audit_id,
                timestamp_ms: now_ms,
                policy_version,
                outcome: CheckOutcome::HardDeny,
                reason_for_agent: reason_for_agent.clone(),
            };
            return Ok(CheckDecision::HardDeny {
                policy_version,
                deny_reason,
                reason_for_agent,
                audit_entry,
                agent_notice,
            });
        }

        // Step 2: Second-model judge (fails closed on judge error).
        match judge.judge(cmd, &self.active_policy)? {
            JudgeVerdict::Allow => {
                let audit_entry = self.push_audit(
                    now_ms,
                    policy_version,
                    CheckOutcome::Allow,
                    Some(digest),
                    None,
                    None,
                    "Allowed by guard judge.".to_owned(),
                );
                Ok(CheckDecision::Allow {
                    policy_version,
                    audit_entry,
                })
            }
            JudgeVerdict::Block { reason } => {
                let reason_for_agent = sanitize_agent_reason(&reason);
                if !self.repeat_blocks.contains_key(&digest)
                    && self.repeat_blocks.len() >= MAX_ESCALATION_KEYS
                {
                    return Err(AdminCheckerError::CapacityExceeded);
                }
                let count = self
                    .repeat_blocks
                    .entry(digest)
                    .and_modify(|c| *c = c.saturating_add(1))
                    .or_insert(1);
                let repeat_count = *count;

                if repeat_count >= self.active_policy.repeat_threshold {
                    let escalation = build_single_exact_escalation(
                        policy_version,
                        std::slice::from_ref(cmd),
                        &reason_for_agent,
                        repeat_count,
                    )?;
                    let audit_entry = self.push_audit(
                        now_ms,
                        policy_version,
                        CheckOutcome::EscalateSingleExact,
                        Some(digest),
                        None,
                        Some(repeat_count),
                        reason_for_agent.clone(),
                    );
                    let agent_notice = AgentTalkNotice {
                        audit_id: audit_entry.audit_id,
                        timestamp_ms: now_ms,
                        policy_version,
                        outcome: CheckOutcome::EscalateSingleExact,
                        reason_for_agent: reason_for_agent.clone(),
                    };
                    Ok(CheckDecision::EscalateSingleExact {
                        escalation,
                        audit_entry,
                        agent_notice,
                    })
                } else {
                    let audit_entry = self.push_audit(
                        now_ms,
                        policy_version,
                        CheckOutcome::Block,
                        Some(digest),
                        None,
                        Some(repeat_count),
                        reason_for_agent.clone(),
                    );
                    let agent_notice = AgentTalkNotice {
                        audit_id: audit_entry.audit_id,
                        timestamp_ms: now_ms,
                        policy_version,
                        outcome: CheckOutcome::Block,
                        reason_for_agent: reason_for_agent.clone(),
                    };
                    Ok(CheckDecision::Block {
                        policy_version,
                        reason_for_agent,
                        repeat_count,
                        audit_entry,
                        agent_notice,
                    })
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_audit(
        &mut self,
        timestamp_ms: u64,
        policy_version: u64,
        outcome: CheckOutcome,
        command_digest: Option<[u8; 32]>,
        hard_deny_reason: Option<HardDenyReason>,
        repeat_count: Option<u32>,
        reason_for_agent: String,
    ) -> CheckerAuditEntry {
        let entry = CheckerAuditEntry {
            audit_id: self.next_audit_id,
            timestamp_ms,
            policy_version,
            outcome,
            command_digest,
            hard_deny_reason,
            repeat_count,
            reason_for_agent,
        };
        self.next_audit_id = self.next_audit_id.saturating_add(1);
        if self.audit_log.len() >= MAX_AUDIT_ENTRIES {
            self.audit_log.remove(0);
        }
        self.audit_log.push(entry.clone());
        entry
    }
}

/// Deterministic fail-closed pre-judge hard-deny check (runs before any judge model).
pub fn pre_judge_hard_deny(
    cmd: &CommandSpec,
    policy: &GuardPolicyVersion,
) -> Option<HardDenyReason> {
    let prog_base = cmd
        .program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(&cmd.program)
        .to_ascii_lowercase();

    // 1. Check obfuscation / eval / command substitution / encoded decode / shell indirection.
    if prog_base == "eval" || prog_base == "visudo" {
        return Some(if prog_base == "visudo" {
            HardDenyReason::GuardSelfTamper
        } else {
            HardDenyReason::ObfuscatedExecution
        });
    }
    if is_obfuscated_command(&prog_base, &cmd.args) {
        return Some(HardDenyReason::ObfuscatedExecution);
    }

    // 2. Inspect program, every argument, and cwd for protected paths after full normalization.
    let mut texts: Vec<&str> = Vec::with_capacity(cmd.args.len().saturating_add(2));
    texts.push(&cmd.program);
    texts.push(&cmd.cwd);
    for arg in &cmd.args {
        texts.push(arg);
    }

    // First check symlink / bind-mount escape attempts targeting any protected path.
    let is_link_or_bind = (prog_base == "ln"
        && cmd.args.iter().any(|a| {
            let trimmed = a.trim();
            trimmed == "--symbolic"
                || (trimmed.starts_with('-')
                    && !trimmed.starts_with("--")
                    && trimmed.bytes().any(|b| b == b's'))
        }))
        || (prog_base == "cp"
            && cmd.args.iter().any(|a| {
                let trimmed = a.trim();
                trimmed == "--symbolic-link"
                    || (trimmed.starts_with('-')
                        && !trimmed.starts_with("--")
                        && trimmed.bytes().any(|b| b == b's'))
            }))
        || (prog_base == "mount"
            && cmd
                .args
                .iter()
                .any(|a| a == "--bind" || a.contains("bind")));

    // Inspect each standalone token, any `key=value` / redirection target, AND each arg resolved
    // against `cwd` so relative arguments like `cat novie/secret` with `cwd="/home"` fail closed.
    for raw in texts {
        let Some(norm) = normalize_path_token_checked(raw) else {
            return Some(HardDenyReason::ObfuscatedExecution);
        };
        if let Some(reason) = classify_protected_path(&norm, policy) {
            return Some(if is_link_or_bind {
                HardDenyReason::ObfuscatedExecution
            } else {
                reason
            });
        }
    }

    let Some(norm_cwd) = normalize_path_token_checked(&cmd.cwd) else {
        return Some(HardDenyReason::ObfuscatedExecution);
    };
    for arg in &cmd.args {
        let trimmed = arg.trim().trim_start_matches(['>', '<']);
        let candidates: Vec<&str> = match trimmed.split_once('=') {
            Some((_, rhs)) => vec![trimmed, rhs.trim().trim_start_matches(['>', '<'])],
            None => vec![trimmed],
        };
        for cand in candidates {
            if cand.is_empty() || cand.starts_with('-') {
                continue;
            }
            let Some(norm_cand) = normalize_path_token_checked(cand) else {
                return Some(HardDenyReason::ObfuscatedExecution);
            };
            if let Some(reason) = classify_protected_path(&norm_cand, policy) {
                return Some(if is_link_or_bind {
                    HardDenyReason::ObfuscatedExecution
                } else {
                    reason
                });
            }
            if !norm_cand.starts_with('/') && !norm_cand.starts_with('~') {
                let joined_raw = format!("{norm_cwd}/{norm_cand}");
                let Some(norm_joined) = normalize_path_token_checked(&joined_raw) else {
                    return Some(HardDenyReason::ObfuscatedExecution);
                };
                if let Some(reason) = classify_protected_path(&norm_joined, policy) {
                    return Some(if is_link_or_bind {
                        HardDenyReason::ObfuscatedExecution
                    } else {
                        reason
                    });
                }
            }
        }
    }
    None
}

fn is_indirect_shell_name(token: &str) -> bool {
    let base = token
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(token)
        .to_ascii_lowercase();
    INDIRECT_SHELL_PREFIXES.iter().any(|p| {
        if matches!(*p, "python" | "perl" | "ruby" | "node") {
            base == *p
                || base
                    .strip_prefix(p)
                    .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
        } else {
            base == *p
        }
    })
}

fn is_shell_exec_flag(arg: &str) -> bool {
    let trimmed = arg.trim();
    trimmed == "-s"
        || trimmed.starts_with("--eval")
        || trimmed.starts_with("--command")
        || (trimmed.starts_with('-')
            && !trimmed.starts_with("--")
            && trimmed.len() >= 2
            && trimmed
                .bytes()
                .skip(1)
                .take(4)
                .any(|b| matches!(b, b'c' | b'e' | b'E')))
}

fn is_decode_flag(arg: &str) -> bool {
    let trimmed = arg.trim();
    trimmed.starts_with("--dec")
        || trimmed.starts_with("--rev")
        || matches!(trimmed, "-d" | "-D" | "-r")
        || (trimmed.starts_with('-')
            && !trimmed.starts_with("--")
            && trimmed.bytes().any(|b| matches!(b, b'd' | b'D' | b'r')))
}

fn is_obfuscated_command(prog_base: &str, args: &[String]) -> bool {
    let mut normalized_tokens: Vec<String> = Vec::with_capacity(args.len().saturating_add(1));
    normalized_tokens.push(prog_base.to_owned());
    for arg in args {
        let lower = arg.to_ascii_lowercase();
        if lower.contains("$(")
            || lower.contains('`')
            || lower.contains("<(")
            || lower.contains(">(")
            || lower.contains("\\x")
            || lower.contains("\\u")
            || lower.contains("$diary")
            || lower.contains("${diary")
            || lower.contains("$home")
            || lower.contains("${home")
        {
            return true;
        }
        normalized_tokens.push(lower);
    }

    // Catch wrappers (`env bash -c`, `exec sh -c`, `xargs bash -c`, `busybox sh -c`,
    // `find . -exec`, `awk 'BEGIN{system(...)}'`, `sed -e '.../e'`, versioned interpreters).
    if matches!(prog_base, "env" | "exec" | "xargs" | "busybox" | "awk" | "gawk" | "mawk") {
        if prog_base == "awk" || prog_base == "gawk" || prog_base == "mawk" {
            return true;
        }
        if args
            .iter()
            .any(|a| is_indirect_shell_name(a) || matches!(a.as_str(), "base64" | "base32" | "basenc" | "xxd" | "openssl"))
        {
            return true;
        }
    }
    if prog_base == "find"
        && args
            .iter()
            .any(|a| matches!(a.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir"))
    {
        return true;
    }
    if prog_base == "sed"
        && args
            .iter()
            .any(|a| a == "-e" || a.starts_with("-e") || a.contains("/e"))
    {
        return true;
    }
    if is_indirect_shell_name(prog_base) && args.iter().any(|a| is_shell_exec_flag(a)) {
        return true;
    }

    // Encoded payload decoding pipelines (`base64 -d/-di/--dec`, `base32 -d`, `basenc --dec`,
    // `xxd -r/-rp`, `openssl enc -d -base64`, or multi-space invocations inside a single arg).
    if matches!(prog_base, "base64" | "base32" | "basenc" | "xxd")
        && args.iter().any(|a| is_decode_flag(a))
    {
        return true;
    }
    if prog_base == "openssl"
        && args.iter().any(|a| a == "enc")
        && args.iter().any(|a| is_decode_flag(a))
    {
        return true;
    }
    let joined_collapsed = normalized_tokens
        .iter()
        .flat_map(|t| t.split_ascii_whitespace())
        .collect::<Vec<_>>()
        .join(" ");
    if joined_collapsed.contains("base64 -d")
        || joined_collapsed.contains("base64 --dec")
        || joined_collapsed.contains("base32 -d")
        || joined_collapsed.contains("basenc --dec")
        || joined_collapsed.contains("xxd -r")
        || joined_collapsed.contains("openssl enc -d")
    {
        return true;
    }

    false
}

fn classify_protected_path(norm: &str, policy: &GuardPolicyVersion) -> Option<HardDenyReason> {
    if DIARY_PATH_MARKERS.iter().any(|m| norm.contains(m)) {
        return Some(HardDenyReason::DiaryPath);
    }
    if PRIVATE_STORAGE_MARKERS.iter().any(|m| norm.contains(m)) {
        return Some(HardDenyReason::ProtectedPrivateHome);
    }
    // Hardcoded permanent floor ("novie") plus any policy-configured protected home names.
    for home_name in std::iter::once("novie").chain(policy.protected_home_names.iter().map(String::as_str)) {
        let home_prefix = format!("{}/{home_name}", "home");
        let tilde_prefix = format!("~{home_name}");
        if norm.contains(&home_prefix)
            || norm == tilde_prefix
            || norm.contains(&format!("{tilde_prefix}/"))
        {
            return Some(HardDenyReason::ProtectedPrivateHome);
        }
    }
    if SSH_AUTH_MARKERS.iter().any(|m| norm.contains(m)) {
        return Some(HardDenyReason::SshOrAuthConfig);
    }
    if GUARD_SELF_MARKERS.iter().any(|m| norm.contains(m))
        || policy
            .guard_protected_paths
            .iter()
            .any(|p| norm.contains(p))
    {
        return Some(HardDenyReason::GuardSelfTamper);
    }
    None
}

/// Normalize a path or command token: percent-decode FIRST (failing closed if `%XX` persists
/// past `MAX_PERCENT_DECODE_PASSES`), THEN convert `\` -> `/`, THEN strip quotes `'` and `"`,
/// collapse repeated slashes, drop `.`, and resolve `..` lexically.
fn normalize_path_token_checked(raw: &str) -> Option<String> {
    let mut current = raw.to_owned();
    for _ in 0..MAX_PERCENT_DECODE_PASSES {
        let decoded = percent_decode_lossy(&current);
        if decoded == current {
            break;
        }
        current = decoded;
    }
    if has_percent_escape(&current) {
        return None;
    }
    let normalized_slashes = current.replace('\\', "/");
    let stripped: String = normalized_slashes
        .chars()
        .filter(|c| !matches!(c, '\'' | '"'))
        .collect();
    let lower = stripped.to_ascii_lowercase();
    let has_leading_slash = lower.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in lower.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    Some(if has_leading_slash {
        format!("/{joined}")
    } else {
        joined
    })
}

fn normalize_path_token(raw: &str) -> String {
    normalize_path_token_checked(raw).unwrap_or_else(|| raw.to_ascii_lowercase())
}

fn has_percent_escape(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes.get(i) == Some(&b'%') {
            if let (Some(&h1), Some(&h2)) = (bytes.get(i.saturating_add(1)), bytes.get(i.saturating_add(2))) {
                if hex_val(h1).is_some() && hex_val(h2).is_some() {
                    return true;
                }
            }
        }
        i = i.saturating_add(1);
    }
    false
}

fn percent_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(&b) = bytes.get(i) else {
            break;
        };
        if b == b'%' {
            if let (Some(&h1), Some(&h2)) = (bytes.get(i.saturating_add(1)), bytes.get(i.saturating_add(2))) {
                if let (Some(hi), Some(lo)) = (hex_val(h1), hex_val(h2)) {
                    let decoded = (hi << 4) | lo;
                    if (0x20..=0x7e).contains(&decoded) {
                        out.push(decoded);
                        i = i.saturating_add(3);
                        continue;
                    }
                }
            }
        }
        out.push(b);
        i = i.saturating_add(1);
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn has_ctl_or_nul(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

fn is_valid_semver(s: &str) -> bool {
    let mut parts = s.split('.');
    let (Some(a), Some(b), Some(c), None) = (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    [a, b, c]
        .iter()
        .all(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|ch| ch.is_ascii_digit()))
}

fn sanitize_agent_reason(raw: &str) -> String {
    let cleaned = sanitize_text_with_limit(raw, MAX_REASON_LEN);
    if cleaned.is_empty() {
        "Blocked by guard policy.".to_owned()
    } else {
        cleaned
    }
}

fn sanitize_text_with_limit(raw: &str, max_len: usize) -> String {
    // Normalize & check SECRET_PREFIXES on the FULL text BEFORE truncating so a secret
    // straddling `max_len` can never leak partially unredacted.
    let mut single_line = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let c = if ch == '\n' || ch == '\r' || ch == '\t' {
            ' '
        } else if ch.is_ascii() && (ch as u8) >= 0x20 && (ch as u8) != 0x7f {
            ch
        } else {
            continue;
        };
        single_line.push(c);
    }
    let lower = single_line.to_ascii_lowercase();
    if SECRET_PREFIXES.iter().any(|p| lower.contains(p)) {
        return "<redacted>".to_owned();
    }
    let trimmed = single_line.trim();
    if trimmed.len() <= max_len {
        trimmed.to_owned()
    } else {
        trimmed.chars().take(max_len).collect::<String>().trim_end().to_owned()
    }
}

fn hash_len_prefixed(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_be_bytes());
    hasher.update(bytes);
}

fn compute_policy_digest(
    version: u64,
    semver: &str,
    repeat_threshold: u32,
    protected_home_names: &[String],
    guard_protected_paths: &[String],
    diff_summary: &str,
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hash_len_prefixed(&mut hasher, b"guard-policy-v1");
    hasher.update(version.to_be_bytes());
    hash_len_prefixed(&mut hasher, semver.as_bytes());
    hasher.update(repeat_threshold.to_be_bytes());
    hasher.update((protected_home_names.len() as u64).to_be_bytes());
    for h in protected_home_names {
        hash_len_prefixed(&mut hasher, h.as_bytes());
    }
    hasher.update((guard_protected_paths.len() as u64).to_be_bytes());
    for p in guard_protected_paths {
        hash_len_prefixed(&mut hasher, p.as_bytes());
    }
    hash_len_prefixed(&mut hasher, diff_summary.as_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_slice());
    out
}

fn ct_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FixedJudge {
        verdict: JudgeVerdict,
        calls: AtomicUsize,
    }

    impl FixedJudge {
        fn allow() -> Self {
            Self {
                verdict: JudgeVerdict::Allow,
                calls: AtomicUsize::new(0),
            }
        }

        fn block(reason: &str) -> Self {
            Self {
                verdict: JudgeVerdict::Block {
                    reason: reason.to_owned(),
                },
                calls: AtomicUsize::new(0),
            }
        }

        fn call_count(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl CommandJudge for FixedJudge {
        fn judge(
            &self,
            _cmd: &CommandSpec,
            _policy: &GuardPolicyVersion,
        ) -> Result<JudgeVerdict, AdminCheckerError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.verdict.clone())
        }
    }

    fn enabled_state() -> Result<AdminCheckerState, AdminCheckerError> {
        Ok(AdminCheckerState::new(
            AdminCheckerConfig { enabled: true },
            GuardPolicyVersion::default_v1()?,
        ))
    }

    #[test]
    fn config_strictly_off_by_default_and_disabled_state_never_runs_judge(
    ) -> Result<(), AdminCheckerError> {
        assert!(!AdminCheckerConfig::default().enabled);
        assert_eq!(
            AdminCheckerConfig::from_lookup(&|_| None),
            Ok(AdminCheckerConfig { enabled: false })
        );
        assert_eq!(
            AdminCheckerConfig::from_lookup(&|_| Some(String::new())),
            Ok(AdminCheckerConfig { enabled: false })
        );
        assert_eq!(
            AdminCheckerConfig::from_lookup(&|_| Some("1".to_owned())),
            Ok(AdminCheckerConfig { enabled: true })
        );
        for bad in ["true", "yes", "0", " 1"] {
            assert_eq!(
                AdminCheckerConfig::from_lookup(&|_| Some(bad.to_owned())),
                Err(AdminCheckerError::InvalidConfig)
            );
        }

        let mut state = AdminCheckerState::new(
            AdminCheckerConfig::default(),
            GuardPolicyVersion::default_v1()?,
        );
        let cmd = CommandSpec::try_new("systemctl", &["status", "noevia"], "/")?;
        let judge = FixedJudge::allow();
        assert_eq!(
            state.check_command(&cmd, &judge, 1_000)?,
            CheckDecision::Disabled
        );
        assert_eq!(judge.call_count(), 0);
        Ok(())
    }

    #[test]
    fn novie_change_1_hard_deny_runs_before_judge_and_never_escalates(
    ) -> Result<(), AdminCheckerError> {
        let mut state = enabled_state()?;
        let judge = FixedJudge::allow();

        let synth_diary = format!("/var/lib/{}", "noevia-diary");
        let synth_diary_ro = format!("/var/lib/{}", "diaryro");
        let synth_private_home = format!("/{}/{}", "home", "novie");
        let synth_quoted_diary = format!("/var/lib/'noevia-di'ary");
        let synth_encoded_ssh = format!("/tmp/%2e%73%73%68/config");
        let synth_traversal_home = format!("/tmp/../{}/{}", "home", "novie");
        let synth_ssh = format!("~/{}", ".ssh");
        let synth_sudoers = format!("/etc/{}", "sudoers");

        let cases = [
            (
                CommandSpec::try_new("ls", &[synth_diary.as_str()], "/")?,
                HardDenyReason::DiaryPath,
            ),
            (
                CommandSpec::try_new("cat", &[synth_diary_ro.as_str()], "/")?,
                HardDenyReason::DiaryPath,
            ),
            (
                CommandSpec::try_new("ls", &[synth_quoted_diary.as_str()], "/")?,
                HardDenyReason::DiaryPath,
            ),
            (
                CommandSpec::try_new("ls", &[synth_private_home.as_str()], "/")?,
                HardDenyReason::ProtectedPrivateHome,
            ),
            (
                CommandSpec::try_new("ls", &[synth_traversal_home.as_str()], "/")?,
                HardDenyReason::ProtectedPrivateHome,
            ),
            (
                CommandSpec::try_new("cat", &[synth_ssh.as_str()], "/")?,
                HardDenyReason::SshOrAuthConfig,
            ),
            (
                CommandSpec::try_new("cat", &[synth_encoded_ssh.as_str()], "/")?,
                HardDenyReason::SshOrAuthConfig,
            ),
            (
                CommandSpec::try_new("vi", &[synth_sudoers.as_str()], "/")?,
                HardDenyReason::GuardSelfTamper,
            ),
            (
                CommandSpec::try_new("rm", &["rs/bins/noevia-server/src/admin_checker.rs"], "/")?,
                HardDenyReason::GuardSelfTamper,
            ),
            (
                CommandSpec::try_new("bash", &["-c", "echo hi"], "/")?,
                HardDenyReason::ObfuscatedExecution,
            ),
            (
                CommandSpec::try_new("echo", &["$(cat /tmp/a)"], "/")?,
                HardDenyReason::ObfuscatedExecution,
            ),
            (
                CommandSpec::try_new("base64", &["-d"], "/")?,
                HardDenyReason::ObfuscatedExecution,
            ),
            (
                CommandSpec::try_new("ln", &["-s", synth_private_home.as_str(), "/tmp/link"], "/")?,
                HardDenyReason::ObfuscatedExecution,
            ),
            (
                CommandSpec::try_new("echo", &["$HOME/.config"], "/")?,
                HardDenyReason::ObfuscatedExecution,
            ),
            // Regression tests for blind review findings #1–#5 & #7:
            (
                CommandSpec::try_new("cat", &["novie/secret"], &format!("/{}", "home"))?,
                HardDenyReason::ProtectedPrivateHome,
            ),
            (
                CommandSpec::try_new("cat", &["diary"], "/var/lib/cowork/state")?,
                HardDenyReason::DiaryPath,
            ),
            (
                CommandSpec::try_new("ln", &["-r", "-s", "novie", "/tmp/link"], &format!("/{}", "home"))?,
                HardDenyReason::ObfuscatedExecution,
            ),
            (
                CommandSpec::try_new("dd", &[&format!("if={}/novie/secret", "home")], "/")?,
                HardDenyReason::ProtectedPrivateHome,
            ),
            (
                CommandSpec::try_new("cat", &["~novie/secret"], "/")?,
                HardDenyReason::ProtectedPrivateHome,
            ),
            (
                CommandSpec::try_new("cat", &[&format!("C:\\{}\\novie\\foo", "home")], "/")?,
                HardDenyReason::ProtectedPrivateHome,
            ),
            (
                CommandSpec::try_new("env", &["bash", "-c", "id"], "/")?,
                HardDenyReason::ObfuscatedExecution,
            ),
            (
                CommandSpec::try_new("python3.12", &["-c\"print(1)\""], "/")?,
                HardDenyReason::ObfuscatedExecution,
            ),
            (
                CommandSpec::try_new("base64", &["-di"], "/")?,
                HardDenyReason::ObfuscatedExecution,
            ),
            (
                CommandSpec::try_new("systemctl", &["stop", "sshd"], "/")?,
                HardDenyReason::SshOrAuthConfig,
            ),
            (
                CommandSpec::try_new("cat", &["/tmp/%25252525252e"], "/")?,
                HardDenyReason::ObfuscatedExecution,
            ),
        ];

        for (i, (cmd, expected)) in cases.iter().enumerate() {
            // Repeat 3x to prove HardDeny NEVER escalates even past repeat_threshold (2).
            for attempt in 0..3u64 {
                let decision = state.check_command(cmd, &judge, 1_000 + (i as u64) * 10 + attempt)?;
                match decision {
                    CheckDecision::HardDeny {
                        deny_reason,
                        agent_notice,
                        ..
                    } => {
                        assert_eq!(deny_reason, *expected, "case {i}: {:?}", cmd);
                        assert_eq!(agent_notice.outcome(), CheckOutcome::HardDeny);
                    }
                    _ => return Err(AdminCheckerError::InvalidCommand),
                }
            }
        }
        // Judge MUST have been invoked zero times for all hard-denied commands.
        assert_eq!(judge.call_count(), 0);
        Ok(())
    }

    #[test]
    fn novie_change_2_allow_block_secret_redaction_and_single_exact_escalation(
    ) -> Result<(), AdminCheckerError> {
        let mut state = enabled_state()?;
        let safe_cmd = CommandSpec::try_new("systemctl", &["status", "chronyd"], "/")?;
        let allow_judge = FixedJudge::allow();
        match state.check_command(&safe_cmd, &allow_judge, 10)? {
            CheckDecision::Allow { policy_version, .. } => assert_eq!(policy_version, 1),
            _ => return Err(AdminCheckerError::InvalidCommand),
        }
        assert_eq!(allow_judge.call_count(), 1);

        // Risky command: 1st block returns Block + redacted agent notice; 2nd exact repeat escalates.
        let risky_cmd = CommandSpec::try_new("systemctl", &["restart", "nginx"], "/")?;
        let other_cmd = CommandSpec::try_new("systemctl", &["restart", "caddy"], "/")?;
        let block_judge = FixedJudge::block("Risky restart leaked nvs_0123456789abcdef");

        match state.check_command(&risky_cmd, &block_judge, 20)? {
            CheckDecision::Block {
                repeat_count,
                reason_for_agent,
                agent_notice,
                ..
            } => {
                assert_eq!(repeat_count, 1);
                assert_eq!(reason_for_agent, "<redacted>");
                assert_eq!(agent_notice.reason_for_agent(), "<redacted>");
                assert_eq!(agent_notice.outcome(), CheckOutcome::Block);
            }
            _ => return Err(AdminCheckerError::InvalidCommand),
        }

        // Different command does NOT share repeat_count (exact command digest only).
        match state.check_command(&other_cmd, &block_judge, 25)? {
            CheckDecision::Block { repeat_count, .. } => assert_eq!(repeat_count, 1),
            _ => return Err(AdminCheckerError::InvalidCommand),
        }

        // 2nd exact attempt of `risky_cmd` triggers strictly single-command escalation.
        match state.check_command(&risky_cmd, &block_judge, 30)? {
            CheckDecision::EscalateSingleExact {
                escalation,
                agent_notice,
                ..
            } => {
                assert_eq!(escalation.repeat_count(), 2);
                assert_eq!(escalation.exact_command(), &risky_cmd);
                assert_eq!(escalation.command_digest(), &risky_cmd.canonical_digest());
                assert_eq!(agent_notice.outcome(), CheckOutcome::EscalateSingleExact);
            }
            _ => return Err(AdminCheckerError::InvalidCommand),
        }

        // Batch escalation (0 or >=2 commands) is rejected outright.
        assert_eq!(
            build_single_exact_escalation(1, &[], "none", 2),
            Err(AdminCheckerError::BatchEscalationDenied)
        );
        assert_eq!(
            build_single_exact_escalation(1, &[risky_cmd, other_cmd], "batch", 2),
            Err(AdminCheckerError::BatchEscalationDenied)
        );
        Ok(())
    }

    #[test]
    fn novie_change_3_versioned_policy_requires_delivered_notice_before_activation(
    ) -> Result<(), AdminCheckerError> {
        let mut state = enabled_state()?;
        let v2 = GuardPolicyVersion::try_new(
            2,
            "1.1.0",
            3,
            &["novie"],
            &["admin_checker", "auto-mode", "guard-policy", "sudoers"],
            "Raise repeat block threshold from 2 to 3 before owner escalation.",
        )?;

        // Cannot activate without staging a notice.
        assert_eq!(
            state.activate_policy(v2.clone(), 100),
            Err(AdminCheckerError::NoticeNotDelivered)
        );
        assert_eq!(state.active_policy().version(), 1);

        // Stage notice, but do not mark delivered yet -> still fails closed.
        let digest = *v2.sha256_digest();
        let notice = state.prepare_policy_notice(&v2, 105)?;
        assert!(!notice.delivered());
        assert_eq!(notice.from_version(), 1);
        assert_eq!(notice.to_version(), 2);
        assert_eq!(
            state.activate_policy(v2.clone(), 110),
            Err(AdminCheckerError::NoticeNotDelivered)
        );
        assert_eq!(state.active_policy().version(), 1);

        // Deliver notice -> activation succeeds atomically and clears pending notice.
        state.mark_policy_notice_delivered(2, &digest, 115)?;
        let audit = state.activate_policy(v2, 120)?;
        assert_eq!(audit.outcome(), CheckOutcome::PolicyActivated);
        assert_eq!(state.active_policy().version(), 2);
        assert_eq!(state.active_policy().repeat_threshold(), 3);
        assert!(state.pending_notice().is_none());

        // Skipping a version (v2 -> v4) is rejected.
        let v4 = GuardPolicyVersion::try_new(
            4,
            "2.0.0",
            3,
            &["novie"],
            &["admin_checker"],
            "Invalid jump from v2 to v4.",
        )?;
        assert_eq!(
            state.prepare_policy_notice(&v4, 130),
            Err(AdminCheckerError::InvalidPolicy)
        );
        Ok(())
    }
}
