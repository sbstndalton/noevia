//! Curated add-on catalogue, fail-closed install gate, real-tool intent resolver,
//! authoritative security-receipt store, and fail-closed Axum handler layer
//! (Goal Item 76 Slices 1–2).
//!
//! Strictly OFF by default (`NOEVIA_ADDON_CATALOGUE` unset or empty) and NOT wired to any live
//! route. Pure in-memory registry, policy, and handler logic: zero downloads, zero installs, zero
//! `std::fs`, zero `std::process::Command`, zero network calls, zero live Novie edits.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use axum::routing::any;
use axum::Router;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use server_auth::{Credential, Identity, Role};
use std::collections::HashSet;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Environment switch enabling the add-on catalogue and install gate (unset or empty = OFF).
pub const ADDON_CATALOGUE_ENV: &str = "NOEVIA_ADDON_CATALOGUE";

/// Hard bounds preventing unbounded requests or path abuse.
pub const MAX_MOUNT_PATHS: usize = 16;
pub const MAX_MOUNT_PATH_BYTES: usize = 256;
pub const MAX_RECEIPT_ID_LEN: usize = 64;
pub const SHA256_HEX_LEN: usize = 64;
pub const MAX_TRUSTED_RECEIPTS: usize = 64;
pub const MAX_RECEIPT_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1000;
pub const MAX_ADDON_REQUEST_BYTES: usize = 32 * 1024;

/// Security headers stamped on EVERY add-on catalogue handler response.
pub const ADDON_CACHE_CONTROL: &str = "no-store";
pub const ADDON_X_CONTENT_TYPE_OPTIONS: &str = "nosniff";
pub const ADDON_X_FRAME_OPTIONS: &str = "DENY";
pub const ADDON_CSP: &str = "default-src 'none'; frame-ancestors 'none'";
pub const ADDON_REFERRER_POLICY: &str = "no-referrer";

/// Feature flag configuration (strictly OFF by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AddonCatalogueConfig {
    pub enabled: bool,
}

impl AddonCatalogueConfig {
    /// Parse `NOEVIA_ADDON_CATALOGUE` via a lookup closure.
    /// Unset or `""` -> OFF (`enabled: false`); `"1"` -> ON; anything else -> fail closed.
    pub fn from_lookup<F>(get: &F) -> Result<Self, AddonError>
    where
        F: Fn(&str) -> Option<String>,
    {
        match get(ADDON_CATALOGUE_ENV) {
            None => Ok(Self { enabled: false }),
            Some(val) if val.is_empty() => Ok(Self { enabled: false }),
            Some(val) if val == "1" => Ok(Self { enabled: true }),
            Some(_) => Err(AddonError::InvalidConfig),
        }
    }

    pub fn from_env() -> Result<Self, AddonError> {
        match std::env::var_os(ADDON_CATALOGUE_ENV) {
            None => Ok(Self { enabled: false }),
            Some(os_val) => {
                let s = os_val.to_str().ok_or(AddonError::InvalidConfig)?;
                Self::from_lookup(&|_| Some(s.to_owned()))
            }
        }
    }
}

/// Curated first-five external open-source add-on identifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddonId {
    Himalaya,
    VaultwardenBitwarden,
    BrowserOs,
    VectorCraftDesignCraft,
    Blender,
    #[serde(other)]
    Unknown,
}

/// Licence boundary controlling how an add-on may execute beside the MIT core.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LicenseBoundary {
    PermissiveMitOrApache2,
    CopyleftGplOrLgpl,
    CopyleftAgpl3,
}

impl LicenseBoundary {
    pub const fn is_copyleft(self) -> bool {
        matches!(self, Self::CopyleftGplOrLgpl | Self::CopyleftAgpl3)
    }
}

/// Process isolation mode. Copyleft (GPL/AGPL) add-ons may NEVER be linked in-process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationMode {
    IsolatedSidecarOrSubprocess,
    InProcessLink,
}

/// Metadata and hard privacy/isolation invariants for one curated add-on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonSpec {
    pub addon_id: AddonId,
    pub display_name: &'static str,
    pub upstream_repo: &'static str,
    pub license: LicenseBoundary,
    pub isolation_mode: IsolationMode,
    pub invoke_boundary: &'static str,
    pub installed: bool,
    pub security_approved: bool,
    pub diary_mount_allowed: bool,
    pub novie_home_mount_allowed: bool,
    pub captcha_bypass_allowed: bool,
    pub local_model_only_for_sensitive: bool,
}

/// Return the curated first-five add-on catalogue.
///
/// Every entry starts strictly uninstalled, unapproved, and barred from Diary / Novie home mounts
/// and CAPTCHA bypass.
pub fn curated_first_five() -> Vec<AddonSpec> {
    vec![
        AddonSpec {
            addon_id: AddonId::Himalaya,
            display_name: "Himalaya",
            upstream_repo: "pimalaya/himalaya",
            license: LicenseBoundary::PermissiveMitOrApache2,
            isolation_mode: IsolationMode::IsolatedSidecarOrSubprocess,
            invoke_boundary: "mcp:stdio:readonly:local-only",
            installed: false,
            security_approved: false,
            diary_mount_allowed: false,
            novie_home_mount_allowed: false,
            captcha_bypass_allowed: false,
            local_model_only_for_sensitive: true,
        },
        AddonSpec {
            addon_id: AddonId::VaultwardenBitwarden,
            display_name: "Vaultwarden + Bitwarden MCP",
            upstream_repo: "dani-garcia/vaultwarden",
            license: LicenseBoundary::CopyleftAgpl3,
            isolation_mode: IsolationMode::IsolatedSidecarOrSubprocess,
            invoke_boundary: "sidecar:container:scoped-folder:local-only",
            installed: false,
            security_approved: false,
            diary_mount_allowed: false,
            novie_home_mount_allowed: false,
            captcha_bypass_allowed: false,
            local_model_only_for_sensitive: true,
        },
        AddonSpec {
            addon_id: AddonId::BrowserOs,
            display_name: "BrowserOS",
            upstream_repo: "browseros-ai/BrowserOS",
            license: LicenseBoundary::CopyleftAgpl3,
            isolation_mode: IsolationMode::IsolatedSidecarOrSubprocess,
            invoke_boundary: "sidecar:mcp:isolated:no-captcha-bypass",
            installed: false,
            security_approved: false,
            diary_mount_allowed: false,
            novie_home_mount_allowed: false,
            captcha_bypass_allowed: false,
            local_model_only_for_sensitive: false,
        },
        AddonSpec {
            addon_id: AddonId::VectorCraftDesignCraft,
            display_name: "VectorCraft + DesignCraft",
            upstream_repo: "storytold/vectorcraft",
            license: LicenseBoundary::PermissiveMitOrApache2,
            isolation_mode: IsolationMode::IsolatedSidecarOrSubprocess,
            invoke_boundary: "mcp:stdio:isolated",
            installed: false,
            security_approved: false,
            diary_mount_allowed: false,
            novie_home_mount_allowed: false,
            captcha_bypass_allowed: false,
            local_model_only_for_sensitive: false,
        },
        AddonSpec {
            addon_id: AddonId::Blender,
            display_name: "Blender",
            upstream_repo: "blender/blender",
            license: LicenseBoundary::CopyleftGplOrLgpl,
            isolation_mode: IsolationMode::IsolatedSidecarOrSubprocess,
            invoke_boundary: "worker:mcp:isolated-headless",
            installed: false,
            security_approved: false,
            diary_mount_allowed: false,
            novie_home_mount_allowed: false,
            captcha_bypass_allowed: false,
            local_model_only_for_sensitive: false,
        },
    ]
}

/// Structured fail-closed error returned by the add-on install gate and intent resolver.
/// Never echoes raw mount paths, environment values, or unverified references.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddonError {
    InvalidConfig,
    Disabled,
    AddonNotInCatalogue,
    SecurityReviewRequired,
    OwnerConsentRequired,
    UnpinnedDigest,
    ForbiddenMountPath,
    TooManyMountPaths,
    CopyleftLinkForbidden,
    IsolationRequired,
    BoundaryViolation,
    InvalidReceipt,
    StatePoisoned,
}

impl AddonError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::Disabled => "disabled",
            Self::AddonNotInCatalogue => "addon_not_in_catalogue",
            Self::SecurityReviewRequired => "security_review_required",
            Self::OwnerConsentRequired => "owner_consent_required",
            Self::UnpinnedDigest => "unpinned_digest",
            Self::ForbiddenMountPath => "forbidden_mount_path",
            Self::TooManyMountPaths => "too_many_mount_paths",
            Self::CopyleftLinkForbidden => "copyleft_link_forbidden",
            Self::IsolationRequired => "isolation_required",
            Self::BoundaryViolation => "boundary_violation",
            Self::InvalidReceipt => "invalid_receipt",
            Self::StatePoisoned => "state_poisoned",
        }
    }
}

impl fmt::Display for AddonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for AddonError {}

/// Install evaluation request passed to [`AddonInstallGate::evaluate_install_request`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddonInstallRequest {
    pub addon_id: AddonId,
    pub security_approved: bool,
    pub security_review_receipt_id: Option<String>,
    pub owner_explicit_yes: bool,
    pub pinned_ref: String,
    pub requested_isolation: IsolationMode,
    pub mount_paths: Vec<String>,
}

/// Approved install decision (pure decision record — performs zero downloads or installs).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallApproved {
    pub addon_id: AddonId,
    pub pinned_sha256: String,
    pub isolation_mode: IsolationMode,
    pub security_review_receipt_id: String,
    pub diary_mount_allowed: bool,
    pub novie_home_mount_allowed: bool,
    pub captcha_bypass_allowed: bool,
}

fn is_valid_receipt_id(raw: &str) -> bool {
    if raw.len() < 4 || raw.len() > MAX_RECEIPT_ID_LEN {
        return false;
    }
    let mut bytes = raw.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn parse_pinned_sha256(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed != raw || trimmed.is_empty() {
        return None;
    }
    let hex_part = raw.strip_prefix("sha256:").unwrap_or(raw);
    if hex_part.len() != SHA256_HEX_LEN {
        return None;
    }
    if !hex_part
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || hex_part.bytes().all(|b| b == b'0')
    {
        return None;
    }
    Some(hex_part.to_owned())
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

fn percent_decode_once(input: &str) -> Result<String, AddonError> {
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
    String::from_utf8(out).map_err(|_| AddonError::ForbiddenMountPath)
}

fn percent_decode_fixed_point(input: &str) -> Result<String, AddonError> {
    let mut current = input.to_owned();
    for _ in 0..8 {
        let next = percent_decode_once(&current)?;
        if next == current {
            return Ok(next);
        }
        current = next;
    }
    Err(AddonError::ForbiddenMountPath)
}

fn is_single_ascii_letter(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 1 && bytes.first().is_some_and(u8::is_ascii_lowercase)
}

fn is_forbidden_segment(seg: &str) -> bool {
    if matches!(
        seg,
        ".ssh"
            | "sshd"
            | "authorized_keys"
            | "id_rsa"
            | "id_ed25519"
            | ".gnupg"
            | ".aws"
            | ".kube"
            | "diary"
            | "diaryro"
            | "novie"
            | "opencloud"
    ) {
        return true;
    }
    // Check separator-folded form (strips '-', '_', '.', and space) for concatenated/variant forms.
    let folded: String = seg
        .chars()
        .filter(|c| !matches!(*c, '-' | '_' | '.' | ' '))
        .collect();
    if folded.contains("noeviadiary")
        || folded.contains("diaryro")
        || folded.contains("noviehome")
        || folded.contains("openclouddrive")
        || folded.contains("openclouddata")
        || folded.contains("notestocheck")
    {
        return true;
    }
    // Check word tokens split on '-', '_', '.', and space so `my-diary` / `diary-backup` fail closed.
    seg.split(['-', '_', '.', ' ']).any(|tok| {
        matches!(
            tok,
            "diary" | "diaryro" | "novie" | "opencloud" | "sshd"
        )
    })
}

fn is_forbidden_mount_path(raw: &str) -> bool {
    if raw.is_empty() || raw != raw.trim() || raw.len() > MAX_MOUNT_PATH_BYTES {
        return true;
    }
    let decoded = match percent_decode_fixed_point(raw) {
        Ok(d) => d,
        Err(_) => return true,
    };
    if decoded != decoded.trim() || decoded.chars().any(is_forbidden_char) {
        return true;
    }
    // Reject colons anywhere (blocks C:/D: drives, /c:/..., and Docker bind-spec injection `/a:/b:rw`).
    if decoded.contains(':') {
        return true;
    }
    let norm = decoded.replace('\\', "/").to_ascii_lowercase();

    // Must be a single-leading-slash absolute path; rejects relative paths, `~`, and UNC/device `//`.
    if !norm.starts_with('/') || norm.starts_with("//") {
        return true;
    }

    let segments: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return true; // root `/`
    }
    for seg in &segments {
        if *seg != seg.trim() || seg.ends_with('.') || *seg == ".." || *seg == "." {
            return true;
        }
    }

    // Reject Windows drive aliases: `/c/...`, `/d/...`, `/mnt/<a-z>/...`, `/cygdrive/<a-z>/...`, `/host_mnt/<a-z>/...`.
    if matches!(segments.first().copied(), Some("c" | "d")) {
        return true;
    }
    if let (Some(&first), Some(&second)) = (segments.first(), segments.get(1)) {
        if matches!(first, "mnt" | "cygdrive" | "host_mnt") && is_single_ascii_letter(second) {
            return true;
        }
    }

    // Forbidden sensitive system roots.
    if let Some(&first) = segments.first() {
        if matches!(first, "etc" | "proc" | "sys" | "dev" | "root" | "boot") {
            return true;
        }
    }
    if norm.contains("docker.sock")
        || norm.contains("podman.sock")
        || norm.contains("containerd.sock")
    {
        return true;
    }

    segments.iter().any(|seg| is_forbidden_segment(seg))
}

/// Fail-closed gate governing any future installation of a curated add-on.
#[derive(Clone, Debug)]
pub struct AddonInstallGate {
    catalogue: Vec<AddonSpec>,
}

impl Default for AddonInstallGate {
    fn default() -> Self {
        Self {
            catalogue: curated_first_five(),
        }
    }
}

impl AddonInstallGate {
    pub fn new(catalogue: Vec<AddonSpec>) -> Self {
        Self { catalogue }
    }

    pub fn catalogue(&self) -> &[AddonSpec] {
        &self.catalogue
    }

    /// Evaluate whether an add-on install request satisfies every mandatory gate.
    /// Returns a pure decision record; NEVER downloads, installs, or mutates host state.
    pub fn evaluate_install_request(
        &self,
        config: AddonCatalogueConfig,
        req: &AddonInstallRequest,
    ) -> Result<InstallApproved, AddonError> {
        if !config.enabled {
            return Err(AddonError::Disabled);
        }
        if req.addon_id == AddonId::Unknown {
            return Err(AddonError::AddonNotInCatalogue);
        }
        let spec = self
            .catalogue
            .iter()
            .find(|s| s.addon_id == req.addon_id)
            .ok_or(AddonError::AddonNotInCatalogue)?;

        // Fail closed on tampered catalogue spec invariants too.
        if spec.diary_mount_allowed
            || spec.novie_home_mount_allowed
            || spec.captcha_bypass_allowed
        {
            return Err(AddonError::BoundaryViolation);
        }
        if spec.isolation_mode != IsolationMode::IsolatedSidecarOrSubprocess {
            if spec.license.is_copyleft() {
                return Err(AddonError::CopyleftLinkForbidden);
            }
            return Err(AddonError::IsolationRequired);
        }

        // Never link copyleft (GPL/AGPL) add-ons into the MIT core; enforce isolation on all entries.
        if req.requested_isolation != IsolationMode::IsolatedSidecarOrSubprocess {
            if spec.license.is_copyleft() {
                return Err(AddonError::CopyleftLinkForbidden);
            }
            return Err(AddonError::IsolationRequired);
        }

        // Security review approval + valid receipt ID mandatory.
        if !req.security_approved {
            return Err(AddonError::SecurityReviewRequired);
        }
        let receipt_id = req
            .security_review_receipt_id
            .as_deref()
            .filter(|id| is_valid_receipt_id(id))
            .ok_or(AddonError::SecurityReviewRequired)?;

        // Explicit owner yes mandatory.
        if !req.owner_explicit_yes {
            return Err(AddonError::OwnerConsentRequired);
        }

        // Pinned lowercase 64-hex SHA-256 artifact/image digest mandatory (no `:latest` / tags).
        let pinned_sha256 =
            parse_pinned_sha256(&req.pinned_ref).ok_or(AddonError::UnpinnedDigest)?;

        // Validate every requested mount path against sealed borders.
        if req.mount_paths.len() > MAX_MOUNT_PATHS {
            return Err(AddonError::TooManyMountPaths);
        }
        for path in &req.mount_paths {
            if is_forbidden_mount_path(path) {
                return Err(AddonError::ForbiddenMountPath);
            }
        }

        Ok(InstallApproved {
            addon_id: spec.addon_id,
            pinned_sha256,
            isolation_mode: IsolationMode::IsolatedSidecarOrSubprocess,
            security_review_receipt_id: receipt_id.to_owned(),
            diary_mount_allowed: false,
            novie_home_mount_allowed: false,
            captcha_bypass_allowed: false,
        })
    }
}

/// High-level user/agent intent mapped strictly to a curated real external tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolIntent {
    EmailRead,
    PasswordVault,
    WebBrowserAutomation,
    VectorOrPageDesign,
    CadOr3dModeling,
}

impl ToolIntent {
    pub const fn required_addon(self) -> AddonId {
        match self {
            Self::EmailRead => AddonId::Himalaya,
            Self::PasswordVault => AddonId::VaultwardenBitwarden,
            Self::WebBrowserAutomation => AddonId::BrowserOs,
            Self::VectorOrPageDesign => AddonId::VectorCraftDesignCraft,
            Self::CadOr3dModeling => AddonId::Blender,
        }
    }
}

/// Resolution enforcing "use real tools, do not let the model rebuild them".
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ToolResolution {
    UseInstalledAddon {
        #[serde(rename = "addonId")]
        addon_id: AddonId,
        #[serde(rename = "invokeBoundary")]
        invoke_boundary: &'static str,
        #[serde(rename = "isolationMode")]
        isolation_mode: IsolationMode,
        #[serde(rename = "localModelOnlyForSensitive")]
        local_model_only_for_sensitive: bool,
    },
    AddonRequiredAskOwner {
        #[serde(rename = "addonId")]
        addon_id: AddonId,
        #[serde(rename = "handCodedSubstituteAllowed")]
        hand_coded_substitute_allowed: bool,
    },
}

/// Resolve a structured [`ToolIntent`] to its curated real add-on.
///
/// NEVER permits a hand-coded substitute (`hand_coded_substitute_allowed: false`).
/// Fails closed with [`AddonError::BoundaryViolation`] if a registry entry violates Diary,
/// Novie home, CAPTCHA, or copyleft-isolation invariants.
pub fn resolve_real_tool_for_intent(
    config: AddonCatalogueConfig,
    registry: &[AddonSpec],
    intent: ToolIntent,
) -> Result<ToolResolution, AddonError> {
    if !config.enabled {
        return Err(AddonError::Disabled);
    }
    let addon_id = intent.required_addon();
    let Some(entry) = registry.iter().find(|s| s.addon_id == addon_id) else {
        return Ok(ToolResolution::AddonRequiredAskOwner {
            addon_id,
            hand_coded_substitute_allowed: false,
        });
    };
    if entry.diary_mount_allowed
        || entry.novie_home_mount_allowed
        || entry.captcha_bypass_allowed
    {
        return Err(AddonError::BoundaryViolation);
    }
    if entry.isolation_mode != IsolationMode::IsolatedSidecarOrSubprocess {
        if entry.license.is_copyleft() {
            return Err(AddonError::CopyleftLinkForbidden);
        }
        return Err(AddonError::IsolationRequired);
    }
    if entry.installed && entry.security_approved {
        Ok(ToolResolution::UseInstalledAddon {
            addon_id,
            invoke_boundary: entry.invoke_boundary,
            isolation_mode: IsolationMode::IsolatedSidecarOrSubprocess,
            local_model_only_for_sensitive: entry.local_model_only_for_sensitive,
        })
    } else {
        Ok(ToolResolution::AddonRequiredAskOwner {
            addon_id,
            hand_coded_substitute_allowed: false,
        })
    }
}

/// Authoritative server clock returning epoch milliseconds (never supplied by HTTP clients).
pub type AddonClock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// Default production server clock backed by [`SystemTime::now`].
/// Fails closed to `u64::MAX` on impossible overflow/skew so expired receipts cannot validate.
pub fn system_clock_ms() -> AddonClock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| u64::try_from(d.as_millis()).ok())
            .unwrap_or(u64::MAX)
    })
}

fn ct_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Server-owned add-on registry wrapping the curated catalogue specs.
#[derive(Clone)]
pub struct AddonRegistry(Arc<Mutex<Vec<AddonSpec>>>);

impl Default for AddonRegistry {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(curated_first_five())))
    }
}

impl AddonRegistry {
    pub fn with_specs(specs: Vec<AddonSpec>) -> Result<Self, AddonError> {
        let mut seen = HashSet::with_capacity(specs.len());
        for s in &specs {
            if s.addon_id == AddonId::Unknown || !seen.insert(s.addon_id) {
                return Err(AddonError::BoundaryViolation);
            }
        }
        Ok(Self(Arc::new(Mutex::new(specs))))
    }

    pub fn snapshot(&self) -> Result<Vec<AddonSpec>, AddonError> {
        let guard = self.0.lock().map_err(|_| AddonError::StatePoisoned)?;
        Ok(guard.clone())
    }

    pub fn with_specs_mut<R>(
        &self,
        f: impl FnOnce(&mut Vec<AddonSpec>) -> R,
    ) -> Result<R, AddonError> {
        let mut guard = self.0.lock().map_err(|_| AddonError::StatePoisoned)?;
        Ok(f(&mut guard))
    }
}

struct TrustedReceiptEntry {
    receipt_id: String,
    addon_id: AddonId,
    pinned_sha256: String,
    issued_at_ms: u64,
    expires_at_ms: u64,
    revoked: bool,
}

#[derive(Default)]
struct TrustedReceiptStoreInner {
    entries: Vec<TrustedReceiptEntry>,
}

impl TrustedReceiptStoreInner {
    fn prune_expired(&mut self, now_ms: u64) {
        self.entries
            .retain(|e| !e.revoked && e.expires_at_ms > now_ms);
    }

    fn verify_locked(
        &self,
        receipt_id: &str,
        addon_id: AddonId,
        pinned_sha256: &str,
        now_ms: u64,
    ) -> bool {
        let mut matched = false;
        // Full scan without early exit to avoid timing leaks on receipt lookup.
        for entry in &self.entries {
            let id_eq = ct_eq_bytes(entry.receipt_id.as_bytes(), receipt_id.as_bytes());
            let sha_eq = ct_eq_bytes(entry.pinned_sha256.as_bytes(), pinned_sha256.as_bytes());
            if id_eq
                && sha_eq
                && entry.addon_id == addon_id
                && !entry.revoked
                && entry.issued_at_ms <= now_ms
                && now_ms < entry.expires_at_ms
            {
                matched = true;
            }
        }
        matched
    }
}

/// Authoritative server-owned store of security-review approvals bound to `(addon_id, pinned_sha256)`.
/// HTTP clients can never forge `securityApproved` or `ownerExplicitYes` booleans.
#[derive(Clone, Default)]
pub struct TrustedSecurityReceiptStore(Arc<Mutex<TrustedReceiptStoreInner>>);

impl TrustedSecurityReceiptStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_receipt(
        &self,
        receipt_id: &str,
        addon_id: AddonId,
        pinned_ref: &str,
        ttl_ms: u64,
        now_ms: u64,
    ) -> Result<String, AddonError> {
        if addon_id == AddonId::Unknown
            || !is_valid_receipt_id(receipt_id)
            || ttl_ms == 0
            || ttl_ms > MAX_RECEIPT_TTL_MS
        {
            return Err(AddonError::InvalidReceipt);
        }
        let pinned_sha256 =
            parse_pinned_sha256(pinned_ref).ok_or(AddonError::UnpinnedDigest)?;
        let expires_at_ms = now_ms
            .checked_add(ttl_ms)
            .ok_or(AddonError::InvalidReceipt)?;
        let mut guard = self.0.lock().map_err(|_| AddonError::StatePoisoned)?;
        guard.prune_expired(now_ms);
        if guard
            .entries
            .iter()
            .any(|e| e.receipt_id == receipt_id)
        {
            return Err(AddonError::InvalidReceipt);
        }
        if guard.entries.len() >= MAX_TRUSTED_RECEIPTS {
            return Err(AddonError::InvalidReceipt);
        }
        guard.entries.push(TrustedReceiptEntry {
            receipt_id: receipt_id.to_owned(),
            addon_id,
            pinned_sha256: pinned_sha256.clone(),
            issued_at_ms: now_ms,
            expires_at_ms,
            revoked: false,
        });
        Ok(pinned_sha256)
    }

    pub fn revoke_receipt(&self, receipt_id: &str) -> Result<bool, AddonError> {
        let mut guard = self.0.lock().map_err(|_| AddonError::StatePoisoned)?;
        let mut revoked = false;
        for entry in &mut guard.entries {
            if entry.receipt_id == receipt_id && !entry.revoked {
                entry.revoked = true;
                revoked = true;
            }
        }
        Ok(revoked)
    }

    pub fn active_count(&self, now_ms: u64) -> Result<usize, AddonError> {
        let guard = self.0.lock().map_err(|_| AddonError::StatePoisoned)?;
        Ok(guard
            .entries
            .iter()
            .filter(|e| !e.revoked && e.issued_at_ms <= now_ms && now_ms < e.expires_at_ms)
            .count())
    }
}

/// Session authenticator and authorization hook for [`addon_catalogue_router`].
pub trait AddonCatalogueAuth: Send + Sync {
    /// Extract verified identity from request headers (`401` if missing/invalid).
    fn authenticate(&self, headers: &HeaderMap) -> Result<Identity, StatusCode>;

    /// Fail-closed authorization predicate for authenticated owner browser sessions.
    fn is_authorized(&self, identity: &Identity) -> bool {
        !identity.user.disabled
            && identity.user.role == Role::Admin
            && identity.account_role == Role::Admin
    }
}

/// Authoritative shared state for [`addon_catalogue_router`] (NOT mounted to any live route yet).
#[derive(Clone)]
pub struct AddonCatalogueHttpState {
    pub config: AddonCatalogueConfig,
    /// Exact canonical lowercase HTTPS origin permitted on `GET` and `POST` requests.
    pub expected_origin: String,
    pub auth: Arc<dyn AddonCatalogueAuth>,
    /// Authoritative server-owned add-on registry.
    pub registry: AddonRegistry,
    /// Authoritative server-owned security review receipt store.
    pub receipt_store: TrustedSecurityReceiptStore,
    /// Authoritative server clock for receipt expiry checks.
    pub clock: AddonClock,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogueListResponse {
    addons: Vec<AddonSpec>,
}

#[derive(Serialize)]
struct AddonErrorBody<'a> {
    error: &'a str,
}

fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(ADDON_CACHE_CONTROL),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static(ADDON_X_CONTENT_TYPE_OPTIONS),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static(ADDON_X_FRAME_OPTIONS),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(ADDON_CSP),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static(ADDON_REFERRER_POLICY),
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
    let body_bytes = serde_json::to_vec(&AddonErrorBody { error: code })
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
    state: &AddonCatalogueHttpState,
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
    let raw_body = match axum::body::to_bytes(req.into_body(), MAX_ADDON_REQUEST_BYTES).await {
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

struct ResolveIntentRequest {
    intent: ToolIntent,
}

impl<'de> Deserialize<'de> for ResolveIntentRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &["intent"];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = ResolveIntentRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object containing intent")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut intent: Option<ToolIntent> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "intent" => {
                            if intent.is_some() {
                                return Err(de::Error::duplicate_field("intent"));
                            }
                            intent = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }
                Ok(ResolveIntentRequest {
                    intent: intent.ok_or_else(|| de::Error::missing_field("intent"))?,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

struct EvaluateInstallHttpRequest {
    addon_id: AddonId,
    pinned_ref: String,
    requested_isolation: IsolationMode,
    mount_paths: Vec<String>,
    security_review_receipt_id: String,
}

impl<'de> Deserialize<'de> for EvaluateInstallHttpRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "addonId",
            "pinnedRef",
            "requestedIsolation",
            "mountPaths",
            "securityReviewReceiptId",
        ];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = EvaluateInstallHttpRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a strict JSON object with addonId, pinnedRef, requestedIsolation, mountPaths, and securityReviewReceiptId",
                )
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut addon_id: Option<AddonId> = None;
                let mut pinned_ref: Option<String> = None;
                let mut requested_isolation: Option<IsolationMode> = None;
                let mut mount_paths: Option<Vec<String>> = None;
                let mut security_review_receipt_id: Option<String> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "addonId" => {
                            if addon_id.is_some() {
                                return Err(de::Error::duplicate_field("addonId"));
                            }
                            addon_id = Some(map.next_value()?);
                        }
                        "pinnedRef" => {
                            if pinned_ref.is_some() {
                                return Err(de::Error::duplicate_field("pinnedRef"));
                            }
                            pinned_ref = Some(map.next_value()?);
                        }
                        "requestedIsolation" => {
                            if requested_isolation.is_some() {
                                return Err(de::Error::duplicate_field("requestedIsolation"));
                            }
                            requested_isolation = Some(map.next_value()?);
                        }
                        "mountPaths" => {
                            if mount_paths.is_some() {
                                return Err(de::Error::duplicate_field("mountPaths"));
                            }
                            mount_paths = Some(map.next_value()?);
                        }
                        "securityReviewReceiptId" => {
                            if security_review_receipt_id.is_some() {
                                return Err(de::Error::duplicate_field("securityReviewReceiptId"));
                            }
                            security_review_receipt_id = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(EvaluateInstallHttpRequest {
                    addon_id: addon_id.ok_or_else(|| de::Error::missing_field("addonId"))?,
                    pinned_ref: pinned_ref.ok_or_else(|| de::Error::missing_field("pinnedRef"))?,
                    requested_isolation: requested_isolation
                        .ok_or_else(|| de::Error::missing_field("requestedIsolation"))?,
                    mount_paths: mount_paths
                        .ok_or_else(|| de::Error::missing_field("mountPaths"))?,
                    security_review_receipt_id: security_review_receipt_id
                        .ok_or_else(|| de::Error::missing_field("securityReviewReceiptId"))?,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

/// `GET /catalogue`: returns the server-owned add-on catalogue snapshot.
/// Strictly OFF by default (`404` + security headers before touching method/auth).
pub async fn serve_addon_catalogue(
    State(state): State<AddonCatalogueHttpState>,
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
    match state.registry.snapshot() {
        Ok(addons) => json_response(StatusCode::OK, &CatalogueListResponse { addons }),
        Err(err) => error_response(StatusCode::INTERNAL_SERVER_ERROR, err.code()),
    }
}

/// `POST /resolve-intent`: resolves a [`ToolIntent`] against the server-owned [`AddonRegistry`].
/// Strictly enforces `handCodedSubstituteAllowed: false` when not installed/approved.
pub async fn serve_addon_resolve_intent(
    State(state): State<AddonCatalogueHttpState>,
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
    let parsed: ResolveIntentRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };
    let snapshot = match state.registry.snapshot() {
        Ok(s) => s,
        Err(err) => return error_response(StatusCode::INTERNAL_SERVER_ERROR, err.code()),
    };
    match resolve_real_tool_for_intent(state.config, &snapshot, parsed.intent) {
        Ok(resolution) => json_response(StatusCode::OK, &resolution),
        Err(err @ AddonError::Disabled) => error_response(StatusCode::NOT_FOUND, err.code()),
        Err(err) => error_response(StatusCode::FORBIDDEN, err.code()),
    }
}

/// `POST /evaluate-install`: evaluates an install request strictly against the server-owned
/// [`AddonRegistry`], [`TrustedSecurityReceiptStore`], and [`AddonClock`].
/// Client-forged `securityApproved` / `ownerExplicitYes` booleans are rejected (`400`).
/// Never echoes rejected mount paths or unpinned refs (`422` redacted static codes only).
pub async fn serve_addon_evaluate_install(
    State(state): State<AddonCatalogueHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::POST {
        return method_not_allowed("POST");
    }
    // Authenticated active Admin owner session provides owner_explicit_yes.
    let _identity = match authenticate_and_check_origin_and_csrf(&state, req.headers(), true) {
        Ok(id) => id,
        Err(res) => return *res,
    };
    let parsed: EvaluateInstallHttpRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };

    // Strict lock ordering: registry first, then receipt_store. Sample clock inside lock.
    let reg_guard = match state.registry.0.lock() {
        Ok(g) => g,
        Err(_) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                AddonError::StatePoisoned.code(),
            );
        }
    };
    let mut receipt_guard = match state.receipt_store.0.lock() {
        Ok(g) => g,
        Err(_) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                AddonError::StatePoisoned.code(),
            );
        }
    };
    let now_ms = (state.clock)();
    receipt_guard.prune_expired(now_ms);

    let normalized_sha = match parse_pinned_sha256(&parsed.pinned_ref) {
        Some(sha) => sha,
        None => {
            return error_response(
                StatusCode::UNPROCESSABLE_ENTITY,
                AddonError::UnpinnedDigest.code(),
            );
        }
    };
    let receipt_verified = receipt_guard.verify_locked(
        &parsed.security_review_receipt_id,
        parsed.addon_id,
        &normalized_sha,
        now_ms,
    );
    let gate = AddonInstallGate::new(reg_guard.clone());
    let internal_req = AddonInstallRequest {
        addon_id: parsed.addon_id,
        security_approved: receipt_verified,
        security_review_receipt_id: receipt_verified
            .then(|| parsed.security_review_receipt_id.clone()),
        owner_explicit_yes: true,
        pinned_ref: normalized_sha,
        requested_isolation: parsed.requested_isolation,
        mount_paths: parsed.mount_paths,
    };
    match gate.evaluate_install_request(state.config, &internal_req) {
        Ok(decision) => json_response(StatusCode::OK, &decision),
        Err(err @ (AddonError::Disabled | AddonError::AddonNotInCatalogue)) => {
            error_response(StatusCode::NOT_FOUND, err.code())
        }
        Err(
            err @ (AddonError::UnpinnedDigest
            | AddonError::ForbiddenMountPath
            | AddonError::TooManyMountPaths),
        ) => error_response(StatusCode::UNPROCESSABLE_ENTITY, err.code()),
        Err(err) => error_response(StatusCode::FORBIDDEN, err.code()),
    }
}

async fn serve_addon_not_found() -> Response<Body> {
    error_response(StatusCode::NOT_FOUND, "not_found")
}

/// Build the fail-closed add-on catalogue Axum [`Router`] (NOT wired to any live server route yet).
pub fn addon_catalogue_router(state: AddonCatalogueHttpState) -> Router {
    Router::new()
        .route("/catalogue", any(serve_addon_catalogue))
        .route("/resolve-intent", any(serve_addon_resolve_intent))
        .route("/evaluate-install", any(serve_addon_evaluate_install))
        .fallback(serve_addon_not_found)
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PINNED_SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn on_cfg() -> AddonCatalogueConfig {
        AddonCatalogueConfig { enabled: true }
    }

    fn base_install_req(addon_id: AddonId) -> AddonInstallRequest {
        AddonInstallRequest {
            addon_id,
            security_approved: true,
            security_review_receipt_id: Some("sec-review-001".to_owned()),
            owner_explicit_yes: true,
            pinned_ref: format!("sha256:{PINNED_SHA}"),
            requested_isolation: IsolationMode::IsolatedSidecarOrSubprocess,
            mount_paths: vec!["/srv/addons/workspace".to_owned()],
        }
    }

    #[test]
    fn config_strictly_off_by_default_and_fails_closed() {
        assert!(!AddonCatalogueConfig::default().enabled);
        assert_eq!(
            AddonCatalogueConfig::from_lookup(&|_| None),
            Ok(AddonCatalogueConfig { enabled: false })
        );
        assert_eq!(
            AddonCatalogueConfig::from_lookup(&|_| Some(String::new())),
            Ok(AddonCatalogueConfig { enabled: false })
        );
        assert_eq!(
            AddonCatalogueConfig::from_lookup(&|_| Some("1".to_owned())),
            Ok(AddonCatalogueConfig { enabled: true })
        );
        for bad in ["0", "true", "yes", " 1", "1 "] {
            assert_eq!(
                AddonCatalogueConfig::from_lookup(&|_| Some(bad.to_owned())),
                Err(AddonError::InvalidConfig)
            );
        }
    }

    #[test]
    fn curated_first_five_all_start_uninstalled_unapproved_and_isolated() {
        let cat = curated_first_five();
        assert_eq!(cat.len(), 5);
        for spec in &cat {
            assert!(!spec.installed);
            assert!(!spec.security_approved);
            assert!(!spec.diary_mount_allowed);
            assert!(!spec.novie_home_mount_allowed);
            assert!(!spec.captcha_bypass_allowed);
            assert_eq!(
                spec.isolation_mode,
                IsolationMode::IsolatedSidecarOrSubprocess
            );
        }
        // Unknown addon id deserializes to AddonId::Unknown.
        let parsed: Result<AddonId, _> = serde_json::from_str("\"random_tool\"");
        assert_eq!(parsed.ok(), Some(AddonId::Unknown));
    }

    #[test]
    fn install_gate_enforces_catalogue_security_consent_digest_copyleft_and_mounts() {
        let gate = AddonInstallGate::default();
        let ok_req = base_install_req(AddonId::Himalaya);

        // Disabled by default.
        assert_eq!(
            gate.evaluate_install_request(AddonCatalogueConfig::default(), &ok_req),
            Err(AddonError::Disabled)
        );

        // Unknown addon rejected.
        let mut unk = ok_req.clone();
        unk.addon_id = AddonId::Unknown;
        assert_eq!(
            gate.evaluate_install_request(on_cfg(), &unk),
            Err(AddonError::AddonNotInCatalogue)
        );

        // Copyleft (GPL/AGPL) cannot link in-process.
        for copyleft in [
            AddonId::VaultwardenBitwarden,
            AddonId::BrowserOs,
            AddonId::Blender,
        ] {
            let mut req = base_install_req(copyleft);
            req.requested_isolation = IsolationMode::InProcessLink;
            assert_eq!(
                gate.evaluate_install_request(on_cfg(), &req),
                Err(AddonError::CopyleftLinkForbidden)
            );
        }
        // Permissive also requires isolated subprocess/sidecar.
        let mut perm_link = base_install_req(AddonId::Himalaya);
        perm_link.requested_isolation = IsolationMode::InProcessLink;
        assert_eq!(
            gate.evaluate_install_request(on_cfg(), &perm_link),
            Err(AddonError::IsolationRequired)
        );

        // Security review approval and receipt ID mandatory.
        let mut no_sec = ok_req.clone();
        no_sec.security_approved = false;
        assert_eq!(
            gate.evaluate_install_request(on_cfg(), &no_sec),
            Err(AddonError::SecurityReviewRequired)
        );
        let mut no_receipt = ok_req.clone();
        no_receipt.security_review_receipt_id = None;
        assert_eq!(
            gate.evaluate_install_request(on_cfg(), &no_receipt),
            Err(AddonError::SecurityReviewRequired)
        );

        // Owner explicit yes mandatory.
        let mut no_yes = ok_req.clone();
        no_yes.owner_explicit_yes = false;
        assert_eq!(
            gate.evaluate_install_request(on_cfg(), &no_yes),
            Err(AddonError::OwnerConsentRequired)
        );

        // Unpinned / `:latest` / uppercase / short digests rejected.
        for bad_ref in [
            "latest",
            "image:latest",
            "main",
            "sha256:012345",
            "0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF",
            "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef ",
            "sha256:0000000000000000000000000000000000000000000000000000000000000000",
            "docker.io/foo:latest@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        ] {
            let mut req = ok_req.clone();
            req.pinned_ref = bad_ref.to_owned();
            assert_eq!(
                gate.evaluate_install_request(on_cfg(), &req),
                Err(AddonError::UnpinnedDigest),
                "expected reject for {bad_ref:?}"
            );
        }

        // Sealed / forbidden mount paths rejected (including traversal, UNC/device, colons, variants, percent-encoding).
        for bad_path in [
            "/",
            "/var/lib/noevia-diary",
            "/srv/noevia_diary/data",
            "/srv/my-diary/foo",
            "/srv/diary-backup",
            "/srv/diary_ro",
            "/srv/diary ",
            "/srv/diary.",
            "/srv/ diary",
            "/mnt/docker/appdata/cowork/state/diary",
            "/var/lib/diaryro",
            "/srv/notes to check",
            "/srv/notes.to.check",
            "/srv/notes_to_check_2",
            "/srv/notestocheck",
            "/srv/novie-home",
            "/srv/novie_home_dir",
            "/srv/users/novie",
            "/srv/novie ",
            "/srv/keys/.ssh",
            "/srv/keys/.gnupg",
            "/srv/OpenCloud-Drive",
            "/srv/opencloud_drive_2",
            "/srv/opencloud-data",
            "/srv/ok:/diary:rw",
            "C:\\Windows\\System32",
            "D:\\models",
            "c:/data",
            "/c:/Windows",
            "//c:/Windows",
            "/c/users",
            "/d/data",
            "\\\\?\\C:\\Windows\\System32",
            "//?/C:/Windows/System32",
            "\\\\.\\C:\\Windows",
            "\\\\server\\c$\\Windows",
            "/mnt/c/users",
            "/mnt/d/data",
            "/cygdrive/c/users",
            "/host_mnt/c/users",
            "~/.ssh",
            "/srv/addons/../diary",
            "/srv/%64iary/data",
            "/srv/%ff/data",
            "/srv/%c0%af/data",
            "/etc/passwd",
            "/var/run/docker.sock",
            "/var/run/podman.sock",
            "/srv/a\u{202E}b",
            "/srv/a\u{2044}b",
        ] {
            let mut req = ok_req.clone();
            req.mount_paths = vec![bad_path.to_owned()];
            assert_eq!(
                gate.evaluate_install_request(on_cfg(), &req),
                Err(AddonError::ForbiddenMountPath),
                "expected mount reject for {bad_path:?}"
            );
        }

        // Too many mount paths rejected.
        let mut too_many = ok_req.clone();
        too_many.mount_paths = (0..=MAX_MOUNT_PATHS)
            .map(|i| format!("/srv/addons/dir-{i}"))
            .collect();
        assert_eq!(
            gate.evaluate_install_request(on_cfg(), &too_many),
            Err(AddonError::TooManyMountPaths)
        );

        // Bare 64-hex digest accepted and normalized.
        let mut bare_req = ok_req.clone();
        bare_req.pinned_ref = PINNED_SHA.to_owned();
        assert!(gate.evaluate_install_request(on_cfg(), &bare_req).is_ok());

        // Unknown JSON field on AddonInstallRequest rejected.
        let extra_json: Result<AddonInstallRequest, _> = serde_json::from_str(
            r#"{"addonId":"himalaya","securityApproved":true,"securityReviewReceiptId":"sec-1","ownerExplicitYes":true,"pinnedRef":"abc","requestedIsolation":"isolated_sidecar_or_subprocess","mountPaths":[],"extra":true}"#,
        );
        assert!(extra_json.is_err());

        // Tampered catalogue spec fails closed in install gate.
        let mut tampered_cat = curated_first_five();
        if let Some(h) = tampered_cat.first_mut() {
            h.diary_mount_allowed = true;
        }
        assert_eq!(
            AddonInstallGate::new(tampered_cat).evaluate_install_request(on_cfg(), &ok_req),
            Err(AddonError::BoundaryViolation)
        );

        // Happy path returns strict decision record with all sealed borders false.
        let approved = gate.evaluate_install_request(on_cfg(), &ok_req);
        assert_eq!(
            approved,
            Ok(InstallApproved {
                addon_id: AddonId::Himalaya,
                pinned_sha256: PINNED_SHA.to_owned(),
                isolation_mode: IsolationMode::IsolatedSidecarOrSubprocess,
                security_review_receipt_id: "sec-review-001".to_owned(),
                diary_mount_allowed: false,
                novie_home_mount_allowed: false,
                captcha_bypass_allowed: false,
            })
        );
    }

    #[test]
    fn real_tool_intent_resolver_never_allows_hand_coded_substitutes() {
        let mut cat = curated_first_five();
        let pairs = [
            (ToolIntent::EmailRead, AddonId::Himalaya),
            (ToolIntent::PasswordVault, AddonId::VaultwardenBitwarden),
            (ToolIntent::WebBrowserAutomation, AddonId::BrowserOs),
            (ToolIntent::VectorOrPageDesign, AddonId::VectorCraftDesignCraft),
            (ToolIntent::CadOr3dModeling, AddonId::Blender),
        ];

        // Disabled flag fails closed.
        assert_eq!(
            resolve_real_tool_for_intent(
                AddonCatalogueConfig::default(),
                &cat,
                ToolIntent::CadOr3dModeling
            ),
            Err(AddonError::Disabled)
        );

        // When uninstalled, NEVER permits a hand-coded substitute.
        for (intent, expected_id) in pairs {
            assert_eq!(
                resolve_real_tool_for_intent(on_cfg(), &cat, intent),
                Ok(ToolResolution::AddonRequiredAskOwner {
                    addon_id: expected_id,
                    hand_coded_substitute_allowed: false,
                })
            );
        }

        // Only when installed AND security-approved does it return UseInstalledAddon.
        if let Some(idx) = cat.iter().position(|s| s.addon_id == AddonId::Blender) {
            if let Some(b) = cat.get_mut(idx) {
                b.installed = true;
            }
            assert_eq!(
                resolve_real_tool_for_intent(on_cfg(), &cat, ToolIntent::CadOr3dModeling),
                Ok(ToolResolution::AddonRequiredAskOwner {
                    addon_id: AddonId::Blender,
                    hand_coded_substitute_allowed: false,
                })
            );
            if let Some(b) = cat.get_mut(idx) {
                b.security_approved = true;
            }
            assert_eq!(
                resolve_real_tool_for_intent(on_cfg(), &cat, ToolIntent::CadOr3dModeling),
                Ok(ToolResolution::UseInstalledAddon {
                    addon_id: AddonId::Blender,
                    invoke_boundary: "worker:mcp:isolated-headless",
                    isolation_mode: IsolationMode::IsolatedSidecarOrSubprocess,
                    local_model_only_for_sensitive: false,
                })
            );

            // Tampered diary mount or copyleft in-process link fails closed loudly.
            if let Some(b) = cat.get_mut(idx) {
                b.diary_mount_allowed = true;
            }
            assert_eq!(
                resolve_real_tool_for_intent(on_cfg(), &cat, ToolIntent::CadOr3dModeling),
                Err(AddonError::BoundaryViolation)
            );
            if let Some(b) = cat.get_mut(idx) {
                b.diary_mount_allowed = false;
                b.isolation_mode = IsolationMode::InProcessLink;
            }
            assert_eq!(
                resolve_real_tool_for_intent(on_cfg(), &cat, ToolIntent::CadOr3dModeling),
                Err(AddonError::CopyleftLinkForbidden)
            );
        }
    }
}
