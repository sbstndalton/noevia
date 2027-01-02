//! Pure dry-run retention policy planner and hard Deletion Guard (Goal Item 32 Slice 1).
//!
//! Strictly OFF by default (`NOEVIA_RETENTION_POLICY` unset or empty) and NOT wired to any live
//! route. Pure in-memory planning logic: zero `std::fs`, zero `std::process::Command`, zero
//! deletions, zero network calls, zero live host mutations.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;

/// Environment switch enabling the dry-run retention policy planner (unset or empty = OFF).
pub const RETENTION_POLICY_ENV: &str = "NOEVIA_RETENTION_POLICY";

/// Hard moving-window cap for old project builds inside each machine's `old-builds` root.
pub const MAX_RETAINED_BUILDS: usize = 4;

/// Hard rolling window for Noevia backups (7 days).
pub const MAX_BACKUP_AGE_DAYS: u64 = 7;
pub const MAX_BACKUP_AGE_MS: u64 = MAX_BACKUP_AGE_DAYS * 24 * 60 * 60 * 1000;

/// Input bounds preventing unbounded memory usage or path abuse.
pub const MAX_PATH_BYTES: usize = 1024;
pub const MAX_ID_LEN: usize = 128;
pub const MAX_PLAN_ENTRIES: usize = 1024;

/// Feature flag configuration (strictly OFF by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RetentionPolicyConfig {
    pub enabled: bool,
}

impl RetentionPolicyConfig {
    /// Parse `NOEVIA_RETENTION_POLICY` via a lookup closure.
    /// Unset or `""` -> OFF (`enabled: false`); `"1"` -> ON; anything else -> fail closed.
    pub fn from_lookup<F>(get: &F) -> Result<Self, RetentionError>
    where
        F: Fn(&str) -> Option<String>,
    {
        match get(RETENTION_POLICY_ENV) {
            None => Ok(Self { enabled: false }),
            Some(val) if val.is_empty() => Ok(Self { enabled: false }),
            Some(val) if val == "1" => Ok(Self { enabled: true }),
            Some(_) => Err(RetentionError::InvalidConfig),
        }
    }

    pub fn from_env() -> Result<Self, RetentionError> {
        match std::env::var_os(RETENTION_POLICY_ENV) {
            None => Ok(Self { enabled: false }),
            Some(os_val) => {
                let s = os_val.to_str().ok_or(RetentionError::InvalidConfig)?;
                Self::from_lookup(&|_| Some(s.to_owned()))
            }
        }
    }
}

/// Structured fail-closed error returned by retention planners.
/// Never echoes raw paths or environment values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetentionError {
    InvalidConfig,
    Disabled,
    TooManyEntries,
    InvalidId,
    DuplicateId,
}

impl RetentionError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::Disabled => "disabled",
            Self::TooManyEntries => "too_many_entries",
            Self::InvalidId => "invalid_id",
            Self::DuplicateId => "duplicate_id",
        }
    }
}

impl fmt::Display for RetentionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for RetentionError {}

/// Reason why the hard Deletion Guard permanently refuses a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtectionReason {
    MalformedOrUnsafePath,
    ForbiddenDrive,
    SystemPath,
    DiaryProtected,
    NovieHomeProtected,
    OpenCloudDriveProtected,
    JellyfinProtected,
    WindowsOldProtected,
    ModelProtected,
    KeyOrSecretProtected,
    Dec22BackupProtected,
    StrataPr69Protected,
    BuildUbuntuProtected,
}

/// Reason a build entry must be kept in [`plan_old_build_retention`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildKeepReason {
    LiveActive,
    RollbackTarget,
    OutsideOldBuildsRoot,
    WithinBuildWindow,
}

/// Dry-run retention action for an old project build entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RetentionAction {
    Keep { reason: BuildKeepReason },
    ProtectedRefuse { reason: ProtectionReason },
    EligibleForRetire,
}

/// Dry-run retention action for a Noevia backup entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BackupAction {
    KeepNewestPassing,
    KeepWithinWindow,
    ProtectedRefuse { reason: ProtectionReason },
    NeedsExactListOwnerYes,
    ApprovedForDelete,
}

/// Input describing one project build candidate for [`plan_old_build_retention`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BuildEntry {
    pub id: String,
    pub path: String,
    pub created_at_ms: u64,
    pub size_bytes: u64,
    pub is_live_active: bool,
    pub is_rollback_target: bool,
    pub is_inside_old_builds_root: bool,
}

/// Dry-run plan entry returned by [`plan_old_build_retention`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildPlanItem {
    pub id: String,
    pub created_at_ms: u64,
    pub size_bytes: u64,
    pub decision: RetentionAction,
}

/// Input describing one backup candidate for [`plan_backup_retention`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackupEntry {
    pub id: String,
    pub path: String,
    pub created_at_ms: u64,
    pub size_bytes: u64,
    pub passed_verification: bool,
    pub sole_copy_checked: bool,
}

/// Explicit owner approval matching one exact expired backup entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnerDeleteApproval {
    pub exact_path: String,
    pub exact_size_bytes: u64,
    pub sole_copy_checked: bool,
}

/// Dry-run plan entry returned by [`plan_backup_retention`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPlanItem {
    pub id: String,
    pub created_at_ms: u64,
    pub size_bytes: u64,
    pub passed_verification: bool,
    pub decision: BackupAction,
}

fn is_valid_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= MAX_ID_LEN
        && raw.trim() == raw
        && !raw.chars().any(is_forbidden_char)
}

fn is_forbidden_char(ch: char) -> bool {
    let code = ch as u32;
    code < 0x20
        || code == 0x7F
        || (0x80..=0x9F).contains(&code)
        || matches!(
            code,
            0x00A0
                | 0x00AD
                | 0x034F
                | 0x061C
                | 0x1680
                | 0x180E
                | 0x2000..=0x200F
                | 0x2028..=0x202F
                | 0x2044 // fraction slash lookalike
                | 0x205F..=0x2069
                | 0x2215 // division slash lookalike
                | 0x3000
                | 0x3164
                | 0xFE00..=0xFE0F
                | 0xFEFF
                | 0xFF01..=0xFF5E
                | 0xFFA0
                | 0xE0000..=0xE007F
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

fn percent_decode_once(input: &str) -> Result<String, ()> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            if let (Some(&h), Some(&l)) = (bytes.get(i + 1), bytes.get(i + 2)) {
                if let (Some(hi), Some(lo)) = (hex_val(h), hex_val(l)) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(b);
        i += 1;
    }
    String::from_utf8(out).map_err(|_| ())
}

fn percent_decode_fixed_point(input: &str) -> Result<String, ()> {
    let mut current = input.to_owned();
    for _ in 0..8 {
        let next = percent_decode_once(&current)?;
        if next == current {
            return Ok(next);
        }
        current = next;
    }
    Err(())
}

fn is_single_ascii_letter(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 1 && bytes.first().is_some_and(u8::is_ascii_lowercase)
}

fn is_separator(c: char) -> bool {
    matches!(c, '-' | '_' | '.' | ' ' | '+')
}

fn fold_separators(s: &str) -> String {
    s.chars().filter(|c| !is_separator(*c)).collect()
}

fn has_extension(seg: &str, ext: &str) -> bool {
    let mut start = 0usize;
    while let Some(tail) = seg.get(start..) {
        let Some(pos) = tail.find(ext) else {
            return false;
        };
        let after_idx = start + pos + ext.len();
        match seg.get(after_idx..).and_then(|s| s.chars().next()) {
            None => return true,
            Some(c) if matches!(c, '.' | '-' | '_' | '~' | ' ' | '+') => return true,
            Some(_) => {
                start += pos + 1;
            }
        }
    }
    false
}

fn has_non_digit_delimited_substr(s: &str, needle: &str) -> bool {
    let mut start = 0usize;
    while let Some(tail) = s.get(start..) {
        let Some(pos) = tail.find(needle) else {
            return false;
        };
        let abs = start + pos;
        let before_ok = s
            .get(..abs)
            .and_then(|p| p.chars().next_back())
            .is_none_or(|c| !c.is_ascii_digit());
        let after_ok = s
            .get(abs + needle.len()..)
            .and_then(|p| p.chars().next())
            .is_none_or(|c| !c.is_ascii_digit());
        if before_ok && after_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn is_dec22_backup_marker(seg: &str) -> bool {
    // Collapse any run of separators into a single '-' so `12--22`, `12_22`, `12.22`, `12+22` unify.
    let mut norm = String::with_capacity(seg.len());
    let mut prev_dash = false;
    for c in seg.chars() {
        if is_separator(c) {
            if !prev_dash {
                norm.push('-');
                prev_dash = true;
            }
        } else {
            norm.push(c);
            prev_dash = false;
        }
    }
    if has_non_digit_delimited_substr(&norm, "12-22")
        || has_non_digit_delimited_substr(&norm, "22-12-2026")
        || has_non_digit_delimited_substr(&norm, "dec-22")
    {
        return true;
    }
    let folded = fold_separators(seg);
    folded.contains("20261222") || folded.contains("22122026") || has_non_digit_delimited_substr(&folded, "dec22")
}

fn check_segment_protection(seg: &str) -> Option<ProtectionReason> {
    let folded = fold_separators(seg);

    // Diary sealed paths.
    if matches!(seg, "diary" | "diaryro")
        || folded.contains("noeviadiary")
        || folded.contains("diaryro")
        || folded.contains("notestocheck")
        || seg
            .split(is_separator)
            .any(|tok| matches!(tok, "diary" | "diaryro"))
    {
        return Some(ProtectionReason::DiaryProtected);
    }

    // Novie home.
    if seg == "novie"
        || folded.contains("noviehome")
        || seg.split(is_separator).any(|tok| tok == "novie")
    {
        return Some(ProtectionReason::NovieHomeProtected);
    }

    // OpenCloud-Drive.
    if seg == "opencloud"
        || folded.contains("openclouddrive")
        || folded.contains("openclouddata")
        || seg.split(is_separator).any(|tok| tok == "opencloud")
    {
        return Some(ProtectionReason::OpenCloudDriveProtected);
    }

    // Jellyfin.
    if folded.contains("jellyfin") {
        return Some(ProtectionReason::JellyfinProtected);
    }

    // Windows.old.
    if seg == "windows.old" || folded.contains("windowsold") {
        return Some(ProtectionReason::WindowsOldProtected);
    }

    // Models and weight files.
    if seg == "models"
        || seg.split(is_separator).any(|tok| tok == "models")
        || has_extension(seg, ".gguf")
        || has_extension(seg, ".safetensors")
        || has_extension(seg, ".bin")
    {
        return Some(ProtectionReason::ModelProtected);
    }

    // Keys and secret stores.
    let key_base = seg
        .split(['.', '-', '~'])
        .next()
        .unwrap_or(seg);
    if matches!(
        seg,
        ".ssh"
            | "sshd"
            | "authorized_keys"
            | "authorized_keys2"
            | "known_hosts"
            | "id_rsa"
            | "id_ed25519"
            | "id_ecdsa"
            | "id_dsa"
            | ".gnupg"
            | ".aws"
            | ".kube"
            | ".env"
            | "keys"
    ) || matches!(
        key_base,
        "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa" | "authorized_keys" | "authorized_keys2"
            | "known_hosts"
    ) || seg
        .split(is_separator)
        .any(|tok| matches!(tok, "keys" | "key" | "sshd"))
        || has_extension(seg, ".age")
        || has_extension(seg, ".key")
        || has_extension(seg, ".pem")
        || has_extension(seg, ".pfx")
        || has_extension(seg, ".p12")
        || has_extension(seg, ".kdbx")
        || has_extension(seg, ".env")
    {
        return Some(ProtectionReason::KeyOrSecretProtected);
    }

    // 12-22 backup copies.
    if is_dec22_backup_marker(seg) {
        return Some(ProtectionReason::Dec22BackupProtected);
    }

    // strata-pr69 worktree.
    if folded.contains("stratapr69") {
        return Some(ProtectionReason::StrataPr69Protected);
    }

    None
}

/// Evaluate the hard Deletion Guard against a raw path string.
/// Returns `Some(reason)` whenever the path is malformed, obfuscated, or touches a protected
/// boundary (fails closed on every normalization anomaly).
pub fn check_deletion_guard(raw: &str) -> Option<ProtectionReason> {
    if raw.is_empty() || raw != raw.trim() || raw.len() > MAX_PATH_BYTES {
        return Some(ProtectionReason::MalformedOrUnsafePath);
    }
    let decoded = match percent_decode_fixed_point(raw) {
        Ok(d) => d,
        Err(()) => return Some(ProtectionReason::MalformedOrUnsafePath),
    };
    if decoded.is_empty()
        || decoded != decoded.trim()
        || decoded.chars().any(is_forbidden_char)
    {
        return Some(ProtectionReason::MalformedOrUnsafePath);
    }

    let norm = decoded.replace('\\', "/").to_ascii_lowercase();

    // Reject Windows UNC/device prefixes (`\\?\...`, `\\.\...`, `\\server\...`, `//...`).
    if norm.starts_with("//") {
        return Some(ProtectionReason::MalformedOrUnsafePath);
    }

    // Handle optional leading single ASCII letter Windows drive prefix (`<letter>:/...`).
    let rest = if norm.as_bytes().get(1) == Some(&b':') {
        let Some(&drive) = norm.as_bytes().first() else {
            return Some(ProtectionReason::MalformedOrUnsafePath);
        };
        if !drive.is_ascii_lowercase() {
            return Some(ProtectionReason::MalformedOrUnsafePath);
        }
        if matches!(drive, b'c' | b'd') {
            return Some(ProtectionReason::ForbiddenDrive);
        }
        // Reject drive-relative paths like `E:noevia-build` without a slash, and any extra `:`.
        let Some(after_drive) = norm.get(2..) else {
            return Some(ProtectionReason::MalformedOrUnsafePath);
        };
        if !after_drive.starts_with('/') || after_drive.contains(':') {
            return Some(ProtectionReason::MalformedOrUnsafePath);
        }
        after_drive
    } else {
        // Reject colons anywhere in non-drive paths (blocks `/c:/...`, ADS, bind-spec injection).
        if norm.contains(':') || !norm.starts_with('/') {
            return Some(ProtectionReason::MalformedOrUnsafePath);
        }
        norm.as_str()
    };

    let segments: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return Some(ProtectionReason::MalformedOrUnsafePath);
    }
    for seg in &segments {
        if *seg != seg.trim() || seg.ends_with('.') || *seg == "." || *seg == ".." {
            return Some(ProtectionReason::MalformedOrUnsafePath);
        }
    }

    // Reject Windows C:/D: drive mount aliases (`/c/...`, `/d/...`, `/mnt/c/...`, `/cygdrive/d/...`, `/host_mnt/c/...`).
    if matches!(segments.first().copied(), Some("c" | "d")) {
        return Some(ProtectionReason::ForbiddenDrive);
    }
    if let (Some(&first), Some(&second)) = (segments.first(), segments.get(1)) {
        if matches!(first, "mnt" | "cygdrive" | "host_mnt")
            && is_single_ascii_letter(second)
            && matches!(second, "c" | "d")
        {
            return Some(ProtectionReason::ForbiddenDrive);
        }
    }

    // Reject sensitive system roots and container sockets.
    if let Some(&first) = segments.first() {
        if matches!(first, "etc" | "proc" | "sys" | "dev" | "root" | "boot") {
            return Some(ProtectionReason::SystemPath);
        }
    }
    if rest.contains("docker.sock")
        || rest.contains("podman.sock")
        || rest.contains("containerd.sock")
    {
        return Some(ProtectionReason::SystemPath);
    }

    // Protect `E:\noevia-build\ubuntu` (including `ubuntu-*`/`ubuntu_*` siblings),
    // multi-segment `strata/pr69`, and slash-separated `12/22` / `2026/12/22` backups.
    for pair in segments.windows(2) {
        if let (Some(a), Some(b)) = (pair.first(), pair.get(1)) {
            let a_folded = fold_separators(a);
            let b_folded = fold_separators(b);
            if a_folded == "noeviabuild"
                && (*b == "ubuntu" || b.split(is_separator).any(|tok| tok == "ubuntu"))
            {
                return Some(ProtectionReason::BuildUbuntuProtected);
            }
            if a_folded == "strata" && b_folded.contains("pr69") {
                return Some(ProtectionReason::StrataPr69Protected);
            }
            if *a == "12" && *b == "22" {
                return Some(ProtectionReason::Dec22BackupProtected);
            }
        }
    }
    for triple in segments.windows(3) {
        if let (Some(a), Some(b), Some(c)) = (triple.first(), triple.get(1), triple.get(2)) {
            if *a == "2026" && *b == "12" && *c == "22" {
                return Some(ProtectionReason::Dec22BackupProtected);
            }
        }
    }

    // Check every segment against all protected patterns.
    for seg in &segments {
        if let Some(reason) = check_segment_protection(seg) {
            return Some(reason);
        }
    }

    None
}

/// Returns `true` if `path` is permanently protected by the hard Deletion Guard.
pub fn is_deletion_guard_protected(path: &str) -> bool {
    check_deletion_guard(path).is_some()
}

/// Produce a deterministic dry-run retention plan for old project builds on one machine.
/// Enforces `MAX_RETAINED_BUILDS = 4`, protects live/rollback/outside-root/Deletion-Guard paths,
/// and NEVER deletes anything.
pub fn plan_old_build_retention(
    config: RetentionPolicyConfig,
    entries: &[BuildEntry],
) -> Result<Vec<BuildPlanItem>, RetentionError> {
    if !config.enabled {
        return Err(RetentionError::Disabled);
    }
    if entries.len() > MAX_PLAN_ENTRIES {
        return Err(RetentionError::TooManyEntries);
    }

    let mut seen_ids = HashSet::with_capacity(entries.len());
    for entry in entries {
        if !is_valid_id(&entry.id) {
            return Err(RetentionError::InvalidId);
        }
        if !seen_ids.insert(entry.id.as_str()) {
            return Err(RetentionError::DuplicateId);
        }
    }

    let mut sorted: Vec<&BuildEntry> = entries.iter().collect();
    // Deterministic newest-first ordering (tie-break by id ascending).
    sorted.sort_by(|a, b| b.created_at_ms.cmp(&a.created_at_ms).then_with(|| a.id.cmp(&b.id)));

    let mut kept_in_old_builds_root = 0usize;
    let mut plan = Vec::with_capacity(sorted.len());

    for entry in sorted {
        let decision = if let Some(reason) = check_deletion_guard(&entry.path) {
            RetentionAction::ProtectedRefuse { reason }
        } else if entry.is_live_active {
            if entry.is_inside_old_builds_root {
                kept_in_old_builds_root += 1;
            }
            RetentionAction::Keep {
                reason: BuildKeepReason::LiveActive,
            }
        } else if entry.is_rollback_target {
            if entry.is_inside_old_builds_root {
                kept_in_old_builds_root += 1;
            }
            RetentionAction::Keep {
                reason: BuildKeepReason::RollbackTarget,
            }
        } else if !entry.is_inside_old_builds_root {
            RetentionAction::Keep {
                reason: BuildKeepReason::OutsideOldBuildsRoot,
            }
        } else if kept_in_old_builds_root < MAX_RETAINED_BUILDS {
            kept_in_old_builds_root += 1;
            RetentionAction::Keep {
                reason: BuildKeepReason::WithinBuildWindow,
            }
        } else {
            RetentionAction::EligibleForRetire
        };

        plan.push(BuildPlanItem {
            id: entry.id.clone(),
            created_at_ms: entry.created_at_ms,
            size_bytes: entry.size_bytes,
            decision,
        });
    }

    Ok(plan)
}

/// Produce a deterministic dry-run retention plan for Noevia backups.
/// Enforces:
/// 1. Hard Deletion Guard refuses any protected/malformed path unconditionally.
/// 2. The newest backup with `passed_verification == true` ALWAYS stays (`KeepNewestPassing`),
///    however old it is and even if an approval entry matches it.
/// 3. Backups within `MAX_BACKUP_AGE_DAYS = 7` stay (`KeepWithinWindow`).
/// 4. Expired backups return `ApprovedForDelete` ONLY when an explicit owner approval entry
///    matches `(exact_path, exact_size_bytes, sole_copy_checked == true)` AND the backup entry
///    also has `sole_copy_checked == true`; otherwise `NeedsExactListOwnerYes`.
/// NEVER deletes anything.
pub fn plan_backup_retention(
    config: RetentionPolicyConfig,
    entries: &[BackupEntry],
    approvals: &[OwnerDeleteApproval],
    now_ms: u64,
) -> Result<Vec<BackupPlanItem>, RetentionError> {
    if !config.enabled {
        return Err(RetentionError::Disabled);
    }
    if entries.len() > MAX_PLAN_ENTRIES || approvals.len() > MAX_PLAN_ENTRIES {
        return Err(RetentionError::TooManyEntries);
    }

    let mut seen_ids = HashSet::with_capacity(entries.len());
    for entry in entries {
        if !is_valid_id(&entry.id) {
            return Err(RetentionError::InvalidId);
        }
        if !seen_ids.insert(entry.id.as_str()) {
            return Err(RetentionError::DuplicateId);
        }
    }

    let mut sorted: Vec<&BackupEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| b.created_at_ms.cmp(&a.created_at_ms).then_with(|| a.id.cmp(&b.id)));

    // Identify the single newest *valid, unprotected* backup that passed verification
    // (stays forever, however old). A Deletion-Guard-rejected/malformed entry MUST NOT shadow it.
    let newest_passing_id: Option<&str> = sorted
        .iter()
        .find(|e| e.passed_verification && check_deletion_guard(&e.path).is_none())
        .map(|e| e.id.as_str());

    let mut plan = Vec::with_capacity(sorted.len());
    for entry in sorted {
        let decision = if let Some(reason) = check_deletion_guard(&entry.path) {
            BackupAction::ProtectedRefuse { reason }
        } else if newest_passing_id == Some(entry.id.as_str()) {
            BackupAction::KeepNewestPassing
        } else if now_ms < entry.created_at_ms
            || now_ms.saturating_sub(entry.created_at_ms) <= MAX_BACKUP_AGE_MS
        {
            BackupAction::KeepWithinWindow
        } else {
            let has_exact_approval = entry.sole_copy_checked
                && approvals.iter().any(|a| {
                    a.sole_copy_checked
                        && a.exact_size_bytes == entry.size_bytes
                        && a.exact_path == entry.path
                });
            if has_exact_approval {
                BackupAction::ApprovedForDelete
            } else {
                BackupAction::NeedsExactListOwnerYes
            }
        };

        plan.push(BackupPlanItem {
            id: entry.id.clone(),
            created_at_ms: entry.created_at_ms,
            size_bytes: entry.size_bytes,
            passed_verification: entry.passed_verification,
            decision,
        });
    }

    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY_MS: u64 = 24 * 60 * 60 * 1000;
    const BASE_NOW: u64 = 30 * DAY_MS;

    fn on_cfg() -> RetentionPolicyConfig {
        RetentionPolicyConfig { enabled: true }
    }

    #[test]
    fn config_strictly_off_by_default_and_fails_closed() {
        assert!(!RetentionPolicyConfig::default().enabled);
        assert_eq!(
            RetentionPolicyConfig::from_lookup(&|_| None),
            Ok(RetentionPolicyConfig { enabled: false })
        );
        assert_eq!(
            RetentionPolicyConfig::from_lookup(&|_| Some(String::new())),
            Ok(RetentionPolicyConfig { enabled: false })
        );
        assert_eq!(
            RetentionPolicyConfig::from_lookup(&|_| Some("1".to_owned())),
            Ok(RetentionPolicyConfig { enabled: true })
        );
        for bad in ["0", "true", "yes", " 1", "1 "] {
            assert_eq!(
                RetentionPolicyConfig::from_lookup(&|_| Some(bad.to_owned())),
                Err(RetentionError::InvalidConfig)
            );
        }
    }

    #[test]
    fn deletion_guard_blocks_all_protected_and_obfuscated_paths() {
        let protected_cases = [
            // Diary variants.
            "/var/lib/noevia-diary",
            "/var/lib/noevia-diary/entries",
            "/mnt/docker/appdata/cowork/state/diary",
            "/var/lib/diaryro",
            "/srv/Notes to Check/item.txt",
            "/srv/notes.to.check/a",
            "/srv/%64iary/secret",
            "/srv/my-diary-backup",
            // Novie home variants.
            "/home/novie", // host-hygiene: allow home-path -- synthetic deletion-guard test fixture
            "/home/novie/.config", // host-hygiene: allow home-path -- synthetic deletion-guard test fixture
            "/srv/novie-home/data",
            "/srv/novie_home/data",
            "/srv/NOEVIA/novie%2Dhome",
            // OpenCloud-Drive, Jellyfin, Windows.old.
            "/srv/OpenCloud-Drive/docs",
            "/srv/opencloud_drive/photos",
            "/srv/openclouddata/x",
            "/srv/Jellyfin/movies",
            "/srv/jellyfin-cache",
            "E:\\Windows.old\\Users",
            "/mnt/e/windows_old/sys",
            // C: / D: drives and aliases.
            "C:\\Users\\owner", // host-hygiene: allow home-path -- synthetic deletion-guard test fixture
            "D:\\Media\\movie.mkv",
            "c:/temp/file",
            "d:/backups",
            "/c/windows",
            "/d/data",
            "/mnt/c/users",
            "/mnt/d/data",
            "/cygdrive/c/users",
            "/host_mnt/d/data",
            "\\\\?\\C:\\Windows\\System32",
            "//?/E:/noevia-build/old-builds/x",
            "\\\\server\\share\\file",
            // Models and weights.
            "/srv/models/llama.txt",
            "/srv/llm-models/cache",
            "E:\\noevia-build\\old-builds\\b1\\weights.gguf",
            "/srv/old-builds/b1/model.safetensors",
            "/srv/old-builds/b1/model.safetensors.part",
            "/srv/old-builds/b1/pytorch_model.bin",
            // Keys and secrets.
            "/srv/keys/master",
            "/srv/backup.age",
            "/srv/backup.age.bak",
            "/srv/keys/.ssh/id_ed25519",
            "/srv/.gnupg/pubring.kbx",
            "/srv/certs/server.pem",
            "/srv/certs/server.key",
            // 12-22 backup copies.
            "/srv/backups/noevia-2026-12-22.tar",
            "/srv/backups/2026/12/22/backup.tar.zst",
            "/srv/backups/12/22/backup.tar.zst",
            "/srv/backups/backup12-22",
            "/srv/backups/backup-12-22T0300",
            "/srv/backups/backup-12--22-final",
            "/srv/backups/dec-22-backup",
            "/srv/backups/dec22-backup",
            "/srv/backups/22-12-2026",
            "/srv/backups/backup-12-22",
            "/srv/backups/2026-12-22.tar",
            "/srv/backups/12_22_snapshot",
            "/srv/backups/20261222-archive",
            // Additional suffix/separator/key/ubuntu bypass regressions.
            "/srv/old-builds/b1/weights.gguf-bak",
            "/srv/old-builds/b1/weights.gguf_old",
            "/srv/old-builds/b1/weights.gguf~",
            "/srv/old-builds/b1/secret.age-bak",
            "/srv/certs/server.pem_old",
            "/srv/old-builds/b1/model.safetensors-part",
            "/srv/keys/id_rsa.bak",
            "/srv/keys/id_ed25519.bak",
            "/srv/notes+to+check/a",
            "/srv/novie+home/a",
            "/srv/opencloud+drive/a",
            "/srv/wt/strata+pr69",
            "/srv/wt/strata/pr69",
            "E:\\noevia-build\\ubuntu-24.04",
            "E:\\noevia-build\\ubuntu_rootfs",
            "/srv/%2564iary/secret", // double-encoded
            "/srv/%252525252525252564iary/secret", // >8 rounds percent-encoding
            // strata-pr69 worktree.
            "/srv/wt/strata-pr69",
            "/srv/wt/strata_pr69/target",
            "E:\\noevia-build\\wt\\strata-pr69",
            // E:\noevia-build\ubuntu.
            "E:\\noevia-build\\ubuntu",
            "E:\\noevia-build\\ubuntu\\rootfs",
            "/mnt/e/noevia-build/ubuntu",
            // Traversal / malformed / control / bidi / ADS / drive-relative.
            "",
            "relative/path",
            "E:noevia-build\\old-builds\\b1",
            "E:\\noevia-build\\old-builds\\b1:stream",
            "E:\\noevia-build\\old-builds\\b1/../ubuntu",
            "/srv/old-builds/b1 ",
            "/srv/old-builds/b1.",
            "/srv/old-builds/a\u{202E}b",
            "/srv/old-builds/a\u{200B}b",
            "/srv/old-builds/%ff",
            "/etc/passwd",
            "/var/run/docker.sock",
            "/",
            "E:\\",
        ];
        for path in protected_cases {
            assert!(
                is_deletion_guard_protected(path),
                "expected deletion guard to protect {path:?}"
            );
        }

        // Allowed legitimate old-build & backup paths.
        let allowed_cases = [
            "E:\\noevia-build\\old-builds\\build-2027-01-01",
            "E:\\noevia-build\\old-builds\\release-v78",
            "E:\\noevia-build\\old-builds\\build-1222", // sequential ID, not 12-22 date copy
            "/srv/old-builds/engine-2027-01-01",
            "/srv/old-builds/stage-image-01", // contains "age" inside "stage"/"image"
            "/srv/backups/noevia-2026-12-23.tar.zst",
            "/srv/backups/noevia-2027-01-01.tar.zst",
            "/mnt/e/noevia-build/old-builds/run-42",
        ];
        for path in allowed_cases {
            assert_eq!(
                check_deletion_guard(path),
                None,
                "expected deletion guard to allow {path:?}"
            );
        }
    }

    #[test]
    fn old_build_retention_enforces_cap_4_and_never_retires_live_rollback_outside_or_protected(
    ) -> Result<(), RetentionError> {
        let entries = vec![
            BuildEntry {
                id: "b-1".to_owned(),
                path: "E:\\noevia-build\\old-builds\\b-1".to_owned(),
                created_at_ms: 100,
                size_bytes: 10,
                is_live_active: false,
                is_rollback_target: false,
                is_inside_old_builds_root: true,
            },
            BuildEntry {
                id: "b-2".to_owned(),
                path: "E:\\noevia-build\\old-builds\\b-2".to_owned(),
                created_at_ms: 200,
                size_bytes: 10,
                is_live_active: false,
                is_rollback_target: false,
                is_inside_old_builds_root: true,
            },
            BuildEntry {
                id: "b-rollback-old".to_owned(),
                path: "E:\\noevia-build\\old-builds\\b-rollback".to_owned(),
                created_at_ms: 50,
                size_bytes: 10,
                is_live_active: false,
                is_rollback_target: true,
                is_inside_old_builds_root: true,
            },
            BuildEntry {
                id: "b-3".to_owned(),
                path: "E:\\noevia-build\\old-builds\\b-3".to_owned(),
                created_at_ms: 300,
                size_bytes: 10,
                is_live_active: false,
                is_rollback_target: false,
                is_inside_old_builds_root: true,
            },
            BuildEntry {
                id: "b-4".to_owned(),
                path: "E:\\noevia-build\\old-builds\\b-4".to_owned(),
                created_at_ms: 400,
                size_bytes: 10,
                is_live_active: false,
                is_rollback_target: false,
                is_inside_old_builds_root: true,
            },
            BuildEntry {
                id: "b-5".to_owned(),
                path: "E:\\noevia-build\\old-builds\\b-5".to_owned(),
                created_at_ms: 500,
                size_bytes: 10,
                is_live_active: false,
                is_rollback_target: false,
                is_inside_old_builds_root: true,
            },
            BuildEntry {
                id: "b-live".to_owned(),
                path: "E:\\noevia-build\\old-builds\\b-live".to_owned(),
                created_at_ms: 600,
                size_bytes: 10,
                is_live_active: true,
                is_rollback_target: false,
                is_inside_old_builds_root: true,
            },
            BuildEntry {
                id: "b-outside".to_owned(),
                path: "E:\\noevia-build\\active\\b-outside".to_owned(),
                created_at_ms: 10,
                size_bytes: 10,
                is_live_active: false,
                is_rollback_target: false,
                is_inside_old_builds_root: false,
            },
            BuildEntry {
                id: "b-ubuntu".to_owned(),
                path: "E:\\noevia-build\\ubuntu".to_owned(),
                created_at_ms: 1,
                size_bytes: 10,
                is_live_active: false,
                is_rollback_target: false,
                is_inside_old_builds_root: true,
            },
        ];

        assert_eq!(
            plan_old_build_retention(RetentionPolicyConfig::default(), &entries),
            Err(RetentionError::Disabled)
        );

        let plan = plan_old_build_retention(on_cfg(), &entries)?;
        let by_id = |id: &str| {
            plan.iter()
                .find(|p| p.id == id)
                .map(|p| p.decision)
        };

        // Newest 4 inside old-builds kept: b-live, b-5, b-4, b-3.
        assert_eq!(
            by_id("b-live"),
            Some(RetentionAction::Keep {
                reason: BuildKeepReason::LiveActive
            })
        );
        assert_eq!(
            by_id("b-5"),
            Some(RetentionAction::Keep {
                reason: BuildKeepReason::WithinBuildWindow
            })
        );
        assert_eq!(
            by_id("b-4"),
            Some(RetentionAction::Keep {
                reason: BuildKeepReason::WithinBuildWindow
            })
        );
        assert_eq!(
            by_id("b-3"),
            Some(RetentionAction::Keep {
                reason: BuildKeepReason::WithinBuildWindow
            })
        );
        // Excess b-2, b-1 -> EligibleForRetire (dry-run only).
        assert_eq!(by_id("b-2"), Some(RetentionAction::EligibleForRetire));
        assert_eq!(by_id("b-1"), Some(RetentionAction::EligibleForRetire));
        // Older rollback target, outside-root, and ubuntu protected stay untouched.
        assert_eq!(
            by_id("b-rollback-old"),
            Some(RetentionAction::Keep {
                reason: BuildKeepReason::RollbackTarget
            })
        );
        assert_eq!(
            by_id("b-outside"),
            Some(RetentionAction::Keep {
                reason: BuildKeepReason::OutsideOldBuildsRoot
            })
        );
        assert_eq!(
            by_id("b-ubuntu"),
            Some(RetentionAction::ProtectedRefuse {
                reason: ProtectionReason::BuildUbuntuProtected
            })
        );

        // Duplicate id fails closed.
        let mut dup = entries;
        if let Some(first) = dup.first().cloned() {
            dup.push(first);
        }
        assert_eq!(
            plan_old_build_retention(on_cfg(), &dup),
            Err(RetentionError::DuplicateId)
        );
        Ok(())
    }

    #[test]
    fn backup_retention_keeps_newest_passing_forever_and_requires_exact_owner_approval(
    ) -> Result<(), RetentionError> {
        let entries = vec![
            // Malformed newer passing backup MUST NOT shadow bk-pass-old!
            BackupEntry {
                id: "bk-pass-malformed-newer".to_owned(),
                path: "relative/bad-passing-backup.tar.zst".to_owned(),
                created_at_ms: BASE_NOW - DAY_MS,
                size_bytes: 500,
                passed_verification: true,
                sole_copy_checked: true,
            },
            // Oldest overall (20 days old!), ONLY valid passing backup -> MUST stay even with approval!
            BackupEntry {
                id: "bk-pass-old".to_owned(),
                path: "/srv/backups/noevia-pass-old.tar.zst".to_owned(),
                created_at_ms: BASE_NOW - 20 * DAY_MS,
                size_bytes: 1000,
                passed_verification: true,
                sole_copy_checked: true,
            },
            // Failed backup within 7 days (exact 7d boundary) -> KeepWithinWindow.
            BackupEntry {
                id: "bk-fail-boundary".to_owned(),
                path: "/srv/backups/noevia-fail-7d.tar.zst".to_owned(),
                created_at_ms: BASE_NOW - 7 * DAY_MS,
                size_bytes: 2000,
                passed_verification: false,
                sole_copy_checked: false,
            },
            // Expired failed backup with NO approval -> NeedsExactListOwnerYes.
            BackupEntry {
                id: "bk-fail-no-yes".to_owned(),
                path: "/srv/backups/noevia-fail-10d.tar.zst".to_owned(),
                created_at_ms: BASE_NOW - 10 * DAY_MS,
                size_bytes: 3000,
                passed_verification: false,
                sole_copy_checked: true,
            },
            // Expired failed backup with wrong size in approval -> NeedsExactListOwnerYes.
            BackupEntry {
                id: "bk-fail-bad-size".to_owned(),
                path: "/srv/backups/noevia-fail-11d.tar.zst".to_owned(),
                created_at_ms: BASE_NOW - 11 * DAY_MS,
                size_bytes: 4000,
                passed_verification: false,
                sole_copy_checked: true,
            },
            // Expired failed backup with sole_copy_checked == false -> NeedsExactListOwnerYes.
            BackupEntry {
                id: "bk-fail-no-sole".to_owned(),
                path: "/srv/backups/noevia-fail-12d.tar.zst".to_owned(),
                created_at_ms: BASE_NOW - 12 * DAY_MS,
                size_bytes: 5000,
                passed_verification: false,
                sole_copy_checked: false,
            },
            // Expired failed backup with exact owner approval -> ApprovedForDelete.
            BackupEntry {
                id: "bk-fail-approved".to_owned(),
                path: "/srv/backups/noevia-fail-14d.tar.zst".to_owned(),
                created_at_ms: BASE_NOW - 14 * DAY_MS,
                size_bytes: 6000,
                passed_verification: false,
                sole_copy_checked: true,
            },
            // 12-22 backup copy even with exact approval -> ProtectedRefuse.
            BackupEntry {
                id: "bk-dec22".to_owned(),
                path: "/srv/backups/noevia-2026-12-22.tar.zst".to_owned(),
                created_at_ms: BASE_NOW - 15 * DAY_MS,
                size_bytes: 7000,
                passed_verification: false,
                sole_copy_checked: true,
            },
            // Future-dated backup (clock skew) -> KeepWithinWindow.
            BackupEntry {
                id: "bk-future".to_owned(),
                path: "/srv/backups/noevia-future.tar.zst".to_owned(),
                created_at_ms: BASE_NOW + DAY_MS,
                size_bytes: 8000,
                passed_verification: false,
                sole_copy_checked: true,
            },
        ];

        let approvals = vec![
            // Attempts to approve deleting the newest passing backup -> MUST be ignored!
            OwnerDeleteApproval {
                exact_path: "/srv/backups/noevia-pass-old.tar.zst".to_owned(),
                exact_size_bytes: 1000,
                sole_copy_checked: true,
            },
            OwnerDeleteApproval {
                exact_path: "/srv/backups/noevia-fail-11d.tar.zst".to_owned(),
                exact_size_bytes: 4001, // mismatch
                sole_copy_checked: true,
            },
            OwnerDeleteApproval {
                exact_path: "/srv/backups/noevia-fail-12d.tar.zst".to_owned(),
                exact_size_bytes: 5000,
                sole_copy_checked: true,
            },
            OwnerDeleteApproval {
                exact_path: "/srv/backups/noevia-fail-14d.tar.zst".to_owned(),
                exact_size_bytes: 6000,
                sole_copy_checked: true,
            },
            OwnerDeleteApproval {
                exact_path: "/srv/backups/noevia-2026-12-22.tar.zst".to_owned(),
                exact_size_bytes: 7000,
                sole_copy_checked: true,
            },
        ];

        assert_eq!(
            plan_backup_retention(RetentionPolicyConfig::default(), &entries, &approvals, BASE_NOW),
            Err(RetentionError::Disabled)
        );

        let plan = plan_backup_retention(on_cfg(), &entries, &approvals, BASE_NOW)?;
        let by_id = |id: &str| {
            plan.iter()
                .find(|p| p.id == id)
                .map(|p| p.decision)
        };

        assert_eq!(
            by_id("bk-pass-malformed-newer"),
            Some(BackupAction::ProtectedRefuse {
                reason: ProtectionReason::MalformedOrUnsafePath
            })
        );
        assert_eq!(by_id("bk-pass-old"), Some(BackupAction::KeepNewestPassing));
        assert_eq!(
            by_id("bk-fail-boundary"),
            Some(BackupAction::KeepWithinWindow)
        );
        assert_eq!(by_id("bk-future"), Some(BackupAction::KeepWithinWindow));
        assert_eq!(
            by_id("bk-fail-no-yes"),
            Some(BackupAction::NeedsExactListOwnerYes)
        );
        assert_eq!(
            by_id("bk-fail-bad-size"),
            Some(BackupAction::NeedsExactListOwnerYes)
        );
        assert_eq!(
            by_id("bk-fail-no-sole"),
            Some(BackupAction::NeedsExactListOwnerYes)
        );
        assert_eq!(
            by_id("bk-fail-approved"),
            Some(BackupAction::ApprovedForDelete)
        );
        assert_eq!(
            by_id("bk-dec22"),
            Some(BackupAction::ProtectedRefuse {
                reason: ProtectionReason::Dec22BackupProtected
            })
        );
        Ok(())
    }

    #[test]
    fn serde_rejects_unknown_fields_and_plan_bounds_fail_closed() {
        assert!(serde_json::from_str::<BuildEntry>(
            r#"{"id":"b1","path":"/srv/old-builds/b1","createdAtMs":1,"sizeBytes":1,"isLiveActive":false,"isRollbackTarget":false,"isInsideOldBuildsRoot":true,"extra":1}"#
        )
        .is_err());
        assert!(serde_json::from_str::<BackupEntry>(
            r#"{"id":"k1","path":"/srv/backups/k1","createdAtMs":1,"sizeBytes":1,"passedVerification":false,"soleCopyChecked":false,"extra":1}"#
        )
        .is_err());
        assert!(serde_json::from_str::<OwnerDeleteApproval>(
            r#"{"exactPath":"/srv/backups/k1","exactSizeBytes":1,"soleCopyChecked":true,"extra":1}"#
        )
        .is_err());

        let too_many_builds: Vec<BuildEntry> = (0..=MAX_PLAN_ENTRIES)
            .map(|i| BuildEntry {
                id: format!("b-{i}"),
                path: format!("/srv/old-builds/b-{i}"),
                created_at_ms: i as u64,
                size_bytes: 1,
                is_live_active: false,
                is_rollback_target: false,
                is_inside_old_builds_root: true,
            })
            .collect();
        assert_eq!(
            plan_old_build_retention(on_cfg(), &too_many_builds),
            Err(RetentionError::TooManyEntries)
        );

        let too_many_backups: Vec<BackupEntry> = (0..=MAX_PLAN_ENTRIES)
            .map(|i| BackupEntry {
                id: format!("k-{i}"),
                path: format!("/srv/backups/k-{i}"),
                created_at_ms: i as u64,
                size_bytes: 1,
                passed_verification: false,
                sole_copy_checked: false,
            })
            .collect();
        assert_eq!(
            plan_backup_retention(on_cfg(), &too_many_backups, &[], BASE_NOW),
            Err(RetentionError::TooManyEntries)
        );
        let bad_id_builds = vec![BuildEntry {
            id: "bad\u{202E}id".to_owned(),
            path: "/srv/old-builds/b-1".to_owned(),
            created_at_ms: 1,
            size_bytes: 1,
            is_live_active: false,
            is_rollback_target: false,
            is_inside_old_builds_root: true,
        }];
        assert_eq!(
            plan_old_build_retention(on_cfg(), &bad_id_builds),
            Err(RetentionError::InvalidId)
        );
    }
}
