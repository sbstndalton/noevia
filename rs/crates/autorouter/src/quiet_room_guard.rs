//! Quiet-Room / `agent-computer` security wrapper and policy guard (Builder H28, Wave 4).
//!
//! Strictly **OFF by default** (`NOEVIA_QUIET_ROOM_ENABLED=1` required) and **HELD** behind
//! both Security Monday sign-off and Novie's explicit activation YES before any OpenBot MIT
//! (`6d1919a3b5`) `supervisor` / `agent-computer` container is ever permitted to run.
//!
//! Enforces four non-negotiable hard walls:
//! 1. **Forbidden Host Mounts (9-entry `never` wall + host boundaries):** canonicalizes and
//!    normalizes paths (`..`, `~`, `file://`, percent-encoding, case-folding, double slashes,
//!    Windows separators) and hard-refuses any bind mount touching Diary, Novie's home/memory/
//!    dreams/notes/keys, owner private drives, credentials/config, container sockets, or
//!    forbidden Windows host boundaries. Allows ONLY explicitly scoped task workspace
//!    directories under `/srv/noevia-quiet-rooms/<task_id>/workspace`.
//! 2. **Egress Proxy Policy:** refuses all RFC1918, CGNAT/Tailscale, loopback, link-local,
//!    cloud metadata, internal hostnames, and closed Intelligence endpoints, and refuses ALL
//!    egress when `all_at_home == true`.
//! 3. **Takeover Barrier & Human Approval Actions:** pauses/refuses all agent input/shell/
//!    browser/workspace actions while human `takeover_active == true`, requires an explicit
//!    human `ApprovalCard` for money/account/posting/external-delete actions, and hard-refuses
//!    OpenBot closed `"Intelligence"` endpoints unconditionally.
//! 4. **Secret Masking & Metadata-Only Audit:** masks bearer tokens, API keys, and private
//!    paths, strips control/newline log-injection characters, and caps audit payload size.

use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

/// Environment variable that must equal `"1"` to opt in to Quiet-Room execution (default OFF).
pub const QUIET_ROOM_ENABLED_ENV: &str = "NOEVIA_QUIET_ROOM_ENABLED";

/// Canonical allowlisted host sandbox root for Quiet-Room bind mounts.
pub const QUIET_ROOM_SANDBOX_ROOT: &str = "/srv/noevia-quiet-rooms";

/// Policy contract version for H28 Quiet-Room security guard.
pub const QUIET_ROOM_GUARD_VERSION: u32 = 1;

/// Maximum UTF-8 byte length of a sanitized metadata-only audit message.
pub const MAX_AUDIT_MESSAGE_BYTES: usize = 512;

/// Maximum allowed length for a Quiet-Room `<task_id>` path segment.
pub const MAX_TASK_ID_LEN: usize = 64;

/// Maximum percent-decoding rounds to defeat multi-encoded traversal attempts.
const MAX_PERCENT_DECODE_ROUNDS: usize = 3;

// ============================================================================
// 0. Three-Key Launch Gate (Default OFF + Security Monday + Novie YES)
// ============================================================================

/// Configuration for the Quiet-Room (`agent-computer`) launch gate.
///
/// All three gates default to `false` (strictly OFF and HELD). Every single gate must be
/// explicitly satisfied before a Quiet Room may launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuietRoomConfig {
    /// Master feature flag (`NOEVIA_QUIET_ROOM_ENABLED=1`). Default: `false`.
    pub enabled: bool,
    /// Explicit Security Monday audit sign-off. Default: `false`.
    pub security_monday_signed: bool,
    /// Novie's explicit activation YES after reviewing the exact plain-words spec. Default: `false`.
    pub novie_activation_yes: bool,
    /// Allowlisted sandbox root directory on the host. Default: `/srv/noevia-quiet-rooms`.
    pub sandbox_root: String,
}

impl Default for QuietRoomConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            security_monday_signed: false,
            novie_activation_yes: false,
            sandbox_root: QUIET_ROOM_SANDBOX_ROOT.to_owned(),
        }
    }
}

impl QuietRoomConfig {
    /// Parses `NOEVIA_QUIET_ROOM_ENABLED` fail-closed: only exact `"1"` enables the flag.
    #[must_use]
    pub fn parse_enabled_env(raw: Option<&str>) -> bool {
        matches!(raw.map(str::trim), Some("1"))
    }

    /// Constructs a `QuietRoomConfig` from an explicit environment value and the two
    /// governance gates, keeping the canonical sandbox root.
    #[must_use]
    pub fn from_gates(
        enabled_env: Option<&str>,
        security_monday_signed: bool,
        novie_activation_yes: bool,
    ) -> Self {
        Self {
            enabled: Self::parse_enabled_env(enabled_env),
            security_monday_signed,
            novie_activation_yes,
            sandbox_root: QUIET_ROOM_SANDBOX_ROOT.to_owned(),
        }
    }
}

/// Refusal reasons returned by [`evaluate_launch_gate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuietRoomLaunchError {
    /// `NOEVIA_QUIET_ROOM_ENABLED=1` is not set (`enabled == false`).
    FeatureDisabled,
    /// Security Monday sign-off has not been recorded (`security_monday_signed == false`).
    SecurityAuditPending,
    /// Novie has not given explicit activation YES (`novie_activation_yes == false`).
    NovieConsentPending,
    /// Configured `sandbox_root` is empty, relative, root `/`, or overlaps a forbidden boundary.
    InvalidSandboxRoot,
}

/// Enforces all three mandatory Quiet-Room launch gates plus sandbox-root hygiene.
pub fn evaluate_launch_gate(config: &QuietRoomConfig) -> Result<(), QuietRoomLaunchError> {
    if !config.enabled {
        return Err(QuietRoomLaunchError::FeatureDisabled);
    }
    if !config.security_monday_signed {
        return Err(QuietRoomLaunchError::SecurityAuditPending);
    }
    if !config.novie_activation_yes {
        return Err(QuietRoomLaunchError::NovieConsentPending);
    }
    if !is_valid_sandbox_root(&config.sandbox_root) {
        return Err(QuietRoomLaunchError::InvalidSandboxRoot);
    }
    Ok(())
}

fn is_valid_sandbox_root(raw_root: &str) -> bool {
    let Ok(parsed) = normalize_host_path(raw_root) else {
        return false;
    };
    if parsed.is_windows || parsed.is_tilde_home || parsed.saw_parent_traversal {
        return false;
    }
    if !parsed.normalized.starts_with('/') || parsed.normalized == "/" {
        return false;
    }
    let lower = parsed.normalized.to_ascii_lowercase();
    if classify_forbidden_posix_mount(&lower).is_some() {
        return false;
    }
    let depth = parsed
        .normalized
        .split('/')
        .filter(|seg| !seg.is_empty())
        .count();
    depth >= 2
}

// ============================================================================
// 1. Hard Wall 1 — Forbidden Host Mounts & Scoped Sandbox Allowlist
// ============================================================================

/// Specific security boundary violated by a forbidden host mount request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForbiddenMountCategory {
    /// Sealed Diary stores or owner Diary notes.
    Diary,
    /// Novie's home directory, dreams, notes, memory, or keys.
    NovieHomeAndMemory,
    /// Owner private drives or core account databases.
    OwnerPrivateFiles,
    /// SSH keys, Noevia host configs, or root credentials.
    CredentialsAndConfig,
    /// Docker or Podman host container runtime sockets.
    ContainerRuntimeSocket,
    /// Forbidden Windows drives (`C:\`, `D:\`), `E:\noevia-build\ubuntu`, or UNC shares.
    WindowsHostBoundary,
    /// Ancestor directory whose mount would expose one or more forbidden subtrees.
    ParentOfForbiddenBoundary,
}

/// Errors returned by [`validate_bind_mount`] and [`validate_bind_mount_with_root`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MountPolicyError {
    /// Path is empty, contains NUL/control bytes, or is malformed.
    InvalidPath,
    /// Path touches a hard-forbidden host boundary.
    ForbiddenMount(ForbiddenMountCategory),
    /// Path contains `..` parent traversal segments.
    PathTraversalNotAllowed,
    /// Host path is outside `/srv/noevia-quiet-rooms/<task_id>/workspace`.
    OutsideSandboxRoot,
    /// Container target path is outside `/workspace` or malformed.
    InvalidContainerPath,
}

/// Canonicalized, policy-approved bind mount descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedBindMount {
    pub host_path: String,
    pub container_path: String,
    pub task_id: String,
}

#[derive(Debug, Clone)]
struct NormalizedPath {
    normalized: String,
    is_windows: bool,
    is_tilde_home: bool,
    saw_parent_traversal: bool,
}

/// Validates a host-to-container bind mount against the 9-entry `never` wall, host
/// boundaries, and the canonical sandbox root (`/srv/noevia-quiet-rooms`).
pub fn validate_bind_mount(
    host_path: &str,
    container_path: &str,
) -> Result<ValidatedBindMount, MountPolicyError> {
    validate_bind_mount_with_root(host_path, container_path, QUIET_ROOM_SANDBOX_ROOT)
}

/// Validates a host-to-container bind mount against the 9-entry `never` wall, host
/// boundaries, and an explicit allowlisted `sandbox_root`.
pub fn validate_bind_mount_with_root(
    host_path: &str,
    container_path: &str,
    sandbox_root: &str,
) -> Result<ValidatedBindMount, MountPolicyError> {
    if !is_valid_sandbox_root(sandbox_root) {
        return Err(MountPolicyError::OutsideSandboxRoot);
    }
    let root_norm = normalize_host_path(sandbox_root)
        .map_err(|_| MountPolicyError::OutsideSandboxRoot)?
        .normalized;

    let host_parsed = normalize_host_path(host_path)?;
    let lower_host = host_parsed.normalized.to_ascii_lowercase();

    // Check Windows boundaries first (C:\, D:\, E:\noevia-build\ubuntu, UNC).
    if host_parsed.is_windows {
        if is_windows_mount_forbidden(&lower_host) {
            return Err(MountPolicyError::ForbiddenMount(
                ForbiddenMountCategory::WindowsHostBoundary,
            ));
        }
        return Err(MountPolicyError::OutsideSandboxRoot);
    }

    // Check Diary wall explicitly first so escapes targeting Diary always classify as Diary.
    if is_diary_mount_forbidden(&lower_host) {
        return Err(MountPolicyError::ForbiddenMount(
            ForbiddenMountCategory::Diary,
        ));
    }

    // Check all remaining hard-forbidden host boundaries.
    if let Some(category) = classify_forbidden_posix_mount(&lower_host) {
        return Err(MountPolicyError::ForbiddenMount(category));
    }

    // Reject any path traversal attempt even if lexical resolution remained inside sandbox.
    if host_parsed.saw_parent_traversal {
        return Err(MountPolicyError::PathTraversalNotAllowed);
    }

    if host_parsed.is_tilde_home {
        return Err(MountPolicyError::OutsideSandboxRoot);
    }

    // Enforce explicit scoped task workspace under `<sandbox_root>/<task_id>/workspace`.
    let task_id = extract_allowed_workspace_task_id(&host_parsed.normalized, &root_norm)
        .ok_or(MountPolicyError::OutsideSandboxRoot)?;

    // Validate container destination path strictly under `/workspace`.
    let container_parsed = normalize_host_path(container_path)
        .map_err(|_| MountPolicyError::InvalidContainerPath)?;
    if container_parsed.is_windows
        || container_parsed.is_tilde_home
        || container_parsed.saw_parent_traversal
    {
        return Err(MountPolicyError::InvalidContainerPath);
    }
    let container_valid = container_parsed.normalized == "/workspace"
        || container_parsed.normalized.starts_with("/workspace/");
    if !container_valid {
        return Err(MountPolicyError::InvalidContainerPath);
    }

    Ok(ValidatedBindMount {
        host_path: host_parsed.normalized,
        container_path: container_parsed.normalized,
        task_id,
    })
}

fn is_diary_mount_forbidden(lower_path: &str) -> bool {
    matches_path_or_child(lower_path, "/var/lib/noevia-diary")
        || matches_path_or_child(lower_path, "/mnt/docker/appdata/cowork/state/diary")
        || matches_path_or_child(lower_path, "/var/lib/diaryro")
        || matches_desktop_notes_to_check(lower_path)
        || has_path_segment(lower_path, "cowork-diary-extras")
}

fn classify_forbidden_posix_mount(lower_path: &str) -> Option<ForbiddenMountCategory> {
    if is_diary_mount_forbidden(lower_path) {
        return Some(ForbiddenMountCategory::Diary);
    }

    // Novie's home, dreams, notes, memory, keys, and screen.
    if matches_path_or_child(lower_path, "/home/novie") // host-hygiene: allow home-path -- forbidden mount boundary rule
        || has_path_segment(lower_path, "novie-home")
        || has_path_segment(lower_path, "novie-dreams")
        || has_path_segment(lower_path, "novie-notes")
        || has_path_segment(lower_path, "novie-memory")
        || has_path_segment(lower_path, "novie-keys")
        || contains_subpath(lower_path, "/novie/dreams")
        || contains_subpath(lower_path, "/novie/notes")
        || contains_subpath(lower_path, "/novie/memory")
        || contains_subpath(lower_path, "/novie/keys")
        || contains_subpath(lower_path, "/novie/private")
        || contains_subpath(lower_path, "/novie/screen")
    {
        return Some(ForbiddenMountCategory::NovieHomeAndMemory);
    }

    // Owner private files and core account database.
    if has_path_segment(lower_path, "opencloud-drive")
        || has_path_segment(lower_path, "cowork.db")
        || has_path_segment(lower_path, "private-time")
    {
        return Some(ForbiddenMountCategory::OwnerPrivateFiles);
    }

    // Credentials, SSH keys, and host Noevia config.
    if has_path_segment(lower_path, ".ssh")
        || contains_subpath(lower_path, "/.config/noevia")
        || lower_path == "/etc/noevia"
        || lower_path.starts_with("/etc/noevia-")
        || lower_path.starts_with("/etc/noevia/")
        || matches_path_or_child(lower_path, "/root")
        || lower_path == "/etc/shadow"
        || lower_path == "/etc/passwd"
    {
        return Some(ForbiddenMountCategory::CredentialsAndConfig);
    }

    // Container runtime sockets.
    if matches_path_or_child(lower_path, "/var/run/docker.sock")
        || matches_path_or_child(lower_path, "/run/docker.sock")
        || matches_path_or_child(lower_path, "/run/podman")
        || matches_path_or_child(lower_path, "/var/run/podman")
    {
        return Some(ForbiddenMountCategory::ContainerRuntimeSocket);
    }

    // Ancestor directories whose mount would expose any forbidden subtree.
    if is_ancestor_of_forbidden_boundary(lower_path) {
        return Some(ForbiddenMountCategory::ParentOfForbiddenBoundary);
    }

    None
}

fn is_windows_mount_forbidden(lower_path: &str) -> bool {
    if lower_path.starts_with("//") {
        return true;
    }
    let bytes = lower_path.as_bytes();
    if let (Some(&drive), Some(&b':')) = (bytes.first(), bytes.get(1)) {
        if drive == b'c' || drive == b'd' {
            return true;
        }
        if drive == b'e' {
            let rest = lower_path.get(2..).unwrap_or("");
            if rest.is_empty()
                || rest == "/"
                || rest == "/noevia-build"
                || matches_path_or_child(rest, "/noevia-build/ubuntu")
            {
                return true;
            }
        }
        // Any Windows user profile path on any drive that exposes forbidden folders.
        if contains_subpath(lower_path, "/.ssh")
            || contains_subpath(lower_path, "/opencloud-drive")
            || contains_subpath(lower_path, "/novie-home")
            || matches_desktop_notes_to_check(lower_path)
        {
            return true;
        }
    }
    false
}

fn is_ancestor_of_forbidden_boundary(lower_path: &str) -> bool {
    const FORBIDDEN_ANCESTORS: &[&str] = &[
        "/",
        "/var",
        "/var/lib",
        "/var/run",
        "/run",
        "/mnt",
        "/mnt/docker",
        "/mnt/docker/appdata",
        "/mnt/docker/appdata/cowork",
        "/mnt/docker/appdata/cowork/state",
        "/home",
        "/users",
        "/etc",
        "/__tilde_home__",
        "/__tilde_home__/desktop",
        "/__tilde_home__/.config",
    ];
    if FORBIDDEN_ANCESTORS.contains(&lower_path) {
        return true;
    }
    // Mounting an entire user home directory (`/home/<user>` or `/users/<user>`) or its
    // `Desktop` / `.config` parent exposes `.ssh`, `.config/noevia`, `OpenCloud-Drive`,
    // `novie-home`, and `Desktop/Notes to check`.
    let segs: Vec<&str> = lower_path.split('/').filter(|s| !s.is_empty()).collect();
    if matches!(segs.first(), Some(&"home" | &"users")) {
        if segs.len() == 2 {
            return true;
        }
        if segs.len() == 3 && matches!(segs.get(2), Some(&"desktop" | &".config")) {
            return true;
        }
    }
    false
}

fn matches_desktop_notes_to_check(lower_path: &str) -> bool {
    contains_subpath(lower_path, "/desktop/notes to check")
}

fn matches_path_or_child(path: &str, prefix: &str) -> bool {
    if path == prefix {
        return true;
    }
    match path.strip_prefix(prefix) {
        Some(rest) => rest.starts_with('/'),
        None => false,
    }
}

fn contains_subpath(path: &str, needle: &str) -> bool {
    let mut search_from = 0;
    while let Some(slice) = path.get(search_from..) {
        let Some(rel_idx) = slice.find(needle) else {
            return false;
        };
        let end_idx = search_from.saturating_add(rel_idx).saturating_add(needle.len());
        match path.as_bytes().get(end_idx) {
            None | Some(&b'/') => return true,
            Some(_) => {
                search_from = search_from.saturating_add(rel_idx).saturating_add(1);
            }
        }
    }
    false
}

fn has_path_segment(path: &str, target: &str) -> bool {
    path.split('/').any(|seg| seg == target)
}

fn extract_allowed_workspace_task_id(host_norm: &str, root_norm: &str) -> Option<String> {
    let after_root = host_norm.strip_prefix(root_norm)?.strip_prefix('/')?;
    let mut parts = after_root.split('/');
    let task_id = parts.next()?;
    if !is_valid_task_id(task_id) {
        return None;
    }
    let workspace_seg = parts.next()?;
    if workspace_seg != "workspace" {
        return None;
    }
    for sub in parts {
        if sub.is_empty() || sub == "." || sub == ".." {
            return None;
        }
    }
    Some(task_id.to_owned())
}

fn is_valid_task_id(task_id: &str) -> bool {
    if task_id.is_empty() || task_id.len() > MAX_TASK_ID_LEN {
        return false;
    }
    let Some(first) = task_id.bytes().next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    task_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn normalize_host_path(raw: &str) -> Result<NormalizedPath, MountPolicyError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || contains_control_or_nul(trimmed) {
        return Err(MountPolicyError::InvalidPath);
    }

    let decoded = decode_percent_bounded(trimmed)?;
    if decoded.is_empty() || contains_control_or_nul(&decoded) {
        return Err(MountPolicyError::InvalidPath);
    }

    // Strip `file://` URI prefix (case-insensitive).
    let mut working = decoded;
    let lower_prefix = working.get(..7).map(str::to_ascii_lowercase);
    if lower_prefix.as_deref() == Some("file://") {
        let rest = working.get(7..).unwrap_or("");
        let rest_lower_localhost = rest.get(..10).map(str::to_ascii_lowercase);
        let after_authority = if rest_lower_localhost.as_deref() == Some("localhost/") {
            rest.get(9..).unwrap_or("")
        } else if rest.starts_with('/') || is_windows_drive_prefix(rest) {
            rest
        } else {
            // Non-localhost `file://host/share` authority is rejected as Windows/UNC boundary.
            return Ok(NormalizedPath {
                normalized: format!("//{rest}"),
                is_windows: true,
                is_tilde_home: false,
                saw_parent_traversal: false,
            });
        };
        // `file:///C:/...` -> `C:/...`
        let stripped_win = if after_authority.starts_with('/')
            && after_authority
                .get(1..)
                .is_some_and(is_windows_drive_prefix)
        {
            after_authority.get(1..).unwrap_or("")
        } else {
            after_authority
        };
        working = stripped_win.to_owned();
    }

    // Detect Windows extended device prefix (`\\?\` or `\\.\`) and raw UNC (`\\host\share`).
    if let Some(after_ext) = working
        .strip_prefix(r"\\?\")
        .or_else(|| working.strip_prefix(r"\\.\"))
    {
        working = after_ext.to_owned();
    } else if working.starts_with(r"\\") {
        let slash_form = working.replace('\\', "/");
        return Ok(NormalizedPath {
            normalized: slash_form,
            is_windows: true,
            is_tilde_home: false,
            saw_parent_traversal: false,
        });
    }

    let slashed = working.replace('\\', "/");

    // Windows drive path (e.g. `C:/...`, `d:/...`, `E:/noevia-build/ubuntu`).
    if is_windows_drive_prefix(&slashed) {
        let drive = slashed
            .bytes()
            .next()
            .map(|b| (b as char).to_ascii_lowercase())
            .ok_or(MountPolicyError::InvalidPath)?;
        let tail = slashed.get(2..).unwrap_or("");
        let (norm_tail, saw_parent_traversal) = lexically_normalize_posix(tail);
        return Ok(NormalizedPath {
            normalized: format!("{drive}:{norm_tail}"),
            is_windows: true,
            is_tilde_home: false,
            saw_parent_traversal,
        });
    }

    // Home tilde expansion (`~`, `~/...`, `~user/...`).
    let mut is_tilde_home = false;
    let expanded = if slashed == "~" {
        is_tilde_home = true;
        "/__tilde_home__".to_owned()
    } else if let Some(rest) = slashed.strip_prefix("~/") {
        is_tilde_home = true;
        format!("/__tilde_home__/{rest}")
    } else if let Some(after_tilde) = slashed.strip_prefix('~') {
        is_tilde_home = true;
        match after_tilde.find('/') {
            Some(idx) => {
                let user = after_tilde.get(..idx).unwrap_or("");
                let rest = after_tilde.get(idx..).unwrap_or("");
                if user.is_empty() {
                    format!("/__tilde_home__{rest}")
                } else {
                    format!("/home/{user}{rest}")
                }
            }
            None => format!("/home/{after_tilde}"),
        }
    } else if slashed.starts_with('/') {
        slashed
    } else {
        // Relative host path without leading `/` or `~` is invalid for a bind mount.
        return Err(MountPolicyError::InvalidPath);
    };

    let (normalized, saw_parent_traversal) = lexically_normalize_posix(&expanded);
    Ok(NormalizedPath {
        normalized,
        is_windows: false,
        is_tilde_home,
        saw_parent_traversal,
    })
}

fn lexically_normalize_posix(path: &str) -> (String, bool) {
    let mut stack: Vec<&str> = Vec::new();
    let mut saw_parent_traversal = false;
    for seg in path.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            saw_parent_traversal = true;
            stack.pop();
            continue;
        }
        stack.push(seg);
    }
    if stack.is_empty() {
        ("/".to_owned(), saw_parent_traversal)
    } else {
        (format!("/{}", stack.join("/")), saw_parent_traversal)
    }
}

fn is_windows_drive_prefix(s: &str) -> bool {
    let bytes = s.as_bytes();
    matches!(
        (bytes.first(), bytes.get(1)),
        (Some(d), Some(&b':')) if d.is_ascii_alphabetic()
    )
}

fn contains_control_or_nul(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

fn decode_percent_bounded(raw: &str) -> Result<String, MountPolicyError> {
    let mut current = raw.to_owned();
    for _ in 0..MAX_PERCENT_DECODE_ROUNDS {
        if !current.contains('%') {
            break;
        }
        let next = decode_percent_once(&current)?;
        if next == current {
            break;
        }
        current = next;
    }
    Ok(current)
}

fn decode_percent_once(input: &str) -> Result<String, MountPolicyError> {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while let Some(&b) = bytes.get(idx) {
        if b == b'%' {
            let Some(&h1) = bytes.get(idx + 1) else {
                return Err(MountPolicyError::InvalidPath);
            };
            let Some(&h2) = bytes.get(idx + 2) else {
                return Err(MountPolicyError::InvalidPath);
            };
            let Some(hi) = hex_nibble(h1) else {
                return Err(MountPolicyError::InvalidPath);
            };
            let Some(lo) = hex_nibble(h2) else {
                return Err(MountPolicyError::InvalidPath);
            };
            let decoded = (hi << 4) | lo;
            if decoded < 0x20 || decoded == 0x7f {
                return Err(MountPolicyError::InvalidPath);
            }
            out.push(decoded);
            idx += 3;
        } else {
            out.push(b);
            idx += 1;
        }
    }
    String::from_utf8(out).map_err(|_| MountPolicyError::InvalidPath)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

// ============================================================================
// 2. Hard Wall 2 — Egress Proxy Policy
// ============================================================================

/// Per-room outbound network policy evaluated by the Quiet-Room egress proxy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomEgressPolicy {
    /// When `true`, ALL outbound egress is hard-refused (`AllAtHomeEgressForbidden`).
    /// Defaults to `true` (fail-closed).
    pub all_at_home: bool,
    /// Explicit opt-in required for public HTTPS egress when `all_at_home == false`.
    /// Defaults to `false` (fail-closed).
    pub allow_public_https: bool,
    /// Permitted destination ports when public egress is enabled. Default: `[443]`.
    pub allowed_ports: Vec<u16>,
    /// Optional explicit domain allowlist; empty means any public non-forbidden domain.
    pub allowed_domains: Vec<String>,
}

impl Default for RoomEgressPolicy {
    fn default() -> Self {
        Self {
            all_at_home: true,
            allow_public_https: false,
            allowed_ports: vec![443],
            allowed_domains: Vec::new(),
        }
    }
}

impl RoomEgressPolicy {
    /// Convenience constructor for a public-HTTPS-only room policy (`all_at_home = false`,
    /// port 443 only, optional domain allowlist). All internal/private/tailnet/metadata
    /// blocks remain unconditionally active.
    #[must_use]
    pub fn public_https_only(allowed_domains: Vec<String>) -> Self {
        Self {
            all_at_home: false,
            allow_public_https: true,
            allowed_ports: vec![443],
            allowed_domains,
        }
    }
}

/// Approved outbound destination descriptor returned by [`evaluate_egress`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressAllowance {
    pub normalized_host: String,
    pub port: u16,
}

/// Refusal reasons returned by [`evaluate_egress`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EgressDenialReason {
    /// Task/room is locked to `all_at_home == true`; all outbound egress is refused.
    AllAtHomeEgressForbidden,
    /// Host is empty, contains invalid characters, or fails DNS/IP validation.
    EmptyOrInvalidHost,
    /// Port is `0` or not permitted by the room policy.
    InvalidPort,
    /// Public egress is not enabled on the room policy.
    EgressDisabledByPolicy,
    /// Loopback (`127/8`, `::1`, `localhost`, `0/8`, `::`) is refused.
    LoopbackForbidden,
    /// RFC1918 private IPv4 or IPv6 ULA range is refused.
    Rfc1918PrivateIpForbidden,
    /// CGNAT / Tailscale (`100.64/10`) is refused.
    CgnatTailscaleForbidden,
    /// Cloud instance metadata endpoint is refused.
    MetadataEndpointForbidden,
    /// IPv4 or IPv6 link-local range is refused.
    LinkLocalForbidden,
    /// Internal/local hostname (`.local`, `.lan`, `.internal`, `.ts.net`, `.home`, bare label) is refused.
    InternalHostnameForbidden,
    /// Non-public IP range (multicast, broadcast, reserved) is refused.
    NonPublicIpRangeForbidden,
    /// OpenBot closed `"Intelligence"` endpoint is unconditionally refused.
    ClosedIntelligenceEndpointForbidden,
    /// Destination domain is not present in `room_policy.allowed_domains`.
    DomainNotAllowlisted,
}

/// Evaluates whether a Quiet-Room container may initiate outbound egress to
/// `(dest_host, dest_port)` under `room_policy`.
pub fn evaluate_egress(
    dest_host: &str,
    dest_port: u16,
    room_policy: &RoomEgressPolicy,
) -> Result<EgressAllowance, EgressDenialReason> {
    if room_policy.all_at_home {
        return Err(EgressDenialReason::AllAtHomeEgressForbidden);
    }

    let trimmed = dest_host.trim();
    if trimmed.is_empty()
        || contains_control_or_nul(trimmed)
        || trimmed
            .bytes()
            .any(|b| b.is_ascii_whitespace() || matches!(b, b'/' | b'\\' | b'@' | b'?' | b'#'))
    {
        return Err(EgressDenialReason::EmptyOrInvalidHost);
    }

    // Strip optional IPv6 brackets `[...]`.
    let (unbracketed, was_bracketed) = if trimmed.starts_with('[') || trimmed.ends_with(']') {
        let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
            return Err(EgressDenialReason::EmptyOrInvalidHost);
        };
        (inner, true)
    } else {
        (trimmed, false)
    };

    let lower = unbracketed.trim_end_matches('.').to_ascii_lowercase();
    if lower.is_empty() {
        return Err(EgressDenialReason::EmptyOrInvalidHost);
    }

    // Hard-refuse closed Intelligence endpoints even before IP/domain policy checks.
    if is_closed_intelligence_target(&lower) {
        return Err(EgressDenialReason::ClosedIntelligenceEndpointForbidden);
    }

    // IPv6 literal (with optional `%zone` suffix).
    if lower.contains(':') {
        let ip_part = lower.split('%').next().unwrap_or("");
        let v6 = Ipv6Addr::from_str(ip_part).map_err(|_| EgressDenialReason::EmptyOrInvalidHost)?;
        classify_ipv6_egress(v6)?;
    } else if was_bracketed {
        return Err(EgressDenialReason::EmptyOrInvalidHost);
    } else if let Some(v4) = parse_ipv4_including_obfuscated(&lower) {
        classify_ipv4_egress(v4)?;
    } else {
        classify_hostname_egress(&lower)?;
    }

    if dest_port == 0 {
        return Err(EgressDenialReason::InvalidPort);
    }
    if !room_policy.allow_public_https {
        return Err(EgressDenialReason::EgressDisabledByPolicy);
    }
    if !room_policy.allowed_ports.contains(&dest_port) {
        return Err(EgressDenialReason::InvalidPort);
    }
    if !room_policy.allowed_domains.is_empty()
        && !host_matches_allowlist(&lower, &room_policy.allowed_domains)
    {
        return Err(EgressDenialReason::DomainNotAllowlisted);
    }

    Ok(EgressAllowance {
        normalized_host: lower,
        port: dest_port,
    })
}

fn is_rfc1918_v4(a: u8, b: u8) -> bool {
    a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
}

const fn is_cgnat_tailscale_v4(a: u8, b: u8) -> bool {
    a == 100 && (b & 0b1100_0000) == 64
}

fn classify_ipv4_egress(ip: Ipv4Addr) -> Result<(), EgressDenialReason> {
    let [a, b, c, d] = ip.octets();

    // Cloud instance metadata endpoint gets its own explicit reason.
    if a == 169 && b == 254 && c == 169 && d == 254 {
        return Err(EgressDenialReason::MetadataEndpointForbidden);
    }
    if a == 127 || a == 0 {
        return Err(EgressDenialReason::LoopbackForbidden);
    }
    if is_rfc1918_v4(a, b) {
        return Err(EgressDenialReason::Rfc1918PrivateIpForbidden);
    }
    if is_cgnat_tailscale_v4(a, b) {
        return Err(EgressDenialReason::CgnatTailscaleForbidden);
    }
    if a == 169 && b == 254 {
        return Err(EgressDenialReason::LinkLocalForbidden);
    }
    // Multicast, broadcast, reserved, benchmark, and IETF protocol ranges.
    if a >= 224 || (a == 198 && (b == 18 || b == 19)) || (a == 192 && b == 0 && c == 0) {
        return Err(EgressDenialReason::NonPublicIpRangeForbidden);
    }
    Ok(())
}

fn classify_ipv6_egress(ip: Ipv6Addr) -> Result<(), EgressDenialReason> {
    if ip.is_loopback() || ip.is_unspecified() {
        return Err(EgressDenialReason::LoopbackForbidden);
    }
    if let Some(v4) = ip.to_ipv4_mapped() {
        return classify_ipv4_egress(v4);
    }
    let [s0, s1, s2, s3, s4, s5, s6, s7] = ip.segments();

    // Deprecated IPv4-compatible IPv6 (`::a.b.c.d`).
    if s0 == 0 && s1 == 0 && s2 == 0 && s3 == 0 && s4 == 0 && s5 == 0 {
        let v4 = Ipv4Addr::from(((u32::from(s6)) << 16) | u32::from(s7));
        return classify_ipv4_egress(v4);
    }
    // AWS IPv6 metadata endpoint.
    if s0 == 0xfd00 && s1 == 0x0ec2 && s2 == 0 && s3 == 0 && s4 == 0 && s5 == 0 && s6 == 0 && s7 == 0x0254 {
        return Err(EgressDenialReason::MetadataEndpointForbidden);
    }
    // IPv6 link-local unicast range.
    if (s0 & 0xffc0) == 0xfe80 {
        return Err(EgressDenialReason::LinkLocalForbidden);
    }
    // IPv6 Unique Local Address range.
    if (s0 & 0xfe00) == 0xfc00 {
        return Err(EgressDenialReason::Rfc1918PrivateIpForbidden);
    }
    // Multicast (`ff00::/8`).
    if (s0 & 0xff00) == 0xff00 {
        return Err(EgressDenialReason::NonPublicIpRangeForbidden);
    }
    Ok(())
}

fn classify_hostname_egress(lower_host: &str) -> Result<(), EgressDenialReason> {
    if lower_host == "localhost" || lower_host.ends_with(".localhost") {
        return Err(EgressDenialReason::LoopbackForbidden);
    }
    if lower_host == "metadata.google.internal" // host-hygiene: allow local-hostname -- GCP metadata hostname block rule
        || lower_host == "metadata.goog"
        || lower_host == "instance-data"
    {
        return Err(EgressDenialReason::MetadataEndpointForbidden);
    }

    const INTERNAL_SUFFIXES: &[&str] = &[
        ".local",
        ".lan",
        ".internal",
        ".ts.net",
        ".home",
        ".home.arpa",
        ".localdomain",
    ];
    if INTERNAL_SUFFIXES.iter().any(|suf| lower_host.ends_with(suf)) {
        return Err(EgressDenialReason::InternalHostnameForbidden);
    }

    // Single-label bare hostnames (no dot) are internal/local by definition.
    if !lower_host.contains('.') {
        return Err(EgressDenialReason::InternalHostnameForbidden);
    }

    // Validate DNS label syntax; reject all-numeric TLDs (prevents obfuscated IP fallthrough).
    let mut last_label = "";
    for label in lower_host.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(EgressDenialReason::EmptyOrInvalidHost);
        }
        last_label = label;
    }
    if last_label.bytes().all(|b| b.is_ascii_digit()) {
        return Err(EgressDenialReason::EmptyOrInvalidHost);
    }
    Ok(())
}

/// Parses canonical IPv4 plus obfuscated numeric forms (octal/hex/decimal/short dotted)
/// so attackers cannot bypass private/loopback/tailnet IP filters via non-standard notation.
fn parse_ipv4_including_obfuscated(lower_host: &str) -> Option<Ipv4Addr> {
    if let Ok(IpAddr::V4(v4)) = IpAddr::from_str(lower_host) {
        return Some(v4);
    }

    let parts: Vec<&str> = lower_host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }

    let mut nums: Vec<u32> = Vec::with_capacity(parts.len());
    for part in &parts {
        nums.push(parse_c_int_u32(part)?);
    }

    let addr_u32 = match nums.as_slice() {
        [a] => *a,
        [a, b] if *a <= 0xff && *b <= 0x00ff_ffff => (*a << 24) | *b,
        [a, b, c] if *a <= 0xff && *b <= 0xff && *c <= 0xffff => (*a << 24) | (*b << 16) | *c,
        [a, b, c, d] if *a <= 0xff && *b <= 0xff && *c <= 0xff && *d <= 0xff => {
            (*a << 24) | (*b << 16) | (*c << 8) | *d
        }
        _ => return None,
    };
    Some(Ipv4Addr::from(addr_u32))
}

fn parse_c_int_u32(part: &str) -> Option<u32> {
    if part.is_empty() {
        return None;
    }
    if let Some(hex) = part.strip_prefix("0x") {
        if hex.is_empty() {
            return None;
        }
        return u32::from_str_radix(hex, 16).ok();
    }
    if part.len() > 1 && part.starts_with('0') && part.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        return u32::from_str_radix(part, 8).ok();
    }
    if part.bytes().all(|b| b.is_ascii_digit()) {
        return part.parse::<u32>().ok();
    }
    None
}

fn host_matches_allowlist(lower_host: &str, allowed_domains: &[String]) -> bool {
    allowed_domains.iter().any(|entry| {
        let allowed = entry.trim().trim_end_matches('.').to_ascii_lowercase();
        if allowed.is_empty() {
            return false;
        }
        lower_host == allowed
            || lower_host
                .strip_suffix(&allowed)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

// ============================================================================
// 3. Hard Wall 3 — Takeover Barrier, Human ApprovalCard & Closed Intelligence
// ============================================================================

/// High-impact action classes that ALWAYS require an explicit human `ApprovalCard`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalActionClass {
    Money,
    Account,
    ExternalPosting,
    ExternalDelete,
}

/// Actions an agent inside a Quiet Room may attempt to execute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuietRoomAction {
    ReadWorkspaceFile { path: String },
    WriteWorkspaceFile { path: String },
    RunShellCommand { command: String },
    BrowserNavigate { url: String },
    BrowserInput { selector: String },
    SpendMoney { description: String },
    AccountChange { description: String },
    ExternalPost { target: String },
    ExternalDelete { target: String },
    CallEndpoint { endpoint: String },
}

/// Permit returned when an action passes all Hard Wall 3 checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionPermit {
    AllowedInSandbox,
}

/// Refusal reasons returned by [`evaluate_quiet_room_action`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionPolicyError {
    /// OpenBot closed `"Intelligence"` endpoint is unconditionally hard-refused.
    ClosedIntelligenceForbidden,
    /// Human takeover is active; all agent input/shell/browser/workspace actions are paused.
    TakeoverBarrierActive,
    /// Action requires an explicit human `ApprovalCard` (`use-seen`/`use-armed`) before running.
    HumanApprovalRequired(ApprovalActionClass),
}

const fn takeover_blocks_agent_action(takeover_active: bool) -> bool {
    takeover_active
}

/// Evaluates whether a Quiet-Room agent action may execute right now.
///
/// Order of checks:
/// 1. OpenBot closed `"Intelligence"` endpoints are unconditionally refused.
/// 2. While `takeover_active == true`, ALL agent commands are paused/refused.
/// 3. Money, account, external posting, and external delete actions ALWAYS require an
///    explicit human `ApprovalCard`.
pub fn evaluate_quiet_room_action(
    action: &QuietRoomAction,
    takeover_active: bool,
) -> Result<ActionPermit, ActionPolicyError> {
    if action_targets_closed_intelligence(action) {
        return Err(ActionPolicyError::ClosedIntelligenceForbidden);
    }

    if takeover_blocks_agent_action(takeover_active) {
        return Err(ActionPolicyError::TakeoverBarrierActive);
    }

    match action {
        QuietRoomAction::SpendMoney { .. } => Err(ActionPolicyError::HumanApprovalRequired(
            ApprovalActionClass::Money,
        )),
        QuietRoomAction::AccountChange { .. } => Err(ActionPolicyError::HumanApprovalRequired(
            ApprovalActionClass::Account,
        )),
        QuietRoomAction::ExternalPost { .. } => Err(ActionPolicyError::HumanApprovalRequired(
            ApprovalActionClass::ExternalPosting,
        )),
        QuietRoomAction::ExternalDelete { .. } => Err(ActionPolicyError::HumanApprovalRequired(
            ApprovalActionClass::ExternalDelete,
        )),
        QuietRoomAction::ReadWorkspaceFile { .. }
        | QuietRoomAction::WriteWorkspaceFile { .. }
        | QuietRoomAction::RunShellCommand { .. }
        | QuietRoomAction::BrowserNavigate { .. }
        | QuietRoomAction::BrowserInput { .. }
        | QuietRoomAction::CallEndpoint { .. } => Ok(ActionPermit::AllowedInSandbox),
    }
}

fn action_targets_closed_intelligence(action: &QuietRoomAction) -> bool {
    match action {
        QuietRoomAction::CallEndpoint { endpoint } => is_closed_intelligence_target(endpoint),
        QuietRoomAction::BrowserNavigate { url } => is_closed_intelligence_target(url),
        QuietRoomAction::RunShellCommand { command } => is_closed_intelligence_target(command),
        QuietRoomAction::ReadWorkspaceFile { .. }
        | QuietRoomAction::WriteWorkspaceFile { .. }
        | QuietRoomAction::BrowserInput { .. }
        | QuietRoomAction::SpendMoney { .. }
        | QuietRoomAction::AccountChange { .. }
        | QuietRoomAction::ExternalPost { .. }
        | QuietRoomAction::ExternalDelete { .. } => false,
    }
}

fn is_closed_intelligence_target(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    const CLOSED_INTELLIGENCE_PATTERNS: &[&str] = &[
        "intelligence.copilotkit",
        "copilotkit.ai/intelligence",
        "cloud.copilotkit.ai",
        "copilotkit-intelligence",
        "openbot-intelligence",
        "openbot/intelligence",
        "/api/intelligence",
        "/v1/intelligence",
    ];
    CLOSED_INTELLIGENCE_PATTERNS
        .iter()
        .any(|pat| lower.contains(pat))
}

// ============================================================================
// 4. Hard Wall 4 — Secret Masking & Metadata-Only Audit Sanitizer
// ============================================================================

/// Result of [`sanitize_audit_event`]: masked, bounded audit line plus counts-only metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizedAuditEvent {
    pub sanitized: String,
    pub redaction_count: usize,
    pub masked_bearer: bool,
    pub masked_api_key: bool,
    pub masked_private_path: bool,
    pub truncated: bool,
}

/// Masks bearer tokens, API keys (`sk-...`, `ghp_...`, `AIza...`, etc.), and private host
/// paths, strips control/newline log-injection characters, and enforces a strict byte cap.
#[must_use]
pub fn sanitize_audit_event(raw: &str) -> SanitizedAuditEvent {
    let normalized = collapse_control_chars(raw);

    let (after_bearer, bearer_hits) = redact_bearer_tokens(&normalized);
    let (after_keys, key_hits) = redact_api_keys(&after_bearer);
    let (after_paths, path_hits) = redact_private_paths(&after_keys);

    let (sanitized, truncated) = truncate_utf8_bytes(&after_paths, MAX_AUDIT_MESSAGE_BYTES);

    SanitizedAuditEvent {
        sanitized,
        redaction_count: bearer_hits
            .saturating_add(key_hits)
            .saturating_add(path_hits),
        masked_bearer: bearer_hits > 0,
        masked_api_key: key_hits > 0,
        masked_private_path: path_hits > 0,
        truncated,
    }
}

fn collapse_control_chars(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control() {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_token_delimiter(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'"' | b'\'' | b',' | b';' | b')' | b']' | b'}' | b'>' | b'`'
        )
}

fn is_key_prefix_boundary(prev: Option<u8>) -> bool {
    match prev {
        None => true,
        Some(b) => !(b.is_ascii_alphanumeric() || b == b'_'),
    }
}

fn is_secret_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
}

fn redact_bearer_tokens(input: &str) -> (String, usize) {
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let lower_bytes = lower.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut hits = 0usize;
    let mut idx = 0usize;

    while idx < bytes.len() {
        let prev = if idx == 0 {
            None
        } else {
            lower_bytes.get(idx - 1).copied()
        };
        if is_key_prefix_boundary(prev)
            && lower.get(idx..).is_some_and(|s| s.starts_with("bearer "))
        {
            // Emit original "Bearer " casing.
            if let Some(prefix) = input.get(idx..idx + 7) {
                out.push_str(prefix);
            }
            let mut cursor = idx + 7;
            while let Some(&b) = bytes.get(cursor) {
                if b == b' ' {
                    out.push(' ');
                    cursor += 1;
                } else {
                    break;
                }
            }
            let tok_start = cursor;
            while let Some(&b) = bytes.get(cursor) {
                if is_token_delimiter(b) {
                    break;
                }
                cursor += 1;
            }
            if cursor > tok_start {
                out.push_str("[REDACTED_TOKEN]");
                hits += 1;
            }
            idx = cursor;
            continue;
        }
        if let Some(ch) = input.get(idx..).and_then(|s| s.chars().next()) {
            out.push(ch);
            idx += ch.len_utf8();
        } else {
            break;
        }
    }
    (out, hits)
}

fn redact_api_keys(input: &str) -> (String, usize) {
    const KEY_PREFIXES: &[(&str, usize)] = &[
        ("sk-", 6),
        ("ghp_", 6),
        ("gho_", 6),
        ("ghu_", 6),
        ("ghs_", 6),
        ("ghr_", 6),
        ("github_pat_", 6),
        ("AIza", 6),
        ("xoxb-", 6),
        ("xoxp-", 6),
        ("AKIA", 8),
    ];

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut hits = 0usize;
    let mut idx = 0usize;

    while idx < bytes.len() {
        let prev = if idx == 0 {
            None
        } else {
            bytes.get(idx - 1).copied()
        };
        let matched_end = if is_key_prefix_boundary(prev) {
            find_api_key_end(input, bytes, idx, KEY_PREFIXES)
        } else {
            None
        };

        if let Some(end) = matched_end {
            out.push_str("[REDACTED_KEY]");
            hits += 1;
            idx = end;
        } else if let Some(ch) = input.get(idx..).and_then(|s| s.chars().next()) {
            out.push(ch);
            idx += ch.len_utf8();
        } else {
            break;
        }
    }

    (out, hits)
}

fn find_api_key_end(
    input: &str,
    bytes: &[u8],
    idx: usize,
    prefixes: &[(&str, usize)],
) -> Option<usize> {
    let rest = input.get(idx..)?;
    for &(prefix, min_tail) in prefixes {
        if rest.starts_with(prefix) {
            let mut end = idx + prefix.len();
            while let Some(&b) = bytes.get(end) {
                if is_secret_char(b) {
                    end += 1;
                } else {
                    break;
                }
            }
            if end.saturating_sub(idx + prefix.len()) >= min_tail {
                return Some(end);
            }
        }
    }
    None
}

fn redact_private_paths(input: &str) -> (String, usize) {
    const SPACE_BEARING_PATH_PREFIXES: &[&str] = &[
        "~/desktop/notes to check",
        "/desktop/notes to check",
    ];
    const PRIVATE_PATH_PREFIXES: &[&str] = &[
        "/var/lib/noevia-diary",
        "/mnt/docker/appdata/cowork/state/diary",
        "/var/lib/diaryro",
        "/home/",
        "/users/",
        "~/opencloud-drive",
        "~/novie-home",
        "~/.ssh",
        "~/.config/noevia",
        "/etc/noevia",
        "/var/run/docker.sock",
        "/run/podman",
        "c:\\",
        "c:/",
        "d:\\",
        "d:/",
        "e:\\noevia-build\\ubuntu",
        "e:/noevia-build/ubuntu",
    ];

    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut hits = 0usize;
    let mut idx = 0usize;

    while idx < bytes.len() {
        let prev = if idx == 0 {
            None
        } else {
            bytes.get(idx - 1).copied()
        };
        let matched_end = if is_key_prefix_boundary(prev) {
            find_private_path_end(
                &lower,
                bytes,
                idx,
                SPACE_BEARING_PATH_PREFIXES,
                PRIVATE_PATH_PREFIXES,
            )
        } else {
            None
        };

        if let Some(end) = matched_end {
            out.push_str("[REDACTED_PATH]");
            hits += 1;
            idx = end;
        } else if let Some(ch) = input.get(idx..).and_then(|s| s.chars().next()) {
            out.push(ch);
            idx += ch.len_utf8();
        } else {
            break;
        }
    }

    (out, hits)
}

fn find_private_path_end(
    lower: &str,
    bytes: &[u8],
    idx: usize,
    space_bearing: &[&str],
    standard: &[&str],
) -> Option<usize> {
    let lower_rest = lower.get(idx..)?;
    for &prefix in space_bearing.iter().chain(standard.iter()) {
        if lower_rest.starts_with(prefix) {
            let mut end = idx + prefix.len();
            while let Some(&b) = bytes.get(end) {
                if is_token_delimiter(b) {
                    break;
                }
                end += 1;
            }
            return Some(end);
        }
    }
    None
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s.to_owned(), false);
    }
    let budget = max_bytes.saturating_sub(3);
    let mut cut = 0usize;
    for (idx, ch) in s.char_indices() {
        let next = idx + ch.len_utf8();
        if next > budget {
            break;
        }
        cut = next;
    }
    let head = s.get(..cut).unwrap_or("");
    (format!("{head}..."), true)
}
