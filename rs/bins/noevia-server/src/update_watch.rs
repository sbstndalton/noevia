//! Daily update watch table, fail-closed 1-tap apply gate, authoritative receipt store
//! with revocation tombstones and single-use atomic burn, and fail-closed Axum handler layer
//! (Goal Item 30 Slices 1–2).
//!
//! Strictly OFF by default (`NOEVIA_UPDATE_WATCH` unset or empty) and NOT wired to any live
//! route. Pure in-memory policy and handler logic: zero downloads, zero auto-updates, zero
//! `std::fs`, zero `std::process::Command`, zero network calls, zero live Novie edits.

use crate::addon_catalogue::AddonId;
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

/// Environment switch enabling the daily update watch table and apply gate (unset or empty = OFF).
pub const UPDATE_WATCH_ENV: &str = "NOEVIA_UPDATE_WATCH";

/// Hard bounds preventing unbounded memory growth or malformed inputs.
pub const MAX_TABLE_ROWS: usize = 64;
pub const MAX_VERSION_REF_LEN: usize = 64;
pub const MAX_RECEIPT_ID_LEN: usize = 64;
pub const MAX_RECEIPTS: usize = 128;
pub const MAX_RECEIPT_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1000;
pub const SHA256_HEX_LEN: usize = 64;
pub const COMMIT_SHA1_HEX_LEN: usize = 40;
pub const MAX_UPDATE_WATCH_REQUEST_BYTES: usize = 32 * 1024;

/// Security headers stamped on EVERY update-watch handler response.
pub const UPDATE_WATCH_CACHE_CONTROL: &str = "no-store";
pub const UPDATE_WATCH_X_CONTENT_TYPE_OPTIONS: &str = "nosniff";
pub const UPDATE_WATCH_X_FRAME_OPTIONS: &str = "DENY";
pub const UPDATE_WATCH_CSP: &str = "default-src 'none'; frame-ancestors 'none'";
pub const UPDATE_WATCH_REFERRER_POLICY: &str = "no-referrer";

/// Feature flag configuration (strictly OFF by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpdateWatchConfig {
    pub enabled: bool,
}

impl UpdateWatchConfig {
    /// Parse `NOEVIA_UPDATE_WATCH` via a lookup closure.
    /// Unset or `""` -> OFF (`enabled: false`); `"1"` -> ON; anything else -> fail closed.
    pub fn from_lookup<F>(get: &F) -> Result<Self, UpdateWatchError>
    where
        F: Fn(&str) -> Option<String>,
    {
        match get(UPDATE_WATCH_ENV) {
            None => Ok(Self { enabled: false }),
            Some(val) if val.is_empty() => Ok(Self { enabled: false }),
            Some(val) if val == "1" => Ok(Self { enabled: true }),
            Some(_) => Err(UpdateWatchError::InvalidConfig),
        }
    }

    pub fn from_env() -> Result<Self, UpdateWatchError> {
        match std::env::var_os(UPDATE_WATCH_ENV) {
            None => Ok(Self { enabled: false }),
            Some(os_val) => {
                let s = os_val.to_str().ok_or(UpdateWatchError::InvalidConfig)?;
                Self::from_lookup(&|_| Some(s.to_owned()))
            }
        }
    }
}

/// Structured fail-closed error returned by update table building and apply gating.
/// Never echoes raw refs, environment values, or receipt IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateWatchError {
    InvalidConfig,
    Disabled,
    UnknownComponent,
    DuplicateComponent,
    TooManyComponents,
    InvalidVersionRef,
    AutoApplyForbidden,
    NoUpdateAvailable,
    OwnerTapRequired,
    UnpinnedDigest,
    SecurityReviewRequired,
    NovieConsentRequired,
    InvalidReceipt,
    StatePoisoned,
}

impl UpdateWatchError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::Disabled => "disabled",
            Self::UnknownComponent => "unknown_component",
            Self::DuplicateComponent => "duplicate_component",
            Self::TooManyComponents => "too_many_components",
            Self::InvalidVersionRef => "invalid_version_ref",
            Self::AutoApplyForbidden => "auto_apply_forbidden",
            Self::NoUpdateAvailable => "no_update_available",
            Self::OwnerTapRequired => "owner_tap_required",
            Self::UnpinnedDigest => "unpinned_digest",
            Self::SecurityReviewRequired => "security_review_required",
            Self::NovieConsentRequired => "novie_consent_required",
            Self::InvalidReceipt => "invalid_receipt",
            Self::StatePoisoned => "state_poisoned",
        }
    }
}

impl fmt::Display for UpdateWatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for UpdateWatchError {}

/// Tracked software components eligible for the daily update table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "addonId", rename_all = "snake_case")]
pub enum TrackedComponent {
    Noevia,
    T3Code,
    LlamaForkThing,
    OpenCode,
    OpenBotDuet,
    Hermes,
    CuratedAddon(AddonId),
}

impl TrackedComponent {
    pub const fn is_curated(self) -> bool {
        !matches!(self, Self::CuratedAddon(AddonId::Unknown))
    }

    /// Deterministic ordering key for daily table rows.
    pub const fn sort_key(self) -> (u8, u8) {
        match self {
            Self::Noevia => (0, 0),
            Self::T3Code => (1, 0),
            Self::LlamaForkThing => (2, 0),
            Self::OpenCode => (3, 0),
            Self::OpenBotDuet => (4, 0),
            Self::Hermes => (5, 0),
            Self::CuratedAddon(AddonId::Himalaya) => (6, 0),
            Self::CuratedAddon(AddonId::VaultwardenBitwarden) => (6, 1),
            Self::CuratedAddon(AddonId::BrowserOs) => (6, 2),
            Self::CuratedAddon(AddonId::VectorCraftDesignCraft) => (6, 3),
            Self::CuratedAddon(AddonId::Blender) => (6, 4),
            Self::CuratedAddon(AddonId::Unknown) => (255, 255),
        }
    }

    /// Effective Novie-runtime impact flag.
    /// `Hermes` ALWAYS affects Novie's runtime ("Hermes asks Novie 1st").
    pub const fn affects_novie_runtime(self, targets_live_novie_runtime: bool) -> bool {
        matches!(self, Self::Hermes) || targets_live_novie_runtime
    }
}

fn is_ascii_digits(s: &str, min_len: usize, max_len: usize) -> bool {
    (min_len..=max_len).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_v_date_ref(raw: &str) -> bool {
    // Matches `V<major>-MMDD` or `V<major>-MMDD.<N>` where major >= 1 and N >= 2,
    // aligned with `tools/check-version.py`.
    let Some(rest) = raw.strip_prefix('V') else {
        return false;
    };
    let Some((major, date_and_opt)) = rest.split_once('-') else {
        return false;
    };
    if !is_ascii_digits(major, 1, 4) || major.starts_with('0') {
        return false;
    }
    let (mmdd, opt_rev) = match date_and_opt.split_once('.') {
        Some((d, rev)) => (d, Some(rev)),
        None => (date_and_opt, None),
    };
    if mmdd.len() != 4 || !mmdd.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let (Some(mm_s), Some(dd_s)) = (mmdd.get(..2), mmdd.get(2..4)) else {
        return false;
    };
    let Ok(mm) = mm_s.parse::<u8>() else {
        return false;
    };
    let Ok(dd) = dd_s.parse::<u8>() else {
        return false;
    };
    if !(1..=12).contains(&mm) || dd < 1 {
        return false;
    }
    let max_day = match mm {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if dd > max_day {
        return false;
    }
    match opt_rev {
        None => true,
        Some(rev) => {
            is_ascii_digits(rev, 1, 4)
                && !rev.starts_with('0')
                && rev.parse::<u16>().is_ok_and(|n| n >= 2)
        }
    }
}

fn is_valid_semver(raw: &str) -> bool {
    let body = raw.strip_prefix('v').unwrap_or(raw);
    let (core, pre) = match body.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (body, None),
    };
    let mut parts = core.split('.');
    let (Some(maj), Some(min), Some(pat), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    for p in [maj, min, pat] {
        if !is_ascii_digits(p, 1, 6) || (p.len() > 1 && p.starts_with('0')) {
            return false;
        }
    }
    if let Some(prerelease) = pre {
        if prerelease.is_empty() {
            return false;
        }
        for seg in prerelease.split('.') {
            if seg.is_empty()
                || !seg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return false;
            }
            if seg.len() > 1
                && seg.starts_with('0')
                && seg.bytes().all(|b| b.is_ascii_digit())
            {
                return false;
            }
        }
    }
    true
}

fn is_valid_commit_sha1(raw: &str) -> bool {
    raw.len() == COMMIT_SHA1_HEX_LEN
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && !raw.bytes().all(|b| b == b'0')
}

/// Validated, pinned version reference (`V<major>-MMDD[.N]` with major >= 1 and N >= 2,
/// strict canonical SemVer 2.0.0 without leading `'v'`, or lowercase 40-hex commit SHA-1).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct SafeVersionRef(String);

impl SafeVersionRef {
    pub fn try_new(raw: &str) -> Result<Self, UpdateWatchError> {
        if raw.is_empty() || raw.len() > MAX_VERSION_REF_LEN {
            return Err(UpdateWatchError::InvalidVersionRef);
        }
        if !raw.is_ascii() || raw.bytes().any(|b| b <= 0x20 || b == 0x7F || b == b':') {
            return Err(UpdateWatchError::InvalidVersionRef);
        }
        let lower = raw.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "latest" | "head" | "main" | "master" | "edge" | "nightly" | "stable"
        ) {
            return Err(UpdateWatchError::InvalidVersionRef);
        }
        if is_v_date_ref(raw) || is_valid_commit_sha1(raw) {
            Ok(Self(raw.to_owned()))
        } else if is_valid_semver(raw) {
            let canonical = raw.strip_prefix('v').unwrap_or(raw);
            Ok(Self(canonical.to_owned()))
        } else {
            Err(UpdateWatchError::InvalidVersionRef)
        }
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

/// Input entry used to construct one row of the deterministic daily update table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComponentVersionInput {
    pub component: TrackedComponent,
    pub current_ref: String,
    pub latest_ref: String,
    pub targets_live_novie_runtime: bool,
}

/// One deterministic row in the daily update table (`auto_apply_allowed` is ALWAYS `false`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTableRow {
    pub component: TrackedComponent,
    pub current_ref: SafeVersionRef,
    pub latest_ref: SafeVersionRef,
    pub update_available: bool,
    pub affects_novie_runtime: bool,
    pub requires_novie_yes: bool,
    pub requires_security_review: bool,
    pub requires_owner_tap: bool,
    pub auto_apply_allowed: bool,
}

fn validate_and_canonicalize_entries(
    inputs: &[ComponentVersionInput],
) -> Result<Vec<ComponentVersionInput>, UpdateWatchError> {
    if inputs.len() > MAX_TABLE_ROWS {
        return Err(UpdateWatchError::TooManyComponents);
    }
    let mut seen = HashSet::with_capacity(inputs.len());
    let mut out = Vec::with_capacity(inputs.len());
    for input in inputs {
        if !input.component.is_curated() {
            return Err(UpdateWatchError::UnknownComponent);
        }
        if !seen.insert(input.component) {
            return Err(UpdateWatchError::DuplicateComponent);
        }
        let current_ref = SafeVersionRef::try_new(&input.current_ref)?;
        let latest_ref = SafeVersionRef::try_new(&input.latest_ref)?;
        out.push(ComponentVersionInput {
            component: input.component,
            current_ref: current_ref.as_str().to_owned(),
            latest_ref: latest_ref.as_str().to_owned(),
            targets_live_novie_runtime: input.targets_live_novie_runtime,
        });
    }
    out.sort_by_key(|e| e.component.sort_key());
    Ok(out)
}

/// Build the deterministically sorted daily update table (pure in-memory; zero network/disk I/O).
pub fn build_daily_update_table(
    config: UpdateWatchConfig,
    inputs: &[ComponentVersionInput],
) -> Result<Vec<UpdateTableRow>, UpdateWatchError> {
    if !config.enabled {
        return Err(UpdateWatchError::Disabled);
    }
    let canonical = validate_and_canonicalize_entries(inputs)?;
    let mut rows = Vec::with_capacity(canonical.len());

    for input in canonical {
        let current_ref = SafeVersionRef::try_new(&input.current_ref)?;
        let latest_ref = SafeVersionRef::try_new(&input.latest_ref)?;
        let update_available = current_ref != latest_ref;
        let affects_novie_runtime = input
            .component
            .affects_novie_runtime(input.targets_live_novie_runtime);

        rows.push(UpdateTableRow {
            component: input.component,
            current_ref,
            latest_ref,
            update_available,
            affects_novie_runtime,
            requires_novie_yes: affects_novie_runtime,
            requires_security_review: update_available,
            requires_owner_tap: update_available,
            auto_apply_allowed: false,
        });
    }

    Ok(rows)
}

/// Authoritative server-owned registry of tracked component versions and runtime impact flags.
/// HTTP clients can never override `currentRef` or `targetsLiveNovieRuntime`.
#[derive(Clone, Default)]
pub struct UpdateWatchRegistry(Arc<Mutex<Vec<ComponentVersionInput>>>);

impl UpdateWatchRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_entries(entries: Vec<ComponentVersionInput>) -> Result<Self, UpdateWatchError> {
        let canonical = validate_and_canonicalize_entries(&entries)?;
        Ok(Self(Arc::new(Mutex::new(canonical))))
    }

    pub fn replace_entries(
        &self,
        entries: Vec<ComponentVersionInput>,
    ) -> Result<(), UpdateWatchError> {
        let canonical = validate_and_canonicalize_entries(&entries)?;
        let mut guard = self.0.lock().map_err(|_| UpdateWatchError::StatePoisoned)?;
        *guard = canonical;
        Ok(())
    }

    pub fn snapshot(&self) -> Result<Vec<ComponentVersionInput>, UpdateWatchError> {
        let guard = self.0.lock().map_err(|_| UpdateWatchError::StatePoisoned)?;
        Ok(guard.clone())
    }
}

/// Authoritative server clock returning epoch milliseconds.
pub type UpdateClock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// Default production server clock backed by [`SystemTime::now`].
/// Fails closed to `u64::MAX` on impossible overflow/skew so expired receipts cannot validate.
pub fn system_clock_ms() -> UpdateClock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| u64::try_from(d.as_millis()).ok())
            .unwrap_or(u64::MAX)
    })
}

/// Kind of server-verified approval receipt required by [`UpdateApplyGate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptKind {
    SecurityReview,
    NovieYes,
}

/// Grouped parameters for [`UpdateReceiptStore::register_receipt`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegisterReceiptInput<'a> {
    pub receipt_id: &'a str,
    pub kind: ReceiptKind,
    pub component: TrackedComponent,
    pub target_ref: &'a str,
    pub pinned_ref: &'a str,
    pub ttl_ms: u64,
    pub now_ms: u64,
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
    if raw.is_empty() || raw.trim() != raw {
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

fn ct_eq_str(a: &str, b: &str) -> bool {
    let ha = server_auth::js::digest(a);
    let hb = server_auth::js::digest(b);
    server_auth::js::ct_eq(&ha, &hb)
}

struct VerifyAndBurnInput<'a> {
    component: TrackedComponent,
    target_ref: &'a str,
    pinned_sha256: &'a str,
    affects_novie_runtime: bool,
    security_review_receipt_id: &'a str,
    novie_yes_receipt_id: Option<&'a str>,
    now_ms: u64,
}

struct StoredUpdateReceipt {
    receipt_id: String,
    kind: ReceiptKind,
    component: TrackedComponent,
    target_ref: String,
    pinned_sha256: String,
    issued_at_ms: u64,
    expires_at_ms: u64,
    revoked: bool,
    consumed: bool,
}

#[derive(Default)]
struct UpdateReceiptStoreInner {
    entries: Vec<StoredUpdateReceipt>,
}

impl UpdateReceiptStoreInner {
    fn prune_expired(&mut self, now_ms: u64) {
        // Avoid purging active receipts or tombstones on the fail-closed `u64::MAX` clock fallback;
        // `verify_index_locked` still rejects all entries when `now_ms == u64::MAX`.
        if now_ms == u64::MAX {
            return;
        }
        // Retain unexpired revoked/consumed tombstones until original TTL expires so receipt IDs
        // cannot be reused inside their TTL window.
        self.entries.retain(|e| e.expires_at_ms > now_ms);
    }

    fn verify_index_locked(
        &self,
        receipt_id: &str,
        kind: ReceiptKind,
        component: TrackedComponent,
        target_ref: &str,
        pinned_sha256: &str,
        now_ms: u64,
    ) -> Option<usize> {
        let mut matched_idx: Option<usize> = None;
        // Full scan without early exit to avoid timing leaks on receipt lookup.
        for (idx, entry) in self.entries.iter().enumerate() {
            let id_eq = ct_eq_str(&entry.receipt_id, receipt_id);
            let ref_eq = ct_eq_str(&entry.target_ref, target_ref);
            let sha_eq = ct_eq_str(&entry.pinned_sha256, pinned_sha256);
            if id_eq
                && ref_eq
                && sha_eq
                && entry.kind == kind
                && entry.component == component
                && !entry.revoked
                && !entry.consumed
                && entry.issued_at_ms <= now_ms
                && now_ms < entry.expires_at_ms
            {
                matched_idx = Some(idx);
            }
        }
        matched_idx
    }

    fn verify_and_burn_locked(
        &mut self,
        input: VerifyAndBurnInput<'_>,
    ) -> Result<Option<String>, UpdateWatchError> {
        self.prune_expired(input.now_ms);

        let Some(sec_idx) = self.verify_index_locked(
            input.security_review_receipt_id,
            ReceiptKind::SecurityReview,
            input.component,
            input.target_ref,
            input.pinned_sha256,
            input.now_ms,
        ) else {
            return Err(UpdateWatchError::SecurityReviewRequired);
        };

        let novie_match = if input.affects_novie_runtime {
            let Some(nid) = input.novie_yes_receipt_id else {
                return Err(UpdateWatchError::NovieConsentRequired);
            };
            let Some(novie_idx) = self.verify_index_locked(
                nid,
                ReceiptKind::NovieYes,
                input.component,
                input.target_ref,
                input.pinned_sha256,
                input.now_ms,
            ) else {
                return Err(UpdateWatchError::NovieConsentRequired);
            };
            if novie_idx == sec_idx {
                return Err(UpdateWatchError::NovieConsentRequired);
            }
            Some((novie_idx, nid.to_owned()))
        } else {
            None
        };

        // Atomically burn all required receipts only after every check succeeded.
        if let Some(entry) = self.entries.get_mut(sec_idx) {
            entry.consumed = true;
        }
        let verified_novie_id = if let Some((novie_idx, nid)) = novie_match {
            if let Some(entry) = self.entries.get_mut(novie_idx) {
                entry.consumed = true;
            }
            Some(nid)
        } else {
            None
        };

        Ok(verified_novie_id)
    }
}

/// Server-owned store of verified security-review and Novie-consent update receipts.
/// Enforces single-use atomic burn on approved apply and retains revocation/consumption
/// tombstones until original TTL expiry.
#[derive(Clone, Default)]
pub struct UpdateReceiptStore(Arc<Mutex<UpdateReceiptStoreInner>>);

impl UpdateReceiptStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_receipt(
        &self,
        input: RegisterReceiptInput<'_>,
    ) -> Result<String, UpdateWatchError> {
        if !input.component.is_curated()
            || !is_valid_receipt_id(input.receipt_id)
            || input.ttl_ms == 0
            || input.ttl_ms > MAX_RECEIPT_TTL_MS
        {
            return Err(UpdateWatchError::InvalidReceipt);
        }
        let target = SafeVersionRef::try_new(input.target_ref)?;
        let pinned_sha256 =
            parse_pinned_sha256(input.pinned_ref).ok_or(UpdateWatchError::UnpinnedDigest)?;
        let expires_at_ms = input
            .now_ms
            .checked_add(input.ttl_ms)
            .ok_or(UpdateWatchError::InvalidReceipt)?;
        let mut guard = self.0.lock().map_err(|_| UpdateWatchError::StatePoisoned)?;
        guard.prune_expired(input.now_ms);
        // Checks active entries AND unexpired revoked/consumed tombstones.
        if guard.entries.iter().any(|e| e.receipt_id == input.receipt_id)
            || guard.entries.len() >= MAX_RECEIPTS
        {
            return Err(UpdateWatchError::InvalidReceipt);
        }
        guard.entries.push(StoredUpdateReceipt {
            receipt_id: input.receipt_id.to_owned(),
            kind: input.kind,
            component: input.component,
            target_ref: target.as_str().to_owned(),
            pinned_sha256: pinned_sha256.clone(),
            issued_at_ms: input.now_ms,
            expires_at_ms,
            revoked: false,
            consumed: false,
        });
        Ok(pinned_sha256)
    }

    pub fn revoke_receipt(&self, receipt_id: &str) -> Result<bool, UpdateWatchError> {
        let mut guard = self.0.lock().map_err(|_| UpdateWatchError::StatePoisoned)?;
        let mut revoked = false;
        for entry in &mut guard.entries {
            if entry.receipt_id == receipt_id && !entry.revoked && !entry.consumed {
                entry.revoked = true;
                revoked = true;
            }
        }
        Ok(revoked)
    }

    pub fn active_count(&self, now_ms: u64) -> Result<usize, UpdateWatchError> {
        let guard = self.0.lock().map_err(|_| UpdateWatchError::StatePoisoned)?;
        Ok(guard
            .entries
            .iter()
            .filter(|e| {
                !e.revoked && !e.consumed && e.issued_at_ms <= now_ms && now_ms < e.expires_at_ms
            })
            .count())
    }
}

/// Request evaluated by [`UpdateApplyGate::evaluate_apply`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateApplyRequest {
    pub component: TrackedComponent,
    pub current_ref: String,
    pub target_ref: String,
    pub targets_live_novie_runtime: bool,
    pub pinned_sha256: String,
    pub auto_apply_requested: bool,
    pub owner_tap: bool,
    pub security_review_receipt_id: String,
    pub novie_yes_receipt_id: Option<String>,
}

/// Approved 1-tap update decision (pure record — performs zero downloads or installs).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateApplyApproved {
    pub component: TrackedComponent,
    pub from_ref: SafeVersionRef,
    pub to_ref: SafeVersionRef,
    pub pinned_sha256: String,
    pub affects_novie_runtime: bool,
    pub auto_apply_allowed: bool,
    pub security_review_receipt_id: String,
    pub novie_yes_receipt_id: Option<String>,
}

/// Fail-closed gate enforcing 1-tap owner approval, security review, pinned SHA-256,
/// single-use atomic receipt burn, and "Hermes asks Novie 1st" whenever
/// `affects_novie_runtime == true`.
#[derive(Clone)]
pub struct UpdateApplyGate {
    receipts: UpdateReceiptStore,
}

impl UpdateApplyGate {
    pub fn new(receipts: UpdateReceiptStore) -> Self {
        Self { receipts }
    }

    pub fn receipts(&self) -> &UpdateReceiptStore {
        &self.receipts
    }

    pub fn evaluate_apply(
        &self,
        config: UpdateWatchConfig,
        req: &UpdateApplyRequest,
        clock: &UpdateClock,
    ) -> Result<UpdateApplyApproved, UpdateWatchError> {
        if !config.enabled {
            return Err(UpdateWatchError::Disabled);
        }
        if !req.component.is_curated() {
            return Err(UpdateWatchError::UnknownComponent);
        }
        // Hard invariant: auto-apply is NEVER permitted.
        if req.auto_apply_requested {
            return Err(UpdateWatchError::AutoApplyForbidden);
        }
        let current_ref = SafeVersionRef::try_new(&req.current_ref)?;
        let target_ref = SafeVersionRef::try_new(&req.target_ref)?;
        if current_ref == target_ref {
            return Err(UpdateWatchError::NoUpdateAvailable);
        }
        if !req.owner_tap {
            return Err(UpdateWatchError::OwnerTapRequired);
        }
        let pinned_sha256 =
            parse_pinned_sha256(&req.pinned_sha256).ok_or(UpdateWatchError::UnpinnedDigest)?;

        let affects_novie_runtime = req
            .component
            .affects_novie_runtime(req.targets_live_novie_runtime);

        let mut guard = self
            .receipts
            .0
            .lock()
            .map_err(|_| UpdateWatchError::StatePoisoned)?;
        let now_ms = clock();
        let verified_novie_id = guard.verify_and_burn_locked(VerifyAndBurnInput {
            component: req.component,
            target_ref: target_ref.as_str(),
            pinned_sha256: &pinned_sha256,
            affects_novie_runtime,
            security_review_receipt_id: &req.security_review_receipt_id,
            novie_yes_receipt_id: req.novie_yes_receipt_id.as_deref(),
            now_ms,
        })?;

        Ok(UpdateApplyApproved {
            component: req.component,
            from_ref: current_ref,
            to_ref: target_ref,
            pinned_sha256,
            affects_novie_runtime,
            auto_apply_allowed: false,
            security_review_receipt_id: req.security_review_receipt_id.clone(),
            novie_yes_receipt_id: verified_novie_id,
        })
    }
}

/// Session authenticator and authorization hook for [`update_watch_router`].
pub trait UpdateWatchAuth: Send + Sync {
    /// Extract verified identity from request headers (`401` if missing/invalid).
    fn authenticate(&self, headers: &HeaderMap) -> Result<Identity, StatusCode>;

    /// Fail-closed authorization predicate for authenticated owner browser sessions.
    fn is_authorized(&self, identity: &Identity) -> bool {
        !identity.user.disabled
            && identity.user.role == Role::Admin
            && identity.account_role == Role::Admin
    }
}

/// Authoritative shared state for [`update_watch_router`] (NOT mounted to any live route yet).
#[derive(Clone)]
pub struct UpdateWatchHttpState {
    pub config: UpdateWatchConfig,
    /// Exact canonical lowercase HTTPS origin permitted on `GET` and `POST` requests.
    pub expected_origin: String,
    pub auth: Arc<dyn UpdateWatchAuth>,
    /// Authoritative server-owned component version & runtime-impact registry.
    pub registry: UpdateWatchRegistry,
    /// Authoritative server-owned single-use approval receipt store.
    pub receipt_store: UpdateReceiptStore,
    /// Authoritative server clock for receipt expiry checks.
    pub clock: UpdateClock,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DailyTableResponse {
    rows: Vec<UpdateTableRow>,
    auto_apply_allowed: bool,
}

#[derive(Serialize)]
struct UpdateWatchErrorBody<'a> {
    error: &'a str,
}

fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(UPDATE_WATCH_CACHE_CONTROL),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static(UPDATE_WATCH_X_CONTENT_TYPE_OPTIONS),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static(UPDATE_WATCH_X_FRAME_OPTIONS),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(UPDATE_WATCH_CSP),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static(UPDATE_WATCH_REFERRER_POLICY),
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
    let body_bytes = serde_json::to_vec(&UpdateWatchErrorBody { error: code })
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
    state: &UpdateWatchHttpState,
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
    let raw_body = match axum::body::to_bytes(req.into_body(), MAX_UPDATE_WATCH_REQUEST_BYTES).await
    {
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

struct EvaluateApplyHttpRequest {
    component: TrackedComponent,
    target_ref: String,
    pinned_sha256: String,
    security_review_receipt_id: String,
    novie_yes_receipt_id: Option<String>,
}

impl<'de> Deserialize<'de> for EvaluateApplyHttpRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "component",
            "targetRef",
            "pinnedSha256",
            "securityReviewReceiptId",
            "novieYesReceiptId",
        ];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = EvaluateApplyHttpRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a strict JSON object with component, targetRef, pinnedSha256, securityReviewReceiptId, and optional novieYesReceiptId",
                )
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut component: Option<TrackedComponent> = None;
                let mut target_ref: Option<String> = None;
                let mut pinned_sha256: Option<String> = None;
                let mut security_review_receipt_id: Option<String> = None;
                let mut novie_yes_seen = false;
                let mut novie_yes_receipt_id: Option<String> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "component" => {
                            if component.is_some() {
                                return Err(de::Error::duplicate_field("component"));
                            }
                            component = Some(map.next_value()?);
                        }
                        "targetRef" => {
                            if target_ref.is_some() {
                                return Err(de::Error::duplicate_field("targetRef"));
                            }
                            target_ref = Some(map.next_value()?);
                        }
                        "pinnedSha256" => {
                            if pinned_sha256.is_some() {
                                return Err(de::Error::duplicate_field("pinnedSha256"));
                            }
                            pinned_sha256 = Some(map.next_value()?);
                        }
                        "securityReviewReceiptId" => {
                            if security_review_receipt_id.is_some() {
                                return Err(de::Error::duplicate_field("securityReviewReceiptId"));
                            }
                            security_review_receipt_id = Some(map.next_value()?);
                        }
                        "novieYesReceiptId" => {
                            if novie_yes_seen {
                                return Err(de::Error::duplicate_field("novieYesReceiptId"));
                            }
                            novie_yes_seen = true;
                            novie_yes_receipt_id = map.next_value()?;
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(EvaluateApplyHttpRequest {
                    component: component.ok_or_else(|| de::Error::missing_field("component"))?,
                    target_ref: target_ref.ok_or_else(|| de::Error::missing_field("targetRef"))?,
                    pinned_sha256: pinned_sha256
                        .ok_or_else(|| de::Error::missing_field("pinnedSha256"))?,
                    security_review_receipt_id: security_review_receipt_id
                        .ok_or_else(|| de::Error::missing_field("securityReviewReceiptId"))?,
                    novie_yes_receipt_id,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

/// `GET /daily-table`: returns the deterministically sorted daily update table from the
/// server-owned [`UpdateWatchRegistry`]. `autoApplyAllowed` is ALWAYS `false`.
/// Strictly OFF by default (`404` + security headers before touching method/auth).
pub async fn serve_update_watch_daily_table(
    State(state): State<UpdateWatchHttpState>,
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
    let snapshot = match state.registry.snapshot() {
        Ok(s) => s,
        Err(err) => return error_response(StatusCode::INTERNAL_SERVER_ERROR, err.code()),
    };
    match build_daily_update_table(state.config, &snapshot) {
        Ok(rows) => json_response(
            StatusCode::OK,
            &DailyTableResponse {
                rows,
                auto_apply_allowed: false,
            },
        ),
        Err(err @ UpdateWatchError::Disabled) => error_response(StatusCode::NOT_FOUND, err.code()),
        Err(err) => error_response(StatusCode::INTERNAL_SERVER_ERROR, err.code()),
    }
}

/// `POST /evaluate-apply`: evaluates a 1-tap apply request strictly against the server-owned
/// [`UpdateWatchRegistry`], [`UpdateReceiptStore`], and [`UpdateClock`].
/// Client-supplied `affectsNovieRuntime`, `targetsLiveNovieRuntime`, `currentRef`,
/// `securityReviewed`, `novieConsented`, `ownerTap`, `autoApplyRequested`, and timestamps are
/// rejected (`400`). Approved calls atomically burn their single-use receipt(s).
/// Strictly OFF by default (`404` + security headers before touching method/auth/body).
pub async fn serve_update_watch_evaluate_apply(
    State(state): State<UpdateWatchHttpState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return error_response(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::POST {
        return method_not_allowed("POST");
    }
    let _identity = match authenticate_and_check_origin_and_csrf(&state, req.headers(), true) {
        Ok(id) => id,
        Err(res) => return *res,
    };
    let parsed: EvaluateApplyHttpRequest = match read_bounded_json_body(req).await {
        Ok(v) => v,
        Err(res) => return *res,
    };
    if !parsed.component.is_curated() {
        return error_response(
            StatusCode::NOT_FOUND,
            UpdateWatchError::UnknownComponent.code(),
        );
    }
    let target_ref = match SafeVersionRef::try_new(&parsed.target_ref) {
        Ok(r) => r,
        Err(err) => return error_response(StatusCode::UNPROCESSABLE_ENTITY, err.code()),
    };
    let pinned_sha256 = match parse_pinned_sha256(&parsed.pinned_sha256) {
        Some(sha) => sha,
        None => {
            return error_response(
                StatusCode::UNPROCESSABLE_ENTITY,
                UpdateWatchError::UnpinnedDigest.code(),
            );
        }
    };

    // Strict lock ordering: registry first, then receipt_store. Sample clock inside lock.
    let reg_guard = match state.registry.0.lock() {
        Ok(g) => g,
        Err(_) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                UpdateWatchError::StatePoisoned.code(),
            );
        }
    };
    let Some(entry) = reg_guard
        .iter()
        .find(|e| e.component == parsed.component)
    else {
        return error_response(
            StatusCode::NOT_FOUND,
            UpdateWatchError::UnknownComponent.code(),
        );
    };
    let current_ref = match SafeVersionRef::try_new(&entry.current_ref) {
        Ok(r) => r,
        Err(err) => return error_response(StatusCode::INTERNAL_SERVER_ERROR, err.code()),
    };
    if current_ref == target_ref {
        return error_response(
            StatusCode::CONFLICT,
            UpdateWatchError::NoUpdateAvailable.code(),
        );
    }
    let affects_novie_runtime = entry
        .component
        .affects_novie_runtime(entry.targets_live_novie_runtime);

    let mut receipt_guard = match state.receipt_store.0.lock() {
        Ok(g) => g,
        Err(_) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                UpdateWatchError::StatePoisoned.code(),
            );
        }
    };
    let now_ms = (state.clock)();
    let verified_novie_id = match receipt_guard.verify_and_burn_locked(VerifyAndBurnInput {
        component: parsed.component,
        target_ref: target_ref.as_str(),
        pinned_sha256: &pinned_sha256,
        affects_novie_runtime,
        security_review_receipt_id: &parsed.security_review_receipt_id,
        novie_yes_receipt_id: parsed.novie_yes_receipt_id.as_deref(),
        now_ms,
    }) {
        Ok(nid) => nid,
        Err(err) => return error_response(StatusCode::FORBIDDEN, err.code()),
    };

    json_response(
        StatusCode::OK,
        &UpdateApplyApproved {
            component: parsed.component,
            from_ref: current_ref,
            to_ref: target_ref,
            pinned_sha256,
            affects_novie_runtime,
            auto_apply_allowed: false,
            security_review_receipt_id: parsed.security_review_receipt_id,
            novie_yes_receipt_id: verified_novie_id,
        },
    )
}

async fn serve_update_watch_not_found() -> Response<Body> {
    error_response(StatusCode::NOT_FOUND, "not_found")
}

/// Build the fail-closed update-watch Axum [`Router`] (NOT wired to any live server route yet).
pub fn update_watch_router(state: UpdateWatchHttpState) -> Router {
    Router::new()
        .route("/daily-table", any(serve_update_watch_daily_table))
        .route("/evaluate-apply", any(serve_update_watch_evaluate_apply))
        .fallback(serve_update_watch_not_found)
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    const SHA_A: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const SHA_B: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    const COMMIT_A: &str = "0123456789abcdef0123456789abcdef01234567";

    fn on_cfg() -> UpdateWatchConfig {
        UpdateWatchConfig { enabled: true }
    }

    fn clock_at(val: u64) -> (UpdateClock, Arc<AtomicU64>) {
        let cell = Arc::new(AtomicU64::new(val));
        let r = Arc::clone(&cell);
        (Arc::new(move || r.load(Ordering::SeqCst)), cell)
    }

    fn rcpt<'a>(
        receipt_id: &'a str,
        kind: ReceiptKind,
        component: TrackedComponent,
        target_ref: &'a str,
        pinned_ref: &'a str,
        ttl_ms: u64,
        now_ms: u64,
    ) -> RegisterReceiptInput<'a> {
        RegisterReceiptInput {
            receipt_id,
            kind,
            component,
            target_ref,
            pinned_ref,
            ttl_ms,
            now_ms,
        }
    }

    #[test]
    fn config_strictly_off_by_default_and_fails_closed() {
        assert!(!UpdateWatchConfig::default().enabled);
        assert_eq!(
            UpdateWatchConfig::from_lookup(&|_| None),
            Ok(UpdateWatchConfig { enabled: false })
        );
        assert_eq!(
            UpdateWatchConfig::from_lookup(&|_| Some(String::new())),
            Ok(UpdateWatchConfig { enabled: false })
        );
        assert_eq!(
            UpdateWatchConfig::from_lookup(&|_| Some("1".to_owned())),
            Ok(UpdateWatchConfig { enabled: true })
        );
        for bad in ["0", "true", "yes", " 1", "1 "] {
            assert_eq!(
                UpdateWatchConfig::from_lookup(&|_| Some(bad.to_owned())),
                Err(UpdateWatchError::InvalidConfig)
            );
        }
    }

    #[test]
    fn safe_version_ref_accepts_canonical_formats_and_matches_check_version_py(
    ) -> Result<(), UpdateWatchError> {
        for good in [
            "V1-0102",
            "V1-0229",
            "V1-0430",
            "V2-1231.2",
            "V78-0102.10",
            "1.2.3",
            "1.0.0-0",
            "1.0.0-0a",
            "1.0.0-rc.0",
            "v0.9.10-rc.1",
            COMMIT_A,
        ] {
            assert!(
                SafeVersionRef::try_new(good).is_ok(),
                "expected accept for {good}"
            );
        }
        // Canonical semver form strips optional leading 'v'.
        let with_v = SafeVersionRef::try_new("v1.0.0")?;
        let without_v = SafeVersionRef::try_new("1.0.0")?;
        assert_eq!(with_v, without_v);
        assert_eq!(with_v.as_str(), "1.0.0");

        let over_max = "1".repeat(MAX_VERSION_REF_LEN + 1);
        let upper_commit = "0123456789ABCDEF0123456789ABCDEF01234567";
        let short_commit = "0123456789abcdef0123456789abcdef0123456";
        let long_commit = "0123456789abcdef0123456789abcdef012345678";
        let bidi = "1.0.0\u{202E}";
        let non_ascii = "1.0.0-α";
        for bad in [
            "",
            "latest",
            "HEAD",
            "main",
            "master",
            "edge",
            "nightly",
            "stable",
            "STABLE",
            "V0-0101",
            "V01-0102",
            "V1-0102.0",
            "V1-0102.1",
            "V1-0102.02",
            "V1-1301",
            "V1-0132",
            "V1-0230",
            "V1-0231",
            "V1-0431",
            "V1-0631",
            "V1-0931",
            "V1-1131",
            "V1-0001",
            "V1-0100",
            "01.2.3",
            "1.2",
            "1.0.0-01",
            "1.0.0-alpha.001",
            "image:latest",
            "1.2.3 ",
            "1.2.3\n",
            "0000000000000000000000000000000000000000",
            upper_commit,
            short_commit,
            long_commit,
            over_max.as_str(),
            bidi,
            non_ascii,
        ] {
            assert_eq!(
                SafeVersionRef::try_new(bad),
                Err(UpdateWatchError::InvalidVersionRef),
                "expected reject for {bad:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn daily_update_table_is_deterministic_and_never_allows_auto_apply(
    ) -> Result<(), UpdateWatchError> {
        let inputs = vec![
            ComponentVersionInput {
                component: TrackedComponent::Hermes,
                current_ref: "0.9.0".to_owned(),
                latest_ref: "0.9.1".to_owned(),
                targets_live_novie_runtime: false, // Hermes STILL requires Novie yes!
            },
            ComponentVersionInput {
                component: TrackedComponent::CuratedAddon(AddonId::Blender),
                current_ref: "4.2.0".to_owned(),
                latest_ref: "4.2.0".to_owned(),
                targets_live_novie_runtime: false,
            },
            ComponentVersionInput {
                component: TrackedComponent::Noevia,
                current_ref: "V1-0101".to_owned(),
                latest_ref: "V1-0102".to_owned(),
                targets_live_novie_runtime: false,
            },
        ];

        assert_eq!(
            build_daily_update_table(UpdateWatchConfig::default(), &inputs),
            Err(UpdateWatchError::Disabled)
        );

        let rows = build_daily_update_table(on_cfg(), &inputs)?;
        assert_eq!(rows.len(), 3);
        let r0 = rows.first().ok_or(UpdateWatchError::InvalidConfig)?;
        let r1 = rows.get(1).ok_or(UpdateWatchError::InvalidConfig)?;
        let r2 = rows.get(2).ok_or(UpdateWatchError::InvalidConfig)?;

        // Sorted: Noevia -> Hermes -> Blender.
        assert_eq!(r0.component, TrackedComponent::Noevia);
        assert!(r0.update_available);
        assert!(!r0.affects_novie_runtime);
        assert!(!r0.requires_novie_yes);
        assert!(r0.requires_security_review);
        assert!(r0.requires_owner_tap);
        assert!(!r0.auto_apply_allowed);

        assert_eq!(r1.component, TrackedComponent::Hermes);
        assert!(r1.update_available);
        assert!(r1.affects_novie_runtime);
        assert!(r1.requires_novie_yes);
        assert!(!r1.auto_apply_allowed);

        assert_eq!(r2.component, TrackedComponent::CuratedAddon(AddonId::Blender));
        assert!(!r2.update_available);
        assert!(!r2.requires_security_review);
        assert!(!r2.requires_owner_tap);
        assert!(!r2.auto_apply_allowed);

        // Duplicate or Unknown rejected.
        let dup = vec![
            ComponentVersionInput {
                component: TrackedComponent::T3Code,
                current_ref: "1.0.0".to_owned(),
                latest_ref: "1.0.1".to_owned(),
                targets_live_novie_runtime: false,
            },
            ComponentVersionInput {
                component: TrackedComponent::T3Code,
                current_ref: "1.0.0".to_owned(),
                latest_ref: "1.0.2".to_owned(),
                targets_live_novie_runtime: false,
            },
        ];
        assert_eq!(
            build_daily_update_table(on_cfg(), &dup),
            Err(UpdateWatchError::DuplicateComponent)
        );
        let unk = vec![ComponentVersionInput {
            component: TrackedComponent::CuratedAddon(AddonId::Unknown),
            current_ref: "1.0.0".to_owned(),
            latest_ref: "1.0.1".to_owned(),
            targets_live_novie_runtime: false,
        }];
        assert_eq!(
            build_daily_update_table(on_cfg(), &unk),
            Err(UpdateWatchError::UnknownComponent)
        );
        Ok(())
    }

    #[test]
    fn apply_gate_enforces_no_auto_apply_owner_tap_digest_security_and_hermes_asks_novie_first(
    ) -> Result<(), UpdateWatchError> {
        let store = UpdateReceiptStore::new();
        let gate = UpdateApplyGate::new(store.clone());
        let (clock, now_ms) = clock_at(1_000_000);

        let sha_a_prefixed = format!("sha256:{SHA_A}");
        store.register_receipt(rcpt(
            "sec-hermes-001",
            ReceiptKind::SecurityReview,
            TrackedComponent::Hermes,
            "0.9.1",
            &sha_a_prefixed,
            60_000,
            1_000_000,
        ))?;
        store.register_receipt(rcpt(
            "novie-hermes-001",
            ReceiptKind::NovieYes,
            TrackedComponent::Hermes,
            "0.9.1",
            &sha_a_prefixed,
            60_000,
            1_000_000,
        ))?;

        let base_req = UpdateApplyRequest {
            component: TrackedComponent::Hermes,
            current_ref: "0.9.0".to_owned(),
            target_ref: "0.9.1".to_owned(),
            targets_live_novie_runtime: false, // Hermes STILL requires Novie yes!
            pinned_sha256: sha_a_prefixed,
            auto_apply_requested: false,
            owner_tap: true,
            security_review_receipt_id: "sec-hermes-001".to_owned(),
            novie_yes_receipt_id: Some("novie-hermes-001".to_owned()),
        };

        // Disabled -> Disabled.
        assert_eq!(
            gate.evaluate_apply(UpdateWatchConfig::default(), &base_req, &clock),
            Err(UpdateWatchError::Disabled)
        );

        // auto_apply_requested -> AutoApplyForbidden.
        let mut auto_req = base_req.clone();
        auto_req.auto_apply_requested = true;
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &auto_req, &clock),
            Err(UpdateWatchError::AutoApplyForbidden)
        );

        // owner_tap == false -> OwnerTapRequired.
        let mut no_tap = base_req.clone();
        no_tap.owner_tap = false;
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &no_tap, &clock),
            Err(UpdateWatchError::OwnerTapRequired)
        );

        // Same version -> NoUpdateAvailable.
        let mut same = base_req.clone();
        same.target_ref = "0.9.0".to_owned();
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &same, &clock),
            Err(UpdateWatchError::NoUpdateAvailable)
        );

        // Wrong digest / all-zero digest -> UnpinnedDigest or SecurityReviewRequired.
        let mut zero_sha = base_req.clone();
        zero_sha.pinned_sha256 =
            "sha256:0000000000000000000000000000000000000000000000000000000000000000".to_owned();
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &zero_sha, &clock),
            Err(UpdateWatchError::UnpinnedDigest)
        );
        let mut wrong_sha = base_req.clone();
        wrong_sha.pinned_sha256 = format!("sha256:{SHA_B}");
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &wrong_sha, &clock),
            Err(UpdateWatchError::SecurityReviewRequired)
        );

        // Missing or wrong Novie yes receipt on Hermes -> NovieConsentRequired
        // and MUST NOT burn sec-hermes-001!
        let mut no_novie = base_req.clone();
        no_novie.novie_yes_receipt_id = None;
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &no_novie, &clock),
            Err(UpdateWatchError::NovieConsentRequired)
        );
        let mut bad_novie = base_req.clone();
        bad_novie.novie_yes_receipt_id = Some("sec-hermes-001".to_owned()); // wrong ReceiptKind!
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &bad_novie, &clock),
            Err(UpdateWatchError::NovieConsentRequired)
        );
        assert_eq!(store.active_count(1_000_000)?, 2);

        // All gates pass -> Ok with auto_apply_allowed == false, and both receipts burned!
        let approved = gate.evaluate_apply(on_cfg(), &base_req, &clock)?;
        assert!(!approved.auto_apply_allowed);
        assert!(approved.affects_novie_runtime);
        assert_eq!(approved.pinned_sha256, SHA_A);
        assert_eq!(
            approved.novie_yes_receipt_id.as_deref(),
            Some("novie-hermes-001")
        );
        assert_eq!(store.active_count(1_000_000)?, 0);

        // Immediate replay fails closed because receipts were atomically burned.
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &base_req, &clock),
            Err(UpdateWatchError::SecurityReviewRequired)
        );
        // Consumed ID cannot be re-registered inside original TTL.
        assert_eq!(
            store.register_receipt(rcpt(
                "sec-hermes-001",
                ReceiptKind::SecurityReview,
                TrackedComponent::Hermes,
                "0.9.1",
                SHA_A,
                60_000,
                1_030_000,
            )),
            Err(UpdateWatchError::InvalidReceipt)
        );

        // Non-Novie component (T3Code) needs SecurityReview + owner_tap, NOT Novie yes.
        store.register_receipt(rcpt(
            "sec-t3-001",
            ReceiptKind::SecurityReview,
            TrackedComponent::T3Code,
            "1.2.3",
            SHA_B,
            60_000,
            1_000_000,
        ))?;
        let t3_req = UpdateApplyRequest {
            component: TrackedComponent::T3Code,
            current_ref: "1.2.2".to_owned(),
            target_ref: "1.2.3".to_owned(),
            targets_live_novie_runtime: false,
            pinned_sha256: SHA_B.to_owned(),
            auto_apply_requested: false,
            owner_tap: true,
            security_review_receipt_id: "sec-t3-001".to_owned(),
            novie_yes_receipt_id: None,
        };
        let t3_ok = gate.evaluate_apply(on_cfg(), &t3_req, &clock)?;
        assert!(!t3_ok.affects_novie_runtime);
        assert!(!t3_ok.auto_apply_allowed);
        assert_eq!(t3_ok.novie_yes_receipt_id, None);

        // Advance server clock past original TTL -> tombstone expires and ID can be re-registered.
        now_ms.store(1_061_000, Ordering::SeqCst);
        store.register_receipt(rcpt(
            "sec-hermes-001",
            ReceiptKind::SecurityReview,
            TrackedComponent::Hermes,
            "0.9.1",
            SHA_A,
            60_000,
            1_061_000,
        ))?;
        assert_eq!(store.active_count(1_061_000)?, 1);
        Ok(())
    }

    #[test]
    fn non_hermes_targeting_novie_runtime_and_v_prefix_canonicalization(
    ) -> Result<(), UpdateWatchError> {
        let inputs = vec![
            ComponentVersionInput {
                component: TrackedComponent::LlamaForkThing,
                current_ref: "v1.0.0".to_owned(),
                latest_ref: "1.0.0".to_owned(),
                targets_live_novie_runtime: true,
            },
            ComponentVersionInput {
                component: TrackedComponent::OpenCode,
                current_ref: "v2.0.0".to_owned(),
                latest_ref: "2.0.1".to_owned(),
                targets_live_novie_runtime: false,
            },
        ];
        let rows = build_daily_update_table(on_cfg(), &inputs)?;
        let llama_row = rows.first().ok_or(UpdateWatchError::InvalidConfig)?;
        assert_eq!(llama_row.component, TrackedComponent::LlamaForkThing);
        assert!(!llama_row.update_available);
        assert_eq!(llama_row.current_ref, llama_row.latest_ref);
        assert_eq!(llama_row.current_ref.as_str(), "1.0.0");
        assert!(llama_row.affects_novie_runtime);
        assert!(llama_row.requires_novie_yes);
        assert!(!llama_row.requires_security_review);
        assert!(!llama_row.requires_owner_tap);
        assert!(!llama_row.auto_apply_allowed);

        // Apply gate rejects v1.0.0 -> 1.0.0 as NoUpdateAvailable.
        let store = UpdateReceiptStore::new();
        let gate = UpdateApplyGate::new(store.clone());
        let (clock, _now_ms) = clock_at(1_000_000);
        let noop_req = UpdateApplyRequest {
            component: TrackedComponent::LlamaForkThing,
            current_ref: "v1.0.0".to_owned(),
            target_ref: "1.0.0".to_owned(),
            targets_live_novie_runtime: true,
            pinned_sha256: format!("sha256:{SHA_A}"),
            auto_apply_requested: false,
            owner_tap: true,
            security_review_receipt_id: "sec-llama-001".to_owned(),
            novie_yes_receipt_id: Some("novie-llama-001".to_owned()),
        };
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &noop_req, &clock),
            Err(UpdateWatchError::NoUpdateAvailable)
        );

        // Non-Hermes with targets_live_novie_runtime: true still requires NovieYes,
        // and canonicalized "v1.1.0" receipt binds cleanly to target_ref "1.1.0".
        store.register_receipt(rcpt(
            "sec-llama-001",
            ReceiptKind::SecurityReview,
            TrackedComponent::LlamaForkThing,
            "v1.1.0",
            SHA_A,
            60_000,
            1_000_000,
        ))?;
        let mut live_req = noop_req.clone();
        live_req.target_ref = "1.1.0".to_owned();
        live_req.novie_yes_receipt_id = None;
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &live_req, &clock),
            Err(UpdateWatchError::NovieConsentRequired)
        );

        store.register_receipt(rcpt(
            "novie-llama-001",
            ReceiptKind::NovieYes,
            TrackedComponent::LlamaForkThing,
            "1.1.0",
            SHA_A,
            60_000,
            1_000_000,
        ))?;
        live_req.novie_yes_receipt_id = Some("novie-llama-001".to_owned());
        let ok = gate.evaluate_apply(on_cfg(), &live_req, &clock)?;
        assert!(ok.affects_novie_runtime);
        assert_eq!(ok.from_ref.as_str(), "1.0.0");
        assert_eq!(ok.to_ref.as_str(), "1.1.0");
        assert!(!ok.auto_apply_allowed);

        // TooManyComponents enforced.
        let too_many: Vec<ComponentVersionInput> = (0..=MAX_TABLE_ROWS)
            .map(|_| ComponentVersionInput {
                component: TrackedComponent::Noevia,
                current_ref: "V1-0101".to_owned(),
                latest_ref: "V1-0102".to_owned(),
                targets_live_novie_runtime: false,
            })
            .collect();
        assert_eq!(
            build_daily_update_table(on_cfg(), &too_many),
            Err(UpdateWatchError::TooManyComponents)
        );
        Ok(())
    }

    #[test]
    fn receipt_store_bounds_expiry_tombstones_clock_fallback_and_replay_protection(
    ) -> Result<(), UpdateWatchError> {
        let store = UpdateReceiptStore::new();
        let gate = UpdateApplyGate::new(store.clone());
        let (clock, now_ms) = clock_at(1_000_000);

        // Unknown addon rejected on both register and evaluate.
        assert_eq!(
            store.register_receipt(rcpt(
                "sec-unk-001",
                ReceiptKind::SecurityReview,
                TrackedComponent::CuratedAddon(AddonId::Unknown),
                "1.0.0",
                SHA_A,
                60_000,
                1_000_000,
            )),
            Err(UpdateWatchError::InvalidReceipt)
        );
        let unk_req = UpdateApplyRequest {
            component: TrackedComponent::CuratedAddon(AddonId::Unknown),
            current_ref: "1.0.0".to_owned(),
            target_ref: "1.0.1".to_owned(),
            targets_live_novie_runtime: false,
            pinned_sha256: SHA_A.to_owned(),
            auto_apply_requested: false,
            owner_tap: true,
            security_review_receipt_id: "sec-unk-001".to_owned(),
            novie_yes_receipt_id: None,
        };
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &unk_req, &clock),
            Err(UpdateWatchError::UnknownComponent)
        );

        // Invalid receipt IDs, TTL bounds, and overflow fail closed.
        let over_id = "a".repeat(MAX_RECEIPT_ID_LEN + 1);
        for bad_id in ["abc", "-bad", "bad id", over_id.as_str()] {
            assert_eq!(
                store.register_receipt(rcpt(
                    bad_id,
                    ReceiptKind::SecurityReview,
                    TrackedComponent::T3Code,
                    "1.0.1",
                    SHA_A,
                    60_000,
                    1_000_000,
                )),
                Err(UpdateWatchError::InvalidReceipt),
                "expected reject for receipt_id={bad_id:?}"
            );
        }
        assert_eq!(
            store.register_receipt(rcpt(
                "sec-ttl-0",
                ReceiptKind::SecurityReview,
                TrackedComponent::T3Code,
                "1.0.1",
                SHA_A,
                0,
                1_000_000,
            )),
            Err(UpdateWatchError::InvalidReceipt)
        );
        assert_eq!(
            store.register_receipt(rcpt(
                "sec-ttl-big",
                ReceiptKind::SecurityReview,
                TrackedComponent::T3Code,
                "1.0.1",
                SHA_A,
                MAX_RECEIPT_TTL_MS + 1,
                1_000_000,
            )),
            Err(UpdateWatchError::InvalidReceipt)
        );
        assert_eq!(
            store.register_receipt(rcpt(
                "sec-overflow",
                ReceiptKind::SecurityReview,
                TrackedComponent::T3Code,
                "1.0.1",
                SHA_A,
                1000,
                u64::MAX - 500,
            )),
            Err(UpdateWatchError::InvalidReceipt)
        );

        // Register valid receipt, reject duplicate ID.
        store.register_receipt(rcpt(
            "sec-t3-main",
            ReceiptKind::SecurityReview,
            TrackedComponent::T3Code,
            "1.2.3",
            SHA_A,
            60_000,
            1_000_000,
        ))?;
        assert_eq!(
            store.register_receipt(rcpt(
                "sec-t3-main",
                ReceiptKind::SecurityReview,
                TrackedComponent::T3Code,
                "1.2.3",
                SHA_A,
                60_000,
                1_000_000,
            )),
            Err(UpdateWatchError::InvalidReceipt)
        );

        let req = UpdateApplyRequest {
            component: TrackedComponent::T3Code,
            current_ref: "1.2.2".to_owned(),
            target_ref: "1.2.3".to_owned(),
            targets_live_novie_runtime: false,
            pinned_sha256: SHA_A.to_owned(),
            auto_apply_requested: false,
            owner_tap: true,
            security_review_receipt_id: "sec-t3-main".to_owned(),
            novie_yes_receipt_id: None,
        };

        // Cross-component and cross-target_ref replay fail closed.
        let mut wrong_comp = req.clone();
        wrong_comp.component = TrackedComponent::OpenCode;
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &wrong_comp, &clock),
            Err(UpdateWatchError::SecurityReviewRequired)
        );
        let mut wrong_ref = req.clone();
        wrong_ref.target_ref = "1.2.4".to_owned();
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &wrong_ref, &clock),
            Err(UpdateWatchError::SecurityReviewRequired)
        );

        // Future-dated receipt rejected (now_ms < issued_at_ms).
        now_ms.store(999_999, Ordering::SeqCst);
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &req, &clock),
            Err(UpdateWatchError::SecurityReviewRequired)
        );

        // Transient u64::MAX clock fallback fails closed WITHOUT purging active receipts.
        now_ms.store(u64::MAX, Ordering::SeqCst);
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &req, &clock),
            Err(UpdateWatchError::SecurityReviewRequired)
        );
        assert_eq!(store.active_count(1_000_000)?, 1);

        // Valid at exact boundary (expires_at_ms - 1), burned on success; separate receipt
        // rejected at exact expiry (expires_at_ms).
        now_ms.store(1_059_999, Ordering::SeqCst);
        assert!(gate.evaluate_apply(on_cfg(), &req, &clock).is_ok());

        store.register_receipt(rcpt(
            "sec-t3-exp",
            ReceiptKind::SecurityReview,
            TrackedComponent::T3Code,
            "1.2.3",
            SHA_A,
            60_000,
            1_000_000,
        ))?;
        let mut exp_req = req.clone();
        exp_req.security_review_receipt_id = "sec-t3-exp".to_owned();
        now_ms.store(1_060_000, Ordering::SeqCst);
        assert_eq!(
            gate.evaluate_apply(on_cfg(), &exp_req, &clock),
            Err(UpdateWatchError::SecurityReviewRequired)
        );

        // Revocation invalidates active receipt immediately AND retains tombstone until TTL.
        let rev_store = UpdateReceiptStore::new();
        let rev_gate = UpdateApplyGate::new(rev_store.clone());
        now_ms.store(1_000_000, Ordering::SeqCst);
        rev_store.register_receipt(rcpt(
            "sec-rev-001",
            ReceiptKind::SecurityReview,
            TrackedComponent::T3Code,
            "1.2.3",
            SHA_A,
            60_000,
            1_000_000,
        ))?;
        assert!(rev_store.revoke_receipt("sec-rev-001")?);
        assert!(!rev_store.revoke_receipt("sec-rev-001")?);
        // Re-registering revoked ID before TTL expires MUST fail!
        assert_eq!(
            rev_store.register_receipt(rcpt(
                "sec-rev-001",
                ReceiptKind::SecurityReview,
                TrackedComponent::T3Code,
                "1.2.3",
                SHA_A,
                60_000,
                1_030_000,
            )),
            Err(UpdateWatchError::InvalidReceipt)
        );
        let mut rev_req = req;
        rev_req.security_review_receipt_id = "sec-rev-001".to_owned();
        assert_eq!(
            rev_gate.evaluate_apply(on_cfg(), &rev_req, &clock),
            Err(UpdateWatchError::SecurityReviewRequired)
        );
        // Once original TTL elapses, tombstone is pruned and ID may be registered again.
        rev_store.register_receipt(rcpt(
            "sec-rev-001",
            ReceiptKind::SecurityReview,
            TrackedComponent::T3Code,
            "1.2.3",
            SHA_A,
            60_000,
            1_060_000,
        ))?;

        // MAX_RECEIPTS enforced.
        let cap_store = UpdateReceiptStore::new();
        for i in 0..MAX_RECEIPTS {
            cap_store.register_receipt(rcpt(
                &format!("cap-{i:04}"),
                ReceiptKind::SecurityReview,
                TrackedComponent::T3Code,
                "1.2.3",
                SHA_A,
                60_000,
                1_000_000,
            ))?;
        }
        assert_eq!(
            cap_store.register_receipt(rcpt(
                "cap-overflow",
                ReceiptKind::SecurityReview,
                TrackedComponent::T3Code,
                "1.2.3",
                SHA_A,
                60_000,
                1_000_000,
            )),
            Err(UpdateWatchError::InvalidReceipt)
        );
        Ok(())
    }

    #[test]
    fn serde_rejects_unknown_fields_and_maps_unknown_addon() -> Result<(), serde_json::Error> {
        let bad_input = r#"{"component":{"kind":"hermes"},"currentRef":"0.9.0","latestRef":"0.9.1","targetsLiveNovieRuntime":false,"extra":true}"#;
        assert!(serde_json::from_str::<ComponentVersionInput>(bad_input).is_err());

        let bad_req = r#"{"component":{"kind":"t3_code"},"currentRef":"1.0.0","targetRef":"1.0.1","targetsLiveNovieRuntime":false,"pinnedSha256":"abc","autoApplyRequested":false,"ownerTap":true,"securityReviewReceiptId":"sec-1","novieYesReceiptId":null,"sneaky":1}"#;
        assert!(serde_json::from_str::<UpdateApplyRequest>(bad_req).is_err());

        let unknown_addon = r#"{"component":{"kind":"curated_addon","addonId":"not_a_real_addon"},"currentRef":"1.0.0","latestRef":"1.0.1","targetsLiveNovieRuntime":false}"#;
        let parsed: ComponentVersionInput = serde_json::from_str(unknown_addon)?;
        assert_eq!(
            parsed.component,
            TrackedComponent::CuratedAddon(AddonId::Unknown)
        );
        assert!(!parsed.component.is_curated());
        Ok(())
    }
}
