//! Read-only Diary diagnostics privacy boundary (Goal Item 64 Slices 1–4).
//!
//! Strictly OFF by default (`NOEVIA_DIARY_DIAG` unset or empty) and NOT wired to any live HTTP
//! route yet. Zero filesystem reads, zero network/egress calls, zero real Diary access.
//!
//! Encodes Novie's exact privacy contract at the type level:
//! - [`DiaryStructureSnapshot`]: table/schema metadata, counts, byte totals, timestamps, and
//!   health status ONLY — structurally incapable of carrying entry bodies, titles, prompt/reply
//!   text, default literals, usernames, or filenames/paths.
//! - [`SanitizedErrorLogEntry`]: strict allowlisted error event metadata (`timestamp_ms`, `code`,
//!   `subsystem`, `http_status`, `redacted_reason` from a fixed enum) — strips all arbitrary
//!   free-text, quotes, usernames, emails, tokens, and paths.
//! - [`SliceFixBrief`]: bounded delegate-path fix brief (`slice_scope`, `symptom_code`,
//!   `subsystem`, `http_status`, `redacted_reason`, `expected_behavior`) enforcing a strict byte
//!   cap and failing closed on unredacted text, paths, secrets, quotes, or multiline payloads.
//! - [`SliceDelegateEnvelope`]: combines a validated [`SliceFixBrief`] with a bounded allowlist
//!   of repo-relative code file paths, `synthetic_first` / testing-mode audit gate, and byte cap.
//! - [`DiaryFixAccessAuditRecord`]: metadata-only audit entry with zero Diary text or filenames.
//! - [`turn_off_cloud_exception_check`]: deterministic predicate retiring the cloud testing
//!   exception once `diary_mode_ready && novie_self_parse_ready`.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use axum::routing::any;
use axum::Router;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use server_auth::{Credential, Identity, Role};
use server_store::rusqlite::types::Value as SqlValue;
use server_store::rusqlite::Connection;
use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

/// Environment switch enabling read-only Diary diagnostics (unset or empty = OFF by default).
pub const DIARY_DIAG_ENV: &str = "NOEVIA_DIARY_DIAG";

/// Hard upper bounds enforced at construction time.
pub const MAX_TABLES: usize = 64;
pub const MAX_COLUMNS_PER_TABLE: usize = 64;
pub const MAX_TOKEN_LEN: usize = 64;
pub const MAX_SLICE_SCOPE_LEN: usize = 96;
pub const MAX_EXPECTED_BEHAVIOR_LEN: usize = 240;
pub const MAX_BRIEF_TOTAL_BYTES: usize = 512;
pub const MAX_LOG_ENTRIES: usize = 200;
pub const MAX_RAW_LOG_LINE_BYTES: usize = 4096;
pub const MAX_ALLOWED_FILES: usize = 8;
pub const MAX_ENVELOPE_TOTAL_BYTES: usize = 1024;
pub const MAX_AUDIT_ID_LEN: usize = 64;
pub const MAX_DELEGATE_BRIEF_REQUEST_BYTES: usize = 2048;
pub const MAX_PATCH_BYTES: usize = 64 * 1024;
pub const MAX_PATCH_LINES: usize = 800;
pub const MAX_PATCH_FILES: usize = MAX_ALLOWED_FILES;
pub const MAX_PATCH_REVIEW_REQUEST_BYTES: usize = MAX_PATCH_BYTES * 2 + 4096;
pub const PATCH_VERDICT_ACCEPTED: &str = "accepted_for_review";
pub const DEFAULT_LOG_LIMIT: usize = 50;
pub const MAX_QUERY_BYTES: usize = 64;

/// Additional forbidden path markers specifically enforced on returned cloud patches.
const FORBIDDEN_PATCH_PATH_EXTRA: &[&str] = &[
    "cargo.lock",
    "sshd",
    "ssh_config",
    "ssh_host_",
    "etc/ssh",
    "id_ecdsa",
    "cowork/state/diary",
    "notes to check",
    "home/novie",
    "~novie",
];

/// Forbidden Diary-content and private-secret substrings refused inside patch hunk lines.
const FORBIDDEN_PATCH_CONTENT_MARKERS: &[&str] = &[
    "noevia-diary",
    "diaryro",
    "cowork/state/diary",
    "notes to check",
    "diary.db",
    ".sqlite",
    "novie-home",
    "novie-memory",
    "opencloud-drive",
    "home/novie",
    "~novie",
    ".ssh/id_",
    "authorized_keys",
    "reddit-2027-01-01",
    "-----begin ",
    "authorization:",
    "bearer ",
    "password=",
    "api_key=",
    "api-key=",
    "glpat-",
    "aiza",
];

/// Security headers stamped on EVERY diagnostics HTTP response (`200`/`400`/`401`/`403`/`404`/etc.).
pub const DIARY_DIAG_CACHE_CONTROL: &str = "no-store";
pub const DIARY_DIAG_X_CONTENT_TYPE_OPTIONS: &str = "nosniff";
pub const DIARY_DIAG_X_FRAME_OPTIONS: &str = "DENY";
pub const DIARY_DIAG_CSP: &str = "default-src 'none'; frame-ancestors 'none'";
pub const DIARY_DIAG_REFERRER_POLICY: &str = "no-referrer";

/// Allowed repo-relative code file extensions inside `SliceDelegateEnvelope`.
const ALLOWED_CODE_EXTENSIONS: &[&str] = &[
    ".rs", ".ts", ".tsx", ".js", ".cjs", ".mjs", ".css", ".html", ".toml", ".json", ".sql",
];

/// Extra sensitive path markers refused in `SafeRepoCodePath`.
const FORBIDDEN_REPO_CODE_MARKERS: &[&str] = &[
    "reddit-2027-01-01",
    ".env",
    "secrets",
    "credentials",
    "novie-home",
    "novie-memory",
    "noevia-diary",
    "diaryro",
    "id_rsa",
    "id_ed25519",
    "authorized_keys",
    ".ssh",
    "opencloud-drive",
    ".pem",
    ".key",
];

/// Secret/token prefixes refused in codes, scopes, and fix briefs.
const FORBIDDEN_TOKEN_PREFIXES: &[&str] = &[
    "nvs_", "nv_", "sk-", "ghp_", "gho_", "ghu_", "ghs_", "eyj", "akia", "xoxb-", "xoxp-",
];

/// Path/file markers refused inside `slice_scope` and `expected_behavior`.
const FORBIDDEN_PATH_MARKERS: &[&str] = &[
    "/home/",
    "/var/",
    "/mnt/",
    "/users/",
    "/etc/",
    "~/",
    "opencloud-drive",
    "diary.db",
    ".sqlite",
    ".md",
    "bearer ",
    "bearer:",
    "authorization",
    "cookie",
    "set-cookie",
    "password",
    "secret",
];

/// Relative root directory names refused as the leading path segment in `SafeSliceScope`.
const FORBIDDEN_RELATIVE_ROOTS: &[&str] = &["home", "var", "mnt", "users", "etc"];

/// Structured error returned by diagnostics config, snapshot, log, and brief validation.
/// Never echoes rejected raw input values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiaryDiagError {
    InvalidConfig,
    SchemaInvalid,
    PrivacyViolation,
    Oversized,
    InvalidLogEvent,
    SqliteError,
}

impl DiaryDiagError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::SchemaInvalid => "schema_invalid",
            Self::PrivacyViolation => "privacy_violation",
            Self::Oversized => "oversized",
            Self::InvalidLogEvent => "invalid_log_event",
            Self::SqliteError => "sqlite_error",
        }
    }
}

impl fmt::Display for DiaryDiagError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for DiaryDiagError {}

/// Feature flag configuration for read-only Diary diagnostics (strictly OFF by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiaryDiagConfig {
    pub enabled: bool,
}

impl DiaryDiagConfig {
    /// Parse `NOEVIA_DIARY_DIAG` via a lookup closure.
    /// Unset or `""` -> OFF (`enabled: false`); `"1"` -> ON; anything else -> fail closed.
    pub fn from_lookup<F>(get: &F) -> Result<Self, DiaryDiagError>
    where
        F: Fn(&str) -> Option<String>,
    {
        match get(DIARY_DIAG_ENV) {
            None => Ok(Self { enabled: false }),
            Some(val) if val.is_empty() => Ok(Self { enabled: false }),
            Some(val) if val == "1" => Ok(Self { enabled: true }),
            Some(_) => Err(DiaryDiagError::InvalidConfig),
        }
    }

    pub fn from_env() -> Result<Self, DiaryDiagError> {
        Self::from_lookup(&|k| std::env::var(k).ok())
    }
}

/// Coarse health status reported in [`DiaryStructureSnapshot`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiaryHealthStatus {
    Ok,
    Degraded,
    Locked,
    Unavailable,
}

/// Allowlisted SQL column storage classes (never copies arbitrary SQL DDL strings or defaults).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SafeSqlType {
    Integer,
    Text,
    Real,
    Blob,
    Numeric,
    Any,
    Other,
}

impl SafeSqlType {
    fn from_declared(raw: &str) -> Self {
        let upper = raw.trim().to_ascii_uppercase();
        if upper.contains("INT") {
            Self::Integer
        } else if upper.contains("CHAR") || upper.contains("CLOB") || upper.contains("TEXT") {
            Self::Text
        } else if upper.contains("BLOB") {
            Self::Blob
        } else if upper.contains("REAL") || upper.contains("FLOA") || upper.contains("DOUB") {
            Self::Real
        } else if upper.contains("NUM") || upper.contains("DEC") || upper.contains("BOOL") {
            Self::Numeric
        } else if upper == "ANY" {
            Self::Any
        } else {
            Self::Other
        }
    }
}

/// Fixed subsystem allowlist for sanitized error logs and slice fix briefs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiarySubsystem {
    Vault,
    Handover,
    Sync,
    Storage,
    Connector,
    Index,
    Backup,
    Auth,
    Unknown,
}

impl DiarySubsystem {
    fn from_raw(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "vault" => Self::Vault,
            "handover" => Self::Handover,
            "sync" => Self::Sync,
            "storage" => Self::Storage,
            "connector" => Self::Connector,
            "index" => Self::Index,
            "backup" => Self::Backup,
            "auth" => Self::Auth,
            _ => Self::Unknown,
        }
    }
}

/// Fixed safe allowlist of error reasons. Unrecognized or free-text reasons collapse to `Redacted`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RedactedReason {
    Unauthorized,
    ForbiddenOrigin,
    CsrfMismatch,
    StepUpRequired,
    DiaryDisabled,
    RateLimited,
    StorageBusy,
    StorageUnavailable,
    Timeout,
    SchemaMismatch,
    IntegrityCheckFailed,
    QuotaExceeded,
    InvalidRequest,
    NetworkError,
    SerializationError,
    Redacted,
}

impl RedactedReason {
    pub fn from_raw_allowlist(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "unauthorized" => Self::Unauthorized,
            "forbidden_origin" => Self::ForbiddenOrigin,
            "csrf_mismatch" => Self::CsrfMismatch,
            "step_up_required" => Self::StepUpRequired,
            "diary_disabled" => Self::DiaryDisabled,
            "rate_limited" => Self::RateLimited,
            "storage_busy" => Self::StorageBusy,
            "storage_unavailable" => Self::StorageUnavailable,
            "timeout" => Self::Timeout,
            "schema_mismatch" => Self::SchemaMismatch,
            "integrity_check_failed" => Self::IntegrityCheckFailed,
            "quota_exceeded" => Self::QuotaExceeded,
            "invalid_request" => Self::InvalidRequest,
            "network_error" => Self::NetworkError,
            "serialization_error" => Self::SerializationError,
            _ => Self::Redacted,
        }
    }
}

/// Validated strict lowercase SQL identifier (`[a-z][a-z0-9_]{0,63}`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SafeIdentifier(String);

impl SafeIdentifier {
    pub fn try_new(raw: &str) -> Result<Self, DiaryDiagError> {
        if raw.is_empty() || raw.len() > MAX_TOKEN_LEN {
            return Err(DiaryDiagError::SchemaInvalid);
        }
        let mut chars = raw.bytes();
        let Some(first) = chars.next() else {
            return Err(DiaryDiagError::SchemaInvalid);
        };
        if !first.is_ascii_lowercase() {
            return Err(DiaryDiagError::SchemaInvalid);
        }
        if !chars.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
            return Err(DiaryDiagError::SchemaInvalid);
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Validated bounded error/symptom code token (`[A-Za-z0-9][A-Za-z0-9_.-]{0,63}`).
/// Rejects paths, quotes, emails, URLs, whitespace, and secret prefixes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SafeCodeToken(String);

impl SafeCodeToken {
    pub fn try_new(raw: &str) -> Result<Self, DiaryDiagError> {
        if raw.is_empty() || raw.len() > MAX_TOKEN_LEN {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        let lower = raw.to_ascii_lowercase();
        if FORBIDDEN_PATH_MARKERS.iter().any(|m| lower.contains(m)) {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if has_forbidden_token_prefix(&lower) {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        let mut bytes = raw.bytes();
        let Some(first) = bytes.next() else {
            return Err(DiaryDiagError::PrivacyViolation);
        };
        if !first.is_ascii_alphanumeric() {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if !bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')) {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if contains_long_opaque_run(raw, 32) {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Validated relative code/subsystem scope for a delegate-path fix brief.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SafeSliceScope(String);

impl SafeSliceScope {
    pub fn try_new(raw: &str) -> Result<Self, DiaryDiagError> {
        if raw.is_empty() {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if raw.len() > MAX_SLICE_SCOPE_LEN {
            return Err(DiaryDiagError::Oversized);
        }
        if raw.starts_with('/') || raw.starts_with('\\') || raw.contains("..") || raw.contains("://")
        {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        let lower = raw.to_ascii_lowercase();
        if FORBIDDEN_PATH_MARKERS.iter().any(|m| lower.contains(m))
            || FORBIDDEN_REPO_CODE_MARKERS
                .iter()
                .any(|m| lower.contains(m))
        {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        // Reject Windows drive prefixes like `C:` or `D:`.
        let mut b = raw.bytes();
        if let (Some(first), Some(second)) = (b.next(), b.next()) {
            if first.is_ascii_alphabetic() && second == b':' {
                return Err(DiaryDiagError::PrivacyViolation);
            }
        }
        if !raw
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'.' | b'/' | b':' | b'-'))
        {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        for seg in lower.split(['/', ':']) {
            if seg == "ssh"
                || FORBIDDEN_RELATIVE_ROOTS.contains(&seg)
                || has_forbidden_token_prefix(seg)
                || contains_long_opaque_run(seg, 32)
            {
                return Err(DiaryDiagError::PrivacyViolation);
            }
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Validated single-line ASCII summary for `SliceFixBrief::expected_behavior`.
/// Fails closed on quotes, multiline text, paths, emails, URLs, secrets, JSON/HTML, or blobs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SafeSummaryText(String);

impl SafeSummaryText {
    pub fn try_new(raw: &str) -> Result<Self, DiaryDiagError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if trimmed.len() > MAX_EXPECTED_BEHAVIOR_LEN {
            return Err(DiaryDiagError::Oversized);
        }
        // Single-line printable ASCII only; strictly forbid quotes, braces, brackets, slashes,
        // email '@', backticks, semicolons, and equals signs.
        if !trimmed.bytes().all(|b| {
            (0x20..=0x7e).contains(&b)
                && !matches!(
                    b,
                    b'\''
                        | b'"'
                        | b'`'
                        | b'/'
                        | b'\\'
                        | b'@'
                        | b'{'
                        | b'}'
                        | b'['
                        | b']'
                        | b'<'
                        | b'>'
                        | b';'
                        | b'='
                )
        }) {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if trimmed.contains("://") || trimmed.contains("..") {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        // Reject Windows drive prefixes anywhere in a whitespace-delimited token (e.g. `C:foo`).
        for word in trimmed.split_ascii_whitespace() {
            let mut wb = word.bytes();
            if let (Some(first), Some(second)) = (wb.next(), wb.next()) {
                if first.is_ascii_alphabetic() && second == b':' {
                    return Err(DiaryDiagError::PrivacyViolation);
                }
            }
        }
        let lower = trimmed.to_ascii_lowercase();
        if FORBIDDEN_PATH_MARKERS.iter().any(|m| lower.contains(m)) {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        for tok in lower.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-') {
            if has_forbidden_token_prefix(tok) {
                return Err(DiaryDiagError::PrivacyViolation);
            }
        }
        if contains_long_opaque_run(trimmed, 32) {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        Ok(Self(trimmed.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn has_forbidden_token_prefix(lower: &str) -> bool {
    FORBIDDEN_TOKEN_PREFIXES.iter().any(|p| {
        lower.starts_with(p)
            || lower.contains(&format!(".{p}"))
            || lower.contains(&format!("_{p}"))
            || lower.contains(&format!("-{p}"))
    })
}

fn contains_long_opaque_run(text: &str, max_run: usize) -> bool {
    let mut run = 0usize;
    let mut has_digit = false;
    let mut has_alpha = false;
    for b in text.bytes() {
        if b.is_ascii_alphanumeric()
            || matches!(b, b'+' | b'/' | b'-' | b'_' | b'.')
        {
            run = run.saturating_add(1);
            if b.is_ascii_digit() {
                has_digit = true;
            }
            if b.is_ascii_alphabetic() {
                has_alpha = true;
            }
            if run >= max_run && has_digit && has_alpha {
                return true;
            }
        } else {
            run = 0;
            has_digit = false;
            has_alpha = false;
        }
    }
    false
}

/// Column structure metadata ONLY — never includes `dflt_value` literals or sample values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ColumnStructureMeta {
    name: SafeIdentifier,
    declared_type: SafeSqlType,
    not_null: bool,
    primary_key: bool,
}

impl ColumnStructureMeta {
    pub fn try_new(
        name: &str,
        declared_type: SafeSqlType,
        not_null: bool,
        primary_key: bool,
    ) -> Result<Self, DiaryDiagError> {
        Ok(Self {
            name: SafeIdentifier::try_new(name)?,
            declared_type,
            not_null,
            primary_key,
        })
    }

    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    pub const fn declared_type(&self) -> SafeSqlType {
        self.declared_type
    }

    pub const fn not_null(&self) -> bool {
        self.not_null
    }

    pub const fn primary_key(&self) -> bool {
        self.primary_key
    }
}

/// Per-table schema & count metadata ONLY — never includes row content, titles, or filenames.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TableStructureMeta {
    name: SafeIdentifier,
    row_count: u64,
    columns: Vec<ColumnStructureMeta>,
}

impl TableStructureMeta {
    pub fn try_new(
        name: &str,
        row_count: u64,
        columns: Vec<ColumnStructureMeta>,
    ) -> Result<Self, DiaryDiagError> {
        if columns.len() > MAX_COLUMNS_PER_TABLE {
            return Err(DiaryDiagError::Oversized);
        }
        Ok(Self {
            name: SafeIdentifier::try_new(name)?,
            row_count,
            columns,
        })
    }

    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    pub const fn row_count(&self) -> u64 {
        self.row_count
    }

    pub fn columns(&self) -> &[ColumnStructureMeta] {
        &self.columns
    }
}

/// Aggregate numeric counts and byte totals ONLY — never contains text or paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DiaryCounts {
    pub entries: u64,
    pub attachments: u64,
    pub tags: u64,
    pub total_bytes: u64,
    pub attachment_bytes: u64,
}

/// Type-level privacy-safe Diary structure & counts snapshot.
/// Structurally incapable of storing entry bodies, titles, prompt/reply text, or filenames/paths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiaryStructureSnapshot {
    schema_version: u32,
    health: DiaryHealthStatus,
    captured_at_ms: u64,
    counts: DiaryCounts,
    last_write_at_ms: Option<u64>,
    tables: Vec<TableStructureMeta>,
}

impl DiaryStructureSnapshot {
    pub fn try_new(
        schema_version: u32,
        health: DiaryHealthStatus,
        captured_at_ms: u64,
        counts: DiaryCounts,
        last_write_at_ms: Option<u64>,
        tables: Vec<TableStructureMeta>,
    ) -> Result<Self, DiaryDiagError> {
        if tables.len() > MAX_TABLES {
            return Err(DiaryDiagError::Oversized);
        }
        let mut seen = HashSet::with_capacity(tables.len());
        for t in &tables {
            if !seen.insert(t.name.as_str()) {
                return Err(DiaryDiagError::SchemaInvalid);
            }
        }
        Ok(Self {
            schema_version,
            health,
            captured_at_ms,
            counts,
            last_write_at_ms,
            tables,
        })
    }

    pub const fn schema_version(&self) -> u32 {
        self.schema_version
    }

    pub const fn health(&self) -> DiaryHealthStatus {
        self.health
    }

    pub const fn captured_at_ms(&self) -> u64 {
        self.captured_at_ms
    }

    pub const fn counts(&self) -> DiaryCounts {
        self.counts
    }

    pub const fn last_write_at_ms(&self) -> Option<u64> {
        self.last_write_at_ms
    }

    pub fn tables(&self) -> &[TableStructureMeta] {
        &self.tables
    }
}

/// Build a [`DiaryStructureSnapshot`] from an already-opened read-only SQLite connection.
/// Never opens any filesystem path and never selects entry body, title, filename, path, or
/// column default expressions (`dflt_value`).
pub fn snapshot_from_sqlite(
    conn: &Connection,
    health: DiaryHealthStatus,
    captured_at_ms: u64,
) -> Result<DiaryStructureSnapshot, DiaryDiagError> {
    let user_version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|_| DiaryDiagError::SqliteError)?;
    let schema_version = u32::try_from(user_version).unwrap_or(0);

    let mut stmt = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .map_err(|_| DiaryDiagError::SqliteError)?;
    let table_names: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|_| DiaryDiagError::SqliteError)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| DiaryDiagError::SqliteError)?;
    drop(stmt);

    if table_names.len() > MAX_TABLES {
        return Err(DiaryDiagError::Oversized);
    }

    let mut tables = Vec::with_capacity(table_names.len());
    let mut counts = DiaryCounts::default();
    let mut last_write_at_ms: Option<u64> = None;

    for raw_table in table_names {
        let safe_table = SafeIdentifier::try_new(&raw_table)?;
        let table_ident = safe_table.as_str();

        // PRAGMA table_info reads ONLY: cid(0), name(1), type(2), notnull(3), pk(5).
        // Column 4 (dflt_value) is intentionally never read to prevent literal leakage.
        let pragma_sql = format!("PRAGMA table_info(\"{table_ident}\")");
        let mut p_stmt = conn
            .prepare(&pragma_sql)
            .map_err(|_| DiaryDiagError::SqliteError)?;
        let cols_raw: Vec<(String, String, i64, i64)> = p_stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(5)?,
                ))
            })
            .map_err(|_| DiaryDiagError::SqliteError)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| DiaryDiagError::SqliteError)?;
        drop(p_stmt);

        if cols_raw.len() > MAX_COLUMNS_PER_TABLE {
            return Err(DiaryDiagError::Oversized);
        }

        let mut col_names = HashSet::with_capacity(cols_raw.len());
        let mut columns = Vec::with_capacity(cols_raw.len());
        for (cname, ctype, notnull, pk) in cols_raw {
            let meta = ColumnStructureMeta::try_new(
                &cname,
                SafeSqlType::from_declared(&ctype),
                notnull != 0,
                pk != 0,
            )?;
            col_names.insert(meta.name().to_owned());
            columns.push(meta);
        }

        let count_sql = format!("SELECT COUNT(*) FROM \"{table_ident}\"");
        let raw_count: i64 = conn
            .query_row(&count_sql, [], |row| row.get(0))
            .map_err(|_| DiaryDiagError::SqliteError)?;
        let row_count = u64::try_from(raw_count).unwrap_or(0);

        match table_ident {
            "entries" => {
                counts.entries = row_count;
                if col_names.contains("body") {
                    let b = query_u64_sum(conn, "SELECT COALESCE(SUM(LENGTH(CAST(body AS BLOB))), 0) FROM \"entries\"")?;
                    counts.total_bytes = counts.total_bytes.saturating_add(b);
                } else if col_names.contains("size_bytes") {
                    let b = query_u64_sum(conn, "SELECT COALESCE(SUM(size_bytes), 0) FROM \"entries\"")?;
                    counts.total_bytes = counts.total_bytes.saturating_add(b);
                }
                if col_names.contains("updated_at") {
                    let max_ts = query_opt_max_u64(conn, "SELECT MAX(updated_at) FROM \"entries\"")?;
                    last_write_at_ms = match (last_write_at_ms, max_ts) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (Some(a), None) => Some(a),
                        (None, Some(b)) => Some(b),
                        (None, None) => None,
                    };
                }
            }
            "attachments" => {
                counts.attachments = row_count;
                if col_names.contains("size_bytes") {
                    let b = query_u64_sum(conn, "SELECT COALESCE(SUM(size_bytes), 0) FROM \"attachments\"")?;
                    counts.attachment_bytes = b;
                    counts.total_bytes = counts.total_bytes.saturating_add(b);
                }
            }
            "tags" | "entry_tags" => {
                counts.tags = counts.tags.saturating_add(row_count);
            }
            _ => {}
        }

        tables.push(TableStructureMeta::try_new(table_ident, row_count, columns)?);
    }

    DiaryStructureSnapshot::try_new(
        schema_version,
        health,
        captured_at_ms,
        counts,
        last_write_at_ms,
        tables,
    )
}

fn query_u64_sum(conn: &Connection, sql: &str) -> Result<u64, DiaryDiagError> {
    let val: SqlValue = conn
        .query_row(sql, [], |row| row.get(0))
        .map_err(|_| DiaryDiagError::SqliteError)?;
    Ok(match val {
        SqlValue::Integer(n) if n >= 0 => u64::try_from(n).unwrap_or(0),
        _ => 0,
    })
}

fn query_opt_max_u64(conn: &Connection, sql: &str) -> Result<Option<u64>, DiaryDiagError> {
    let val: SqlValue = conn
        .query_row(sql, [], |row| row.get(0))
        .map_err(|_| DiaryDiagError::SqliteError)?;
    Ok(match val {
        SqlValue::Integer(n) if n >= 0 => u64::try_from(n).ok(),
        _ => None,
    })
}

/// Allowlisted, text-free sanitized Diary error log entry.
/// Extra fields (message, body, title, username, email, path, stack, token) are never retained.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SanitizedErrorLogEntry {
    timestamp_ms: u64,
    code: SafeCodeToken,
    subsystem: DiarySubsystem,
    http_status: Option<u16>,
    redacted_reason: RedactedReason,
}

impl SanitizedErrorLogEntry {
    pub fn try_new(
        timestamp_ms: u64,
        code: &str,
        subsystem: DiarySubsystem,
        http_status: Option<u16>,
        redacted_reason: RedactedReason,
    ) -> Result<Self, DiaryDiagError> {
        if let Some(st) = http_status {
            if !(100..=599).contains(&st) {
                return Err(DiaryDiagError::InvalidLogEvent);
            }
        }
        Ok(Self {
            timestamp_ms,
            code: SafeCodeToken::try_new(code)?,
            subsystem,
            http_status,
            redacted_reason,
        })
    }

    pub const fn timestamp_ms(&self) -> u64 {
        self.timestamp_ms
    }

    pub fn code(&self) -> &str {
        self.code.as_str()
    }

    pub const fn subsystem(&self) -> DiarySubsystem {
        self.subsystem
    }

    pub const fn http_status(&self) -> Option<u16> {
        self.http_status
    }

    pub const fn redacted_reason(&self) -> RedactedReason {
        self.redacted_reason
    }
}

/// Parse a single structured JSON Diary error log line into a [`SanitizedErrorLogEntry`].
/// Strictly whitelists only `timestamp_ms`/`ts`, `code`, `subsystem`, `http_status`/`status`,
/// and `reason` (mapped to [`RedactedReason`]; anything unrecognized collapses to `Redacted`).
pub fn parse_sanitized_log_line(raw_line: &str) -> Result<SanitizedErrorLogEntry, DiaryDiagError> {
    if raw_line.len() > MAX_RAW_LOG_LINE_BYTES {
        return Err(DiaryDiagError::Oversized);
    }
    if raw_line.contains('\0') {
        return Err(DiaryDiagError::InvalidLogEvent);
    }
    let parsed: serde_json::Value =
        serde_json::from_str(raw_line).map_err(|_| DiaryDiagError::InvalidLogEvent)?;
    let Some(obj) = parsed.as_object() else {
        return Err(DiaryDiagError::InvalidLogEvent);
    };

    let timestamp_ms = obj
        .get("timestamp_ms")
        .or_else(|| obj.get("ts"))
        .and_then(serde_json::Value::as_u64)
        .ok_or(DiaryDiagError::InvalidLogEvent)?;

    let raw_code = obj
        .get("code")
        .and_then(serde_json::Value::as_str)
        .ok_or(DiaryDiagError::InvalidLogEvent)?;

    let subsystem = obj
        .get("subsystem")
        .and_then(serde_json::Value::as_str)
        .map_or(DiarySubsystem::Unknown, DiarySubsystem::from_raw);

    let http_status = match obj.get("http_status").or_else(|| obj.get("status")) {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => {
            let n = v.as_u64().ok_or(DiaryDiagError::InvalidLogEvent)?;
            let st = u16::try_from(n).map_err(|_| DiaryDiagError::InvalidLogEvent)?;
            Some(st)
        }
    };

    let redacted_reason = obj
        .get("reason")
        .and_then(serde_json::Value::as_str)
        .map_or(RedactedReason::Redacted, RedactedReason::from_raw_allowlist);

    SanitizedErrorLogEntry::try_new(timestamp_ms, raw_code, subsystem, http_status, redacted_reason)
}

/// Filter a slice of raw log lines into at most `limit.min(MAX_LOG_ENTRIES)` sanitized entries,
/// dropping any malformed, oversized, or privacy-violating lines without echoing them.
pub fn filter_sanitized_logs(lines: &[&str], limit: usize) -> Vec<SanitizedErrorLogEntry> {
    let cap = limit.min(MAX_LOG_ENTRIES);
    let mut out = Vec::with_capacity(cap.min(lines.len()));
    for line in lines {
        if out.len() >= cap {
            break;
        }
        if let Ok(entry) = parse_sanitized_log_line(line) {
            out.push(entry);
        }
    }
    out
}

/// Slice-only cloud delegate fix brief enforcing Novie's Item 64 rule:
/// a cloud model sees ONLY the minimal redacted slice needed for the fix and nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SliceFixBrief {
    slice_scope: SafeSliceScope,
    symptom_code: SafeCodeToken,
    subsystem: DiarySubsystem,
    http_status: Option<u16>,
    redacted_reason: RedactedReason,
    expected_behavior: SafeSummaryText,
}

impl SliceFixBrief {
    pub fn try_new(
        slice_scope: &str,
        symptom_code: &str,
        subsystem: DiarySubsystem,
        http_status: Option<u16>,
        redacted_reason: RedactedReason,
        expected_behavior: &str,
    ) -> Result<Self, DiaryDiagError> {
        if let Some(st) = http_status {
            if !(100..=599).contains(&st) {
                return Err(DiaryDiagError::PrivacyViolation);
            }
        }
        let brief = Self {
            slice_scope: SafeSliceScope::try_new(slice_scope)?,
            symptom_code: SafeCodeToken::try_new(symptom_code)?,
            subsystem,
            http_status,
            redacted_reason,
            expected_behavior: SafeSummaryText::try_new(expected_behavior)?,
        };
        let encoded =
            serde_json::to_string(&brief).map_err(|_| DiaryDiagError::PrivacyViolation)?;
        if encoded.len() > MAX_BRIEF_TOTAL_BYTES {
            return Err(DiaryDiagError::Oversized);
        }
        Ok(brief)
    }

    pub fn slice_scope(&self) -> &str {
        self.slice_scope.as_str()
    }

    pub fn symptom_code(&self) -> &str {
        self.symptom_code.as_str()
    }

    pub const fn subsystem(&self) -> DiarySubsystem {
        self.subsystem
    }

    pub const fn http_status(&self) -> Option<u16> {
        self.http_status
    }

    pub const fn redacted_reason(&self) -> RedactedReason {
        self.redacted_reason
    }

    pub fn expected_behavior(&self) -> &str {
        self.expected_behavior.as_str()
    }

    /// Serialize the validated brief to compact JSON, re-checking [`MAX_BRIEF_TOTAL_BYTES`].
    pub fn to_redacted_json(&self) -> Result<String, DiaryDiagError> {
        let encoded = serde_json::to_string(self).map_err(|_| DiaryDiagError::PrivacyViolation)?;
        if encoded.len() > MAX_BRIEF_TOTAL_BYTES {
            return Err(DiaryDiagError::Oversized);
        }
        Ok(encoded)
    }
}

/// Validated repo-relative code file path for [`SliceDelegateEnvelope::allowed_files`].
/// Strictly forbids absolute paths, traversal, Diary/memory/home/env/secret paths,
/// licence-walled reference sources, and opaque `>= 32`-char segments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SafeRepoCodePath(String);

impl SafeRepoCodePath {
    pub fn try_new(raw: &str) -> Result<Self, DiaryDiagError> {
        if raw.is_empty() {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if raw.len() > MAX_SLICE_SCOPE_LEN {
            return Err(DiaryDiagError::Oversized);
        }
        if raw.starts_with('/') || raw.starts_with('\\') || raw.contains("..") || raw.contains("://")
        {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        let mut b = raw.bytes();
        if let (Some(first), Some(second)) = (b.next(), b.next()) {
            if first.is_ascii_alphabetic() && second == b':' {
                return Err(DiaryDiagError::PrivacyViolation);
            }
        }
        if !raw
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'.' | b'/' | b'-'))
        {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        let lower = raw.to_ascii_lowercase();
        if FORBIDDEN_PATH_MARKERS.iter().any(|m| lower.contains(m))
            || FORBIDDEN_REPO_CODE_MARKERS
                .iter()
                .any(|m| lower.contains(m))
        {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if !ALLOWED_CODE_EXTENSIONS
            .iter()
            .any(|ext| lower.ends_with(ext))
        {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        let mut segments = lower.split('/');
        let Some(first_seg) = segments.next() else {
            return Err(DiaryDiagError::PrivacyViolation);
        };
        if first_seg.is_empty()
            || first_seg == "."
            || first_seg == ".."
            || first_seg == "ssh"
            || FORBIDDEN_RELATIVE_ROOTS.contains(&first_seg)
            || has_forbidden_token_prefix(first_seg)
            || contains_long_opaque_run(first_seg, 32)
        {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        let mut last_seg = first_seg;
        for seg in segments {
            if seg.is_empty()
                || seg == "."
                || seg == ".."
                || seg == "ssh"
                || has_forbidden_token_prefix(seg)
                || contains_long_opaque_run(seg, 32)
            {
                return Err(DiaryDiagError::PrivacyViolation);
            }
            last_seg = seg;
        }
        if last_seg.starts_with('.') {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Validated bounded audit identifier (`[A-Za-z0-9][A-Za-z0-9_-]{3,63}`).
/// Allows standard UUIDs and `audit-YYYYMMDD-NNNN` identifiers while blocking secrets and paths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SafeAuditId(String);

impl SafeAuditId {
    pub fn try_new(raw: &str) -> Result<Self, DiaryDiagError> {
        if raw.len() < 4 || raw.len() > MAX_AUDIT_ID_LEN {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        let mut bytes = raw.bytes();
        let Some(first) = bytes.next() else {
            return Err(DiaryDiagError::PrivacyViolation);
        };
        if !first.is_ascii_alphanumeric() {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if !bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        let lower = raw.to_ascii_lowercase();
        if FORBIDDEN_PATH_MARKERS.iter().any(|m| lower.contains(m))
            || has_forbidden_token_prefix(&lower)
            || lower
                .split(['-', '_'])
                .any(|seg| contains_long_opaque_run(seg, 32))
        {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Fixed actor allowlist for [`DiaryFixAccessAuditRecord`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiaryFixActor {
    Novie,
    EngineLead,
    CodeDelegate,
    LocalDiag,
}

/// Slice-only cloud delegate envelope pairing a validated [`SliceFixBrief`] with an allowlist
/// of repo-relative code file paths, synthetic-first guard, and hard total byte cap.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SliceDelegateEnvelope {
    brief: SliceFixBrief,
    allowed_files: Vec<SafeRepoCodePath>,
    synthetic_first: bool,
    real_slice_audit_id: Option<SafeAuditId>,
    testing_mode: bool,
}

impl SliceDelegateEnvelope {
    pub fn try_new(
        brief: SliceFixBrief,
        allowed_files: &[&str],
        synthetic_first: bool,
        real_slice_audit_id: Option<&str>,
        testing_mode: bool,
    ) -> Result<Self, DiaryDiagError> {
        if allowed_files.is_empty() {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if allowed_files.len() > MAX_ALLOWED_FILES {
            return Err(DiaryDiagError::Oversized);
        }
        let mut seen = HashSet::with_capacity(allowed_files.len());
        let mut validated_files = Vec::with_capacity(allowed_files.len());
        for raw in allowed_files {
            let safe = SafeRepoCodePath::try_new(raw)?;
            if !seen.insert(safe.as_str().to_owned()) {
                return Err(DiaryDiagError::SchemaInvalid);
            }
            validated_files.push(safe);
        }

        let audit_id = match real_slice_audit_id {
            Some(raw) => Some(SafeAuditId::try_new(raw)?),
            None => None,
        };
        // Non-synthetic real-slice delegation is permitted ONLY in explicit testing mode with
        // an attached validated audit identifier; synthetic envelopes must not carry one.
        if (!synthetic_first && (!testing_mode || audit_id.is_none()))
            || (synthetic_first && audit_id.is_some())
        {
            return Err(DiaryDiagError::PrivacyViolation);
        }

        let env = Self {
            brief,
            allowed_files: validated_files,
            synthetic_first,
            real_slice_audit_id: audit_id,
            testing_mode,
        };
        let encoded = serde_json::to_string(&env).map_err(|_| DiaryDiagError::PrivacyViolation)?;
        if encoded.len() > MAX_ENVELOPE_TOTAL_BYTES {
            return Err(DiaryDiagError::Oversized);
        }
        Ok(env)
    }

    pub const fn brief(&self) -> &SliceFixBrief {
        &self.brief
    }

    pub fn allowed_files(&self) -> &[SafeRepoCodePath] {
        &self.allowed_files
    }

    pub const fn synthetic_first(&self) -> bool {
        self.synthetic_first
    }

    pub fn real_slice_audit_id(&self) -> Option<&str> {
        self.real_slice_audit_id.as_ref().map(SafeAuditId::as_str)
    }

    pub const fn testing_mode(&self) -> bool {
        self.testing_mode
    }

    /// Serialize the validated envelope to compact JSON, re-checking [`MAX_ENVELOPE_TOTAL_BYTES`].
    pub fn to_redacted_json(&self) -> Result<String, DiaryDiagError> {
        let encoded = serde_json::to_string(self).map_err(|_| DiaryDiagError::PrivacyViolation)?;
        if encoded.len() > MAX_ENVELOPE_TOTAL_BYTES {
            return Err(DiaryDiagError::Oversized);
        }
        Ok(encoded)
    }
}

/// Metadata-only audit log record for Diary fix delegation (Goal Item 64).
/// Structurally contains ZERO Diary text, quotes, usernames, or filenames.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiaryFixAccessAuditRecord {
    audit_id: SafeAuditId,
    timestamp_ms: u64,
    actor: DiaryFixActor,
    slice_scope: SafeSliceScope,
    synthetic: bool,
    symptom_code: SafeCodeToken,
    testing_mode_only: bool,
}

impl DiaryFixAccessAuditRecord {
    pub fn try_new(
        audit_id: &str,
        timestamp_ms: u64,
        actor: DiaryFixActor,
        slice_scope: &str,
        synthetic: bool,
        symptom_code: &str,
        testing_mode_only: bool,
    ) -> Result<Self, DiaryDiagError> {
        if !synthetic && !testing_mode_only {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        Ok(Self {
            audit_id: SafeAuditId::try_new(audit_id)?,
            timestamp_ms,
            actor,
            slice_scope: SafeSliceScope::try_new(slice_scope)?,
            synthetic,
            symptom_code: SafeCodeToken::try_new(symptom_code)?,
            testing_mode_only,
        })
    }

    pub fn from_envelope(
        audit_id: &str,
        timestamp_ms: u64,
        actor: DiaryFixActor,
        envelope: &SliceDelegateEnvelope,
    ) -> Result<Self, DiaryDiagError> {
        if let Some(expected) = envelope.real_slice_audit_id() {
            if audit_id != expected {
                return Err(DiaryDiagError::PrivacyViolation);
            }
        }
        let synthetic = envelope.synthetic_first();
        let testing_mode_only = envelope.testing_mode() || !synthetic;
        Self::try_new(
            audit_id,
            timestamp_ms,
            actor,
            envelope.brief().slice_scope(),
            synthetic,
            envelope.brief().symptom_code(),
            testing_mode_only,
        )
    }

    pub fn audit_id(&self) -> &str {
        self.audit_id.as_str()
    }

    pub const fn timestamp_ms(&self) -> u64 {
        self.timestamp_ms
    }

    pub const fn actor(&self) -> DiaryFixActor {
        self.actor
    }

    pub fn slice_scope(&self) -> &str {
        self.slice_scope.as_str()
    }

    pub const fn synthetic(&self) -> bool {
        self.synthetic
    }

    pub fn symptom_code(&self) -> &str {
        self.symptom_code.as_str()
    }

    pub const fn testing_mode_only(&self) -> bool {
        self.testing_mode_only
    }
}

/// Deterministic predicate returning `true` (turn the temporary cloud testing exception OFF)
/// strictly when both `diary_mode_ready` and `novie_self_parse_ready` are `true`.
pub const fn turn_off_cloud_exception_check(
    diary_mode_ready: bool,
    novie_self_parse_ready: bool,
) -> bool {
    diary_mode_ready && novie_self_parse_ready
}

/// Alias matching the Goal Item 64 Slice 3 handler contract.
pub type SliceDelegationRecord = DiaryFixAccessAuditRecord;

/// Pluggable read-only diagnostics backend source (invoked ONLY after config-ON, auth, and
/// same-origin/CSRF checks all pass). Implementations must never expose Diary text/titles/paths.
pub trait DiaryDiagSource: Send + Sync {
    fn structure_snapshot(&self) -> Result<DiaryStructureSnapshot, DiaryDiagError>;
    fn sanitized_logs(&self, limit: usize) -> Result<Vec<SanitizedErrorLogEntry>, DiaryDiagError>;
    fn record_delegate_audit(
        &self,
        _record: SliceDelegationRecord,
    ) -> Result<(), DiaryDiagError> {
        Ok(())
    }
    fn record_patch_receipt(&self, _receipt: SlicePatchReceipt) -> Result<(), DiaryDiagError> {
        Ok(())
    }
}

/// Validated return-patch proposal submitted by a delegated cloud worker for slice checking.
/// Strictly NEVER applied to disk or passed to `git apply` by this module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlicePatchProposal {
    audit_id: SafeAuditId,
    allowed_paths: Vec<SafeRepoCodePath>,
    allow_new_files: bool,
    unified_diff: String,
}

impl SlicePatchProposal {
    pub fn try_new(
        audit_id: &str,
        allowed_paths: &[&str],
        allow_new_files: bool,
        unified_diff: &str,
    ) -> Result<Self, DiaryDiagError> {
        let safe_audit_id = SafeAuditId::try_new(audit_id)?;
        if allowed_paths.is_empty() {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if allowed_paths.len() > MAX_PATCH_FILES {
            return Err(DiaryDiagError::Oversized);
        }
        let mut seen = HashSet::with_capacity(allowed_paths.len());
        let mut safe_paths = Vec::with_capacity(allowed_paths.len());
        for raw in allowed_paths {
            let safe = SafeRepoCodePath::try_new(raw)?;
            if is_forbidden_patch_path(safe.as_str()) {
                return Err(DiaryDiagError::PrivacyViolation);
            }
            if !seen.insert(safe.as_str().to_owned()) {
                return Err(DiaryDiagError::SchemaInvalid);
            }
            safe_paths.push(safe);
        }
        if unified_diff.is_empty() {
            return Err(DiaryDiagError::SchemaInvalid);
        }
        if unified_diff.len() > MAX_PATCH_BYTES {
            return Err(DiaryDiagError::Oversized);
        }
        if has_disallowed_patch_chars(unified_diff) {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if unified_diff.lines().count() > MAX_PATCH_LINES {
            return Err(DiaryDiagError::Oversized);
        }
        Ok(Self {
            audit_id: safe_audit_id,
            allowed_paths: safe_paths,
            allow_new_files,
            unified_diff: unified_diff.to_owned(),
        })
    }

    pub fn audit_id(&self) -> &str {
        self.audit_id.as_str()
    }

    pub fn allowed_paths(&self) -> &[SafeRepoCodePath] {
        &self.allowed_paths
    }

    pub const fn allow_new_files(&self) -> bool {
        self.allow_new_files
    }

    pub fn unified_diff(&self) -> &str {
        &self.unified_diff
    }
}

/// Immutable receipt returned when a proposed cloud patch passes [`validate_returned_patch`].
/// `verdict` is strictly `"accepted_for_review"` — never auto-applied.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SlicePatchReceipt {
    audit_id: String,
    patch_sha256: String,
    validated_paths: Vec<String>,
    added_lines: u64,
    removed_lines: u64,
    verdict: &'static str,
}

impl SlicePatchReceipt {
    pub fn audit_id(&self) -> &str {
        &self.audit_id
    }

    pub fn patch_sha256(&self) -> &str {
        &self.patch_sha256
    }

    pub fn validated_paths(&self) -> &[String] {
        &self.validated_paths
    }

    pub const fn added_lines(&self) -> u64 {
        self.added_lines
    }

    pub const fn removed_lines(&self) -> u64 {
        self.removed_lines
    }

    pub const fn verdict(&self) -> &'static str {
        self.verdict
    }
}

fn is_forbidden_unicode_ctrl(ch: char) -> bool {
    matches!(
        ch,
        '\u{0080}'..='\u{009f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}'
    )
}

fn has_disallowed_patch_chars(diff: &str) -> bool {
    diff.bytes()
        .any(|b| b == 0 || b == b'\r' || (b < 0x20 && !matches!(b, b'\n' | b'\t')) || b == 0x7f)
        || diff.chars().any(is_forbidden_unicode_ctrl)
}

fn is_forbidden_patch_path(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    FORBIDDEN_PATCH_PATH_EXTRA.iter().any(|m| lower.contains(m))
        || lower.rsplit('/').next() == Some("cargo.lock")
}

fn contains_forbidden_patch_content(line_content: &str) -> bool {
    let lower = line_content.to_ascii_lowercase();
    if FORBIDDEN_PATCH_CONTENT_MARKERS
        .iter()
        .any(|m| lower.contains(m))
    {
        return true;
    }
    lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .any(has_forbidden_token_prefix)
}

fn is_valid_git_index_header(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("index ") else {
        return false;
    };
    let mut parts = rest.split(' ');
    let Some(range) = parts.next() else {
        return false;
    };
    let mode = parts.next();
    if parts.next().is_some() {
        return false;
    }
    if let Some(m) = mode {
        if m != "100644" {
            return false;
        }
    }
    let Some((old_hex, new_hex)) = range.split_once("..") else {
        return false;
    };
    let valid_hex = |s: &str| {
        (7..=64).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    valid_hex(old_hex) && valid_hex(new_hex)
}

fn parse_hunk_header(line: &str) -> Result<(u64, u64, u64, u64, &str), DiaryDiagError> {
    let Some(rest) = line.strip_prefix("@@ -") else {
        return Err(DiaryDiagError::SchemaInvalid);
    };
    let Some((ranges, ctx)) = rest.split_once(" @@") else {
        return Err(DiaryDiagError::SchemaInvalid);
    };
    if !ctx.is_empty() && !ctx.starts_with(' ') {
        return Err(DiaryDiagError::SchemaInvalid);
    }
    let Some((old_part, new_part)) = ranges.split_once(" +") else {
        return Err(DiaryDiagError::SchemaInvalid);
    };
    let parse_pair = |seg: &str| -> Result<(u64, u64), DiaryDiagError> {
        let (start_s, count_s) = match seg.split_once(',') {
            Some((a, b)) => (a, Some(b)),
            None => (seg, None),
        };
        if start_s.is_empty() || !start_s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(DiaryDiagError::SchemaInvalid);
        }
        let start: u64 = start_s.parse().map_err(|_| DiaryDiagError::SchemaInvalid)?;
        let count: u64 = match count_s {
            None => 1,
            Some(c) if !c.is_empty() && c.bytes().all(|b| b.is_ascii_digit()) => {
                c.parse().map_err(|_| DiaryDiagError::SchemaInvalid)?
            }
            Some(_) => return Err(DiaryDiagError::SchemaInvalid),
        };
        Ok((start, count))
    };
    let (old_start, old_count) = parse_pair(old_part)?;
    let (new_start, new_count) = parse_pair(new_part)?;
    Ok((old_start, old_count, new_start, new_count, ctx))
}

/// Strictly validate a returned unified diff against a delegated slice allowlist, size/line/file
/// caps, forbidden paths (Diary, Novie home, SSH, `Cargo.lock`, `.env`, secrets/keys, licence
/// wall), forbidden hunk content (secrets/Diary markers), and diff framing integrity.
/// Never applies the patch or writes to the filesystem.
pub fn validate_returned_patch(
    proposal: &SlicePatchProposal,
) -> Result<SlicePatchReceipt, DiaryDiagError> {
    let diff = proposal.unified_diff();
    if diff.is_empty() || diff.len() > MAX_PATCH_BYTES {
        return Err(if diff.is_empty() {
            DiaryDiagError::SchemaInvalid
        } else {
            DiaryDiagError::Oversized
        });
    }
        if has_disallowed_patch_chars(diff) {
            return Err(DiaryDiagError::PrivacyViolation);
        }
    let lines: Vec<&str> = diff.lines().collect();
    if lines.is_empty() || lines.len() > MAX_PATCH_LINES {
        return Err(DiaryDiagError::Oversized);
    }

    let allowed_set: HashSet<&str> = proposal
        .allowed_paths
        .iter()
        .map(SafeRepoCodePath::as_str)
        .collect();

    #[derive(PartialEq, Eq)]
    enum SectionState {
        ExpectDiffGit,
        ExtendedOrMinus {
            path: String,
            is_new: bool,
            saw_index: bool,
            saw_new_mode: bool,
        },
        ExpectPlus {
            path: String,
            is_new: bool,
        },
        ExpectHunkOrNext {
            path: String,
            is_new: bool,
            hunk_count: usize,
            after_hunk_line: bool,
        },
        InHunk {
            path: String,
            is_new: bool,
            hunk_count: usize,
            old_rem: u64,
            new_rem: u64,
            after_hunk_line: bool,
        },
    }

    let mut state = SectionState::ExpectDiffGit;
    let mut validated_paths: Vec<String> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut added_lines: u64 = 0;
    let mut removed_lines: u64 = 0;

    let parse_diff_git = |line: &str| -> Result<String, DiaryDiagError> {
        let Some(rest) = line.strip_prefix("diff --git a/") else {
            return Err(DiaryDiagError::SchemaInvalid);
        };
        let Some((old_path, new_path)) = rest.split_once(" b/") else {
            return Err(DiaryDiagError::SchemaInvalid);
        };
        if new_path.contains(" b/") || old_path != new_path {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        let safe = SafeRepoCodePath::try_new(new_path)?;
        if is_forbidden_patch_path(safe.as_str()) {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if !allowed_set.contains(safe.as_str()) {
            return Err(DiaryDiagError::PrivacyViolation);
        }
        if !seen_paths.insert(safe.as_str().to_ascii_lowercase()) {
            return Err(DiaryDiagError::SchemaInvalid);
        }
        if validated_paths.len() >= MAX_PATCH_FILES {
            return Err(DiaryDiagError::Oversized);
        }
        Ok(safe.as_str().to_owned())
    };

    for line in lines {
        if line == "GIT binary patch"
            || line.starts_with("Binary files ")
            || line.starts_with("deleted file mode ")
            || line.starts_with("old mode ")
            || line.starts_with("new mode ")
            || line.starts_with("rename from ")
            || line.starts_with("rename to ")
            || line.starts_with("copy from ")
            || line.starts_with("copy to ")
            || line.starts_with("similarity index ")
            || line.starts_with("dissimilarity index ")
        {
            return Err(DiaryDiagError::PrivacyViolation);
        }

        state = match state {
            SectionState::ExpectDiffGit => {
                let path = parse_diff_git(line)?;
                validated_paths.push(path.clone());
                SectionState::ExtendedOrMinus {
                    path,
                    is_new: false,
                    saw_index: false,
                    saw_new_mode: false,
                }
            }
            SectionState::ExtendedOrMinus {
                path,
                is_new,
                saw_index,
                saw_new_mode,
            } => {
                if line == "new file mode 100644" {
                    if saw_new_mode || !proposal.allow_new_files {
                        return Err(DiaryDiagError::PrivacyViolation);
                    }
                    SectionState::ExtendedOrMinus {
                        path,
                        is_new: true,
                        saw_index,
                        saw_new_mode: true,
                    }
                } else if line.starts_with("new file mode ") {
                    return Err(DiaryDiagError::PrivacyViolation);
                } else if line.starts_with("index ") {
                    if saw_index || !is_valid_git_index_header(line) {
                        return Err(DiaryDiagError::SchemaInvalid);
                    }
                    SectionState::ExtendedOrMinus {
                        path,
                        is_new,
                        saw_index: true,
                        saw_new_mode,
                    }
                } else if let Some(minus_target) = line.strip_prefix("--- ") {
                    if is_new {
                        if minus_target != "/dev/null" {
                            return Err(DiaryDiagError::SchemaInvalid);
                        }
                    } else if minus_target != format!("a/{path}") {
                        return Err(DiaryDiagError::PrivacyViolation);
                    }
                    SectionState::ExpectPlus { path, is_new }
                } else {
                    return Err(DiaryDiagError::SchemaInvalid);
                }
            }
            SectionState::ExpectPlus { path, is_new } => {
                let expected = format!("b/{path}");
                if line.strip_prefix("+++ ") != Some(expected.as_str()) {
                    return Err(DiaryDiagError::PrivacyViolation);
                }
                SectionState::ExpectHunkOrNext {
                    path,
                    is_new,
                    hunk_count: 0,
                    after_hunk_line: false,
                }
            }
            SectionState::ExpectHunkOrNext {
                path,
                is_new,
                hunk_count,
                after_hunk_line,
            } => {
                if line == "\\ No newline at end of file" {
                    if !after_hunk_line {
                        return Err(DiaryDiagError::SchemaInvalid);
                    }
                    SectionState::ExpectHunkOrNext {
                        path,
                        is_new,
                        hunk_count,
                        after_hunk_line: false,
                    }
                } else if line.starts_with("@@ ") {
                    let (old_start, old_count, _new_start, new_count, ctx) =
                        parse_hunk_header(line)?;
                    if contains_forbidden_patch_content(ctx) {
                        return Err(DiaryDiagError::PrivacyViolation);
                    }
                    if is_new && (old_start != 0 || old_count != 0) {
                        return Err(DiaryDiagError::SchemaInvalid);
                    }
                    let next_count = hunk_count.saturating_add(1);
                    if old_count == 0 && new_count == 0 {
                        return Err(DiaryDiagError::SchemaInvalid);
                    }
                    SectionState::InHunk {
                        path,
                        is_new,
                        hunk_count: next_count,
                        old_rem: old_count,
                        new_rem: new_count,
                        after_hunk_line: false,
                    }
                } else if line.starts_with("diff --git ") {
                    if hunk_count == 0 {
                        return Err(DiaryDiagError::SchemaInvalid);
                    }
                    let next_path = parse_diff_git(line)?;
                    validated_paths.push(next_path.clone());
                    SectionState::ExtendedOrMinus {
                        path: next_path,
                        is_new: false,
                        saw_index: false,
                        saw_new_mode: false,
                    }
                } else {
                    return Err(DiaryDiagError::SchemaInvalid);
                }
            }
            SectionState::InHunk {
                path,
                is_new,
                hunk_count,
                mut old_rem,
                mut new_rem,
                after_hunk_line,
            } => {
                if line == "\\ No newline at end of file" {
                    if !after_hunk_line {
                        return Err(DiaryDiagError::SchemaInvalid);
                    }
                    SectionState::InHunk {
                        path,
                        is_new,
                        hunk_count,
                        old_rem,
                        new_rem,
                        after_hunk_line: false,
                    }
                } else if let Some(ctx) = line.strip_prefix(' ') {
                    if old_rem == 0 || new_rem == 0 {
                        return Err(DiaryDiagError::SchemaInvalid);
                    }
                    if contains_forbidden_patch_content(ctx) {
                        return Err(DiaryDiagError::PrivacyViolation);
                    }
                    old_rem -= 1;
                    new_rem -= 1;
                    if old_rem == 0 && new_rem == 0 {
                        SectionState::ExpectHunkOrNext {
                            path,
                            is_new,
                            hunk_count,
                            after_hunk_line: true,
                        }
                    } else {
                        SectionState::InHunk {
                            path,
                            is_new,
                            hunk_count,
                            old_rem,
                            new_rem,
                            after_hunk_line: true,
                        }
                    }
                } else if let Some(rem) = line.strip_prefix('-') {
                    if old_rem == 0 {
                        return Err(DiaryDiagError::SchemaInvalid);
                    }
                    if contains_forbidden_patch_content(rem) {
                        return Err(DiaryDiagError::PrivacyViolation);
                    }
                    old_rem -= 1;
                    removed_lines = removed_lines.saturating_add(1);
                    if old_rem == 0 && new_rem == 0 {
                        SectionState::ExpectHunkOrNext {
                            path,
                            is_new,
                            hunk_count,
                            after_hunk_line: true,
                        }
                    } else {
                        SectionState::InHunk {
                            path,
                            is_new,
                            hunk_count,
                            old_rem,
                            new_rem,
                            after_hunk_line: true,
                        }
                    }
                } else if let Some(add) = line.strip_prefix('+') {
                    if new_rem == 0 {
                        return Err(DiaryDiagError::SchemaInvalid);
                    }
                    if contains_forbidden_patch_content(add) {
                        return Err(DiaryDiagError::PrivacyViolation);
                    }
                    new_rem -= 1;
                    added_lines = added_lines.saturating_add(1);
                    if old_rem == 0 && new_rem == 0 {
                        SectionState::ExpectHunkOrNext {
                            path,
                            is_new,
                            hunk_count,
                            after_hunk_line: true,
                        }
                    } else {
                        SectionState::InHunk {
                            path,
                            is_new,
                            hunk_count,
                            old_rem,
                            new_rem,
                            after_hunk_line: true,
                        }
                    }
                } else {
                    return Err(DiaryDiagError::SchemaInvalid);
                }
            }
        };
    }

    match state {
        SectionState::ExpectHunkOrNext { hunk_count, .. } if hunk_count > 0 => {}
        _ => return Err(DiaryDiagError::SchemaInvalid),
    }
    if validated_paths.is_empty() || (added_lines == 0 && removed_lines == 0) {
        return Err(DiaryDiagError::SchemaInvalid);
    }

    Ok(SlicePatchReceipt {
        audit_id: proposal.audit_id().to_owned(),
        patch_sha256: server_auth::js::digest(diff),
        validated_paths,
        added_lines,
        removed_lines,
        verdict: PATCH_VERDICT_ACCEPTED,
    })
}

/// Session authenticator and authorization hook for [`diary_diag_router`].
pub trait DiaryDiagAuth: Send + Sync {
    /// Extract verified identity from request headers (`401` if missing/invalid).
    fn authenticate(&self, headers: &HeaderMap) -> Result<Identity, StatusCode>;

    /// Fail-closed authorization predicate for authenticated browser sessions.
    /// Defaults to active Admin owner session only.
    fn is_authorized(&self, identity: &Identity) -> bool {
        !identity.user.disabled
            && identity.user.diary_enabled
            && identity.user.role == Role::Admin
            && identity.account_role == Role::Admin
    }
}

/// Shared state for [`diary_diag_router`] (NOT mounted to any live route yet).
#[derive(Clone)]
pub struct DiaryDiagState {
    pub config: DiaryDiagConfig,
    /// Exact canonical HTTPS origin permitted for `POST /delegate-brief` mutations and checked
    /// whenever `Origin` is sent on `GET`. Empty or non-HTTPS fails closed (`403`).
    pub expected_origin: String,
    pub auth: Arc<dyn DiaryDiagAuth>,
    pub source: Arc<dyn DiaryDiagSource>,
}

/// Privacy-safe JSON payload returned by `POST /delegate-brief`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DelegateBriefResponse {
    pub brief: SliceFixBrief,
    pub envelope: SliceDelegateEnvelope,
    pub delegation_record: SliceDelegationRecord,
}

#[derive(Serialize)]
struct DiagErrorBody<'a> {
    error: &'a str,
}

fn apply_diag_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(DIARY_DIAG_CACHE_CONTROL),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static(DIARY_DIAG_X_CONTENT_TYPE_OPTIONS),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static(DIARY_DIAG_X_FRAME_OPTIONS),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(DIARY_DIAG_CSP),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static(DIARY_DIAG_REFERRER_POLICY),
    );
}

fn diag_json_response<T: Serialize>(status: StatusCode, payload: &T) -> Response<Body> {
    let body_bytes = match serde_json::to_vec(payload) {
        Ok(b) => b,
        Err(_) => return diag_error(StatusCode::INTERNAL_SERVER_ERROR, "serialization_error"),
    };
    let len = body_bytes.len();
    let mut res = Response::new(Body::from(body_bytes));
    *res.status_mut() = status;
    let h = res.headers_mut();
    apply_diag_security_headers(h);
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    res
}

fn diag_error(status: StatusCode, code: &str) -> Response<Body> {
    let payload = DiagErrorBody { error: code };
    let body_bytes = serde_json::to_vec(&payload)
        .unwrap_or_else(|_| br#"{"error":"internal_error"}"#.to_vec());
    let len = body_bytes.len();
    let mut res = Response::new(Body::from(body_bytes));
    *res.status_mut() = status;
    let h = res.headers_mut();
    apply_diag_security_headers(h);
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    res
}

fn diag_method_not_allowed(allowed: &'static str) -> Response<Body> {
    let mut res = diag_error(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed");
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
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'))
    {
        return false;
    }
    match port {
        None => true,
        Some(p) => {
            !p.is_empty()
                && p.bytes().all(|b| b.is_ascii_digit())
                && p.parse::<u16>().is_ok_and(|n| n > 0 && n != 443)
        }
    }
}

fn parse_logs_limit(raw_query: Option<&str>) -> Result<usize, DiaryDiagError> {
    let Some(query) = raw_query else {
        return Ok(DEFAULT_LOG_LIMIT);
    };
    if query.is_empty() {
        return Ok(DEFAULT_LOG_LIMIT);
    }
    if query.len() > MAX_QUERY_BYTES
        || query
            .bytes()
            .any(|b| !b.is_ascii_graphic() || b == b'%' || b == b'+')
    {
        return Err(DiaryDiagError::InvalidLogEvent);
    }
    let Some((key, value)) = query.split_once('=') else {
        return Err(DiaryDiagError::InvalidLogEvent);
    };
    if key != "limit" || value.is_empty() || value.contains('&') || value.contains('=') {
        return Err(DiaryDiagError::InvalidLogEvent);
    }
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DiaryDiagError::InvalidLogEvent);
    }
    let parsed: usize = value.parse().map_err(|_| DiaryDiagError::InvalidLogEvent)?;
    if parsed == 0 || parsed > MAX_LOG_ENTRIES {
        return Err(DiaryDiagError::Oversized);
    }
    Ok(parsed)
}

fn has_json_content_type(headers: &HeaderMap) -> bool {
    let Ok(Some(raw)) = single_header_str(headers, header::CONTENT_TYPE.as_str()) else {
        return false;
    };
    let mut parts = raw.split(';').map(|s| s.trim().to_ascii_lowercase());
    let Some(media) = parts.next() else {
        return false;
    };
    if media != "application/json" {
        return false;
    }
    for param in parts {
        if param.is_empty() {
            continue;
        }
        let compact: String = param.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        if compact != "charset=utf-8" {
            return false;
        }
    }
    true
}

fn parse_strict_subsystem(raw: &str) -> Result<DiarySubsystem, DiaryDiagError> {
    match raw {
        "vault" => Ok(DiarySubsystem::Vault),
        "handover" => Ok(DiarySubsystem::Handover),
        "sync" => Ok(DiarySubsystem::Sync),
        "storage" => Ok(DiarySubsystem::Storage),
        "connector" => Ok(DiarySubsystem::Connector),
        "index" => Ok(DiarySubsystem::Index),
        "backup" => Ok(DiarySubsystem::Backup),
        "auth" => Ok(DiarySubsystem::Auth),
        _ => Err(DiaryDiagError::PrivacyViolation),
    }
}

fn parse_strict_reason(raw: &str) -> Result<RedactedReason, DiaryDiagError> {
    match raw {
        "unauthorized" => Ok(RedactedReason::Unauthorized),
        "forbidden_origin" => Ok(RedactedReason::ForbiddenOrigin),
        "csrf_mismatch" => Ok(RedactedReason::CsrfMismatch),
        "step_up_required" => Ok(RedactedReason::StepUpRequired),
        "diary_disabled" => Ok(RedactedReason::DiaryDisabled),
        "rate_limited" => Ok(RedactedReason::RateLimited),
        "storage_busy" => Ok(RedactedReason::StorageBusy),
        "storage_unavailable" => Ok(RedactedReason::StorageUnavailable),
        "timeout" => Ok(RedactedReason::Timeout),
        "schema_mismatch" => Ok(RedactedReason::SchemaMismatch),
        "integrity_check_failed" => Ok(RedactedReason::IntegrityCheckFailed),
        "quota_exceeded" => Ok(RedactedReason::QuotaExceeded),
        "invalid_request" => Ok(RedactedReason::InvalidRequest),
        "network_error" => Ok(RedactedReason::NetworkError),
        "serialization_error" => Ok(RedactedReason::SerializationError),
        "redacted" => Ok(RedactedReason::Redacted),
        _ => Err(DiaryDiagError::PrivacyViolation),
    }
}

fn authenticate_and_check_origin(
    state: &DiaryDiagState,
    headers: &HeaderMap,
    is_mutation: bool,
) -> Result<Identity, Box<Response<Body>>> {
    // Reject any Authorization header outright (prevents Bearer/API-key access and header confusion).
    if headers.contains_key(header::AUTHORIZATION) {
        return Err(Box::new(diag_error(StatusCode::FORBIDDEN, "bearer_forbidden")));
    }

    let identity = state
        .auth
        .authenticate(headers)
        .map_err(|status| Box::new(diag_error(status, "unauthorized")))?;

    let csrf_hash = match &identity.credential {
        Credential::Session { csrf_hash, .. } => csrf_hash.as_str(),
        _ => return Err(Box::new(diag_error(StatusCode::FORBIDDEN, "session_required"))),
    };

    if identity.user.disabled || !identity.user.diary_enabled || !state.auth.is_authorized(&identity) {
        return Err(Box::new(diag_error(StatusCode::FORBIDDEN, "forbidden")));
    }

    let origin = single_header_str(headers, header::ORIGIN.as_str())
        .map_err(|_| Box::new(diag_error(StatusCode::FORBIDDEN, "invalid_origin")))?;
    let fetch_site = single_header_str(headers, "sec-fetch-site")
        .map_err(|_| Box::new(diag_error(StatusCode::FORBIDDEN, "forbidden_fetch_metadata")))?;

    if !is_mutation {
        if let Some(o) = origin {
            if !is_valid_https_origin(&state.expected_origin) || o != state.expected_origin {
                return Err(Box::new(diag_error(StatusCode::FORBIDDEN, "forbidden_origin")));
            }
        }
        if let Some(site) = fetch_site {
            if !matches!(site, "same-origin" | "none") {
                return Err(Box::new(diag_error(StatusCode::FORBIDDEN, "forbidden_origin")));
            }
        }
        return Ok(identity);
    }

    // Strict same-origin + Sec-Fetch-Site + constant-time CSRF check on POST mutations.
    if !is_valid_https_origin(&state.expected_origin)
        || origin != Some(state.expected_origin.as_str())
    {
        return Err(Box::new(diag_error(StatusCode::FORBIDDEN, "forbidden_origin")));
    }
    if fetch_site != Some("same-origin") {
        return Err(Box::new(diag_error(StatusCode::FORBIDDEN, "forbidden_origin")));
    }
    let csrf_token = single_header_str(headers, "x-csrf-token")
        .map_err(|_| Box::new(diag_error(StatusCode::FORBIDDEN, "csrf_mismatch")))?
        .unwrap_or("");
    if csrf_token.is_empty() || csrf_hash.is_empty() {
        return Err(Box::new(diag_error(StatusCode::FORBIDDEN, "csrf_mismatch")));
    }
    let computed_hash = server_auth::js::digest(csrf_token);
    if !server_auth::js::ct_eq(&computed_hash, csrf_hash) {
        return Err(Box::new(diag_error(StatusCode::FORBIDDEN, "csrf_mismatch")));
    }

    Ok(identity)
}

struct DelegateBriefRequest {
    slice_scope: String,
    symptom_code: String,
    subsystem: String,
    http_status: Option<u16>,
    redacted_reason: String,
    expected_behavior: String,
    allowed_files: Vec<String>,
    synthetic_first: bool,
    real_slice_audit_id: Option<String>,
    testing_mode: bool,
    audit_id: String,
    timestamp_ms: u64,
}

impl<'de> Deserialize<'de> for DelegateBriefRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "slice_scope",
            "symptom_code",
            "subsystem",
            "http_status",
            "redacted_reason",
            "expected_behavior",
            "allowed_files",
            "synthetic_first",
            "real_slice_audit_id",
            "testing_mode",
            "audit_id",
            "timestamp_ms",
        ];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = DelegateBriefRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object describing a slice delegate brief request")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut slice_scope: Option<String> = None;
                let mut symptom_code: Option<String> = None;
                let mut subsystem: Option<String> = None;
                let mut http_status: Option<Option<u16>> = None;
                let mut redacted_reason: Option<String> = None;
                let mut expected_behavior: Option<String> = None;
                let mut allowed_files: Option<Vec<String>> = None;
                let mut synthetic_first: Option<bool> = None;
                let mut real_slice_audit_id: Option<Option<String>> = None;
                let mut testing_mode: Option<bool> = None;
                let mut audit_id: Option<String> = None;
                let mut timestamp_ms: Option<u64> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "slice_scope" => {
                            if slice_scope.is_some() {
                                return Err(de::Error::duplicate_field("slice_scope"));
                            }
                            slice_scope = Some(map.next_value()?);
                        }
                        "symptom_code" => {
                            if symptom_code.is_some() {
                                return Err(de::Error::duplicate_field("symptom_code"));
                            }
                            symptom_code = Some(map.next_value()?);
                        }
                        "subsystem" => {
                            if subsystem.is_some() {
                                return Err(de::Error::duplicate_field("subsystem"));
                            }
                            subsystem = Some(map.next_value()?);
                        }
                        "http_status" => {
                            if http_status.is_some() {
                                return Err(de::Error::duplicate_field("http_status"));
                            }
                            http_status = Some(map.next_value()?);
                        }
                        "redacted_reason" => {
                            if redacted_reason.is_some() {
                                return Err(de::Error::duplicate_field("redacted_reason"));
                            }
                            redacted_reason = Some(map.next_value()?);
                        }
                        "expected_behavior" => {
                            if expected_behavior.is_some() {
                                return Err(de::Error::duplicate_field("expected_behavior"));
                            }
                            expected_behavior = Some(map.next_value()?);
                        }
                        "allowed_files" => {
                            if allowed_files.is_some() {
                                return Err(de::Error::duplicate_field("allowed_files"));
                            }
                            allowed_files = Some(map.next_value()?);
                        }
                        "synthetic_first" => {
                            if synthetic_first.is_some() {
                                return Err(de::Error::duplicate_field("synthetic_first"));
                            }
                            synthetic_first = Some(map.next_value()?);
                        }
                        "real_slice_audit_id" => {
                            if real_slice_audit_id.is_some() {
                                return Err(de::Error::duplicate_field("real_slice_audit_id"));
                            }
                            real_slice_audit_id = Some(map.next_value()?);
                        }
                        "testing_mode" => {
                            if testing_mode.is_some() {
                                return Err(de::Error::duplicate_field("testing_mode"));
                            }
                            testing_mode = Some(map.next_value()?);
                        }
                        "audit_id" => {
                            if audit_id.is_some() {
                                return Err(de::Error::duplicate_field("audit_id"));
                            }
                            audit_id = Some(map.next_value()?);
                        }
                        "timestamp_ms" => {
                            if timestamp_ms.is_some() {
                                return Err(de::Error::duplicate_field("timestamp_ms"));
                            }
                            timestamp_ms = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(DelegateBriefRequest {
                    slice_scope: slice_scope
                        .ok_or_else(|| de::Error::missing_field("slice_scope"))?,
                    symptom_code: symptom_code
                        .ok_or_else(|| de::Error::missing_field("symptom_code"))?,
                    subsystem: subsystem.ok_or_else(|| de::Error::missing_field("subsystem"))?,
                    http_status: http_status.unwrap_or(None),
                    redacted_reason: redacted_reason
                        .ok_or_else(|| de::Error::missing_field("redacted_reason"))?,
                    expected_behavior: expected_behavior
                        .ok_or_else(|| de::Error::missing_field("expected_behavior"))?,
                    allowed_files: allowed_files
                        .ok_or_else(|| de::Error::missing_field("allowed_files"))?,
                    synthetic_first: synthetic_first
                        .ok_or_else(|| de::Error::missing_field("synthetic_first"))?,
                    real_slice_audit_id: real_slice_audit_id.unwrap_or(None),
                    testing_mode: testing_mode
                        .ok_or_else(|| de::Error::missing_field("testing_mode"))?,
                    audit_id: audit_id.ok_or_else(|| de::Error::missing_field("audit_id"))?,
                    timestamp_ms: timestamp_ms
                        .ok_or_else(|| de::Error::missing_field("timestamp_ms"))?,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

/// `GET /structure`: returns [`DiaryStructureSnapshot`] ONLY (strictly OFF by default).
pub async fn serve_diary_diag_structure(
    State(state): State<DiaryDiagState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return diag_error(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::GET {
        return diag_method_not_allowed("GET");
    }
    if let Err(res) = authenticate_and_check_origin(&state, req.headers(), false) {
        return *res;
    }
    if req.uri().query().is_some_and(|q| !q.is_empty()) {
        return diag_error(StatusCode::BAD_REQUEST, "invalid_query");
    }
    match state.source.structure_snapshot() {
        Ok(snapshot) => diag_json_response(StatusCode::OK, &snapshot),
        Err(err) => diag_error(StatusCode::SERVICE_UNAVAILABLE, err.code()),
    }
}

/// `GET /logs`: returns bounded `Vec<SanitizedErrorLogEntry>` ONLY (strictly OFF by default).
pub async fn serve_diary_diag_logs(
    State(state): State<DiaryDiagState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return diag_error(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::GET {
        return diag_method_not_allowed("GET");
    }
    if let Err(res) = authenticate_and_check_origin(&state, req.headers(), false) {
        return *res;
    }
    let limit = match parse_logs_limit(req.uri().query()) {
        Ok(n) => n,
        Err(err) => return diag_error(StatusCode::BAD_REQUEST, err.code()),
    };
    match state.source.sanitized_logs(limit) {
        Ok(mut entries) => {
            entries.truncate(limit.min(MAX_LOG_ENTRIES));
            diag_json_response(StatusCode::OK, &entries)
        }
        Err(err) => diag_error(StatusCode::SERVICE_UNAVAILABLE, err.code()),
    }
}

/// `POST /delegate-brief`: validates and constructs a bounded [`SliceFixBrief`],
/// [`SliceDelegateEnvelope`], and [`SliceDelegationRecord`] (`400` fail-closed on any violation;
/// ZERO outbound cloud calls or `std::fs` writes).
pub async fn serve_diary_diag_delegate_brief(
    State(state): State<DiaryDiagState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return diag_error(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::POST {
        return diag_method_not_allowed("POST");
    }
    if let Err(res) = authenticate_and_check_origin(&state, req.headers(), true) {
        return *res;
    }
    if !has_json_content_type(req.headers()) {
        return diag_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type");
    }
    let raw_body = match axum::body::to_bytes(req.into_body(), MAX_DELEGATE_BRIEF_REQUEST_BYTES)
        .await
    {
        Ok(b) => b,
        Err(_) => return diag_error(StatusCode::BAD_REQUEST, DiaryDiagError::Oversized.code()),
    };
    if raw_body.is_empty() || raw_body.contains(&0u8) {
        return diag_error(StatusCode::BAD_REQUEST, "invalid_request");
    }
    let parsed: DelegateBriefRequest = match serde_json::from_slice(&raw_body) {
        Ok(v) => v,
        Err(_) => return diag_error(StatusCode::BAD_REQUEST, "invalid_request"),
    };

    let subsystem = match parse_strict_subsystem(&parsed.subsystem) {
        Ok(s) => s,
        Err(err) => return diag_error(StatusCode::BAD_REQUEST, err.code()),
    };
    let reason = match parse_strict_reason(&parsed.redacted_reason) {
        Ok(r) => r,
        Err(err) => return diag_error(StatusCode::BAD_REQUEST, err.code()),
    };
    let brief = match SliceFixBrief::try_new(
        &parsed.slice_scope,
        &parsed.symptom_code,
        subsystem,
        parsed.http_status,
        reason,
        &parsed.expected_behavior,
    ) {
        Ok(b) => b,
        Err(err) => return diag_error(StatusCode::BAD_REQUEST, err.code()),
    };
    let allowed_refs: Vec<&str> = parsed.allowed_files.iter().map(String::as_str).collect();
    let envelope = match SliceDelegateEnvelope::try_new(
        brief.clone(),
        &allowed_refs,
        parsed.synthetic_first,
        parsed.real_slice_audit_id.as_deref(),
        parsed.testing_mode,
    ) {
        Ok(e) => e,
        Err(err) => return diag_error(StatusCode::BAD_REQUEST, err.code()),
    };
    // Actor is derived strictly server-side — never accepted from untrusted request JSON.
    let delegation_record = match DiaryFixAccessAuditRecord::from_envelope(
        &parsed.audit_id,
        parsed.timestamp_ms,
        DiaryFixActor::LocalDiag,
        &envelope,
    ) {
        Ok(r) => r,
        Err(err) => return diag_error(StatusCode::BAD_REQUEST, err.code()),
    };
    if let Err(err) = state.source.record_delegate_audit(delegation_record.clone()) {
        return diag_error(StatusCode::SERVICE_UNAVAILABLE, err.code());
    }

    diag_json_response(
        StatusCode::OK,
        &DelegateBriefResponse {
            brief,
            envelope,
            delegation_record,
        },
    )
}

struct PatchReviewRequest {
    audit_id: String,
    allowed_paths: Vec<String>,
    allow_new_files: bool,
    unified_diff: String,
}

impl<'de> Deserialize<'de> for PatchReviewRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "audit_id",
            "allowed_paths",
            "allow_new_files",
            "unified_diff",
        ];

        struct ReqVisitor;

        impl<'de> Visitor<'de> for ReqVisitor {
            type Value = PatchReviewRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a strict JSON object describing a patch review proposal")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut audit_id: Option<String> = None;
                let mut allowed_paths: Option<Vec<String>> = None;
                let mut allow_new_files: Option<bool> = None;
                let mut unified_diff: Option<String> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "audit_id" => {
                            if audit_id.is_some() {
                                return Err(de::Error::duplicate_field("audit_id"));
                            }
                            audit_id = Some(map.next_value()?);
                        }
                        "allowed_paths" => {
                            if allowed_paths.is_some() {
                                return Err(de::Error::duplicate_field("allowed_paths"));
                            }
                            allowed_paths = Some(map.next_value()?);
                        }
                        "allow_new_files" => {
                            if allow_new_files.is_some() {
                                return Err(de::Error::duplicate_field("allow_new_files"));
                            }
                            allow_new_files = Some(map.next_value()?);
                        }
                        "unified_diff" => {
                            if unified_diff.is_some() {
                                return Err(de::Error::duplicate_field("unified_diff"));
                            }
                            unified_diff = Some(map.next_value()?);
                        }
                        other => return Err(de::Error::unknown_field(other, FIELDS)),
                    }
                }

                Ok(PatchReviewRequest {
                    audit_id: audit_id.ok_or_else(|| de::Error::missing_field("audit_id"))?,
                    allowed_paths: allowed_paths
                        .ok_or_else(|| de::Error::missing_field("allowed_paths"))?,
                    allow_new_files: allow_new_files
                        .ok_or_else(|| de::Error::missing_field("allow_new_files"))?,
                    unified_diff: unified_diff
                        .ok_or_else(|| de::Error::missing_field("unified_diff"))?,
                })
            }
        }

        deserializer.deserialize_map(ReqVisitor)
    }
}

/// `POST /patch-review`: strictly validates a returned cloud unified diff against its delegated
/// slice allowlist and privacy rules (`400` fail-closed on any violation; NEVER applied to disk,
/// ZERO `std::fs` writes, ZERO `git apply`, ZERO outbound network calls).
pub async fn serve_diary_diag_patch_review(
    State(state): State<DiaryDiagState>,
    req: Request,
) -> Response<Body> {
    if !state.config.enabled {
        return diag_error(StatusCode::NOT_FOUND, "disabled");
    }
    if req.method() != Method::POST {
        return diag_method_not_allowed("POST");
    }
    if let Err(res) = authenticate_and_check_origin(&state, req.headers(), true) {
        return *res;
    }
    if !has_json_content_type(req.headers()) {
        return diag_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type");
    }
    let raw_body =
        match axum::body::to_bytes(req.into_body(), MAX_PATCH_REVIEW_REQUEST_BYTES).await {
            Ok(b) => b,
            Err(_) => return diag_error(StatusCode::BAD_REQUEST, DiaryDiagError::Oversized.code()),
        };
    if raw_body.is_empty() || raw_body.contains(&0u8) {
        return diag_error(StatusCode::BAD_REQUEST, "invalid_request");
    }
    let parsed: PatchReviewRequest = match serde_json::from_slice(&raw_body) {
        Ok(v) => v,
        Err(_) => return diag_error(StatusCode::BAD_REQUEST, "invalid_request"),
    };
    let allowed_refs: Vec<&str> = parsed.allowed_paths.iter().map(String::as_str).collect();
    let proposal = match SlicePatchProposal::try_new(
        &parsed.audit_id,
        &allowed_refs,
        parsed.allow_new_files,
        &parsed.unified_diff,
    ) {
        Ok(p) => p,
        Err(err) => return diag_error(StatusCode::BAD_REQUEST, err.code()),
    };
    let receipt = match validate_returned_patch(&proposal) {
        Ok(r) => r,
        Err(err) => return diag_error(StatusCode::BAD_REQUEST, err.code()),
    };
    if let Err(err) = state.source.record_patch_receipt(receipt.clone()) {
        return diag_error(StatusCode::SERVICE_UNAVAILABLE, err.code());
    }
    diag_json_response(StatusCode::OK, &receipt)
}

async fn serve_diary_diag_not_found() -> Response<Body> {
    diag_error(StatusCode::NOT_FOUND, "not_found")
}

/// Build the fail-closed read-only Diary diagnostics Axum [`Router`] (ready for a 2-line mount
/// after Security audit; NOT wired to any live server route yet).
pub fn diary_diag_router(state: DiaryDiagState) -> Router {
    Router::new()
        .route("/structure", any(serve_diary_diag_structure))
        .route("/logs", any(serve_diary_diag_logs))
        .route("/delegate-brief", any(serve_diary_diag_delegate_brief))
        .route("/patch-review", any(serve_diary_diag_patch_review))
        .fallback(serve_diary_diag_not_found)
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_diary_db() -> Result<Connection, DiaryDiagError> {
        let conn = Connection::open_in_memory().map_err(|_| DiaryDiagError::SqliteError)?;
        conn.execute_batch(
            "PRAGMA user_version = 7;
             CREATE TABLE entries(
                 id INTEGER PRIMARY KEY,
                 title TEXT NOT NULL DEFAULT 'SYNTH_DEFAULT_SECRET_TITLE',
                 body TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE attachments(
                 id INTEGER PRIMARY KEY,
                 filename TEXT NOT NULL,
                 size_bytes INTEGER NOT NULL
             );
             CREATE TABLE tags(
                 id INTEGER PRIMARY KEY,
                 label TEXT NOT NULL
             );
             INSERT INTO entries(id, title, body, updated_at) VALUES
                 (1, 'CANARY_TITLE_ALPHA', 'CANARY_BODY_ONE_DO_NOT_LEAK', 1700000001000),
                 (2, 'CANARY_TITLE_BETA',  'CANARY_BODY_TWO_DO_NOT_LEAK!', 1700000005000);
             INSERT INTO attachments(id, filename, size_bytes) VALUES
                 (1, '/var/tmp/synthetic/CANARY_FILENAME.png', 1024);
             INSERT INTO tags(id, label) VALUES
                 (1, 'CANARY_TAG_NAME'),
                 (2, 'CANARY_SECOND_TAG');",
        )
        .map_err(|_| DiaryDiagError::SqliteError)?;
        Ok(conn)
    }

    #[test]
    fn config_is_strictly_off_by_default_and_fails_closed() {
        assert!(!DiaryDiagConfig::default().enabled);
        assert_eq!(
            DiaryDiagConfig::from_lookup(&|_| None),
            Ok(DiaryDiagConfig { enabled: false })
        );
        assert_eq!(
            DiaryDiagConfig::from_lookup(&|_| Some(String::new())),
            Ok(DiaryDiagConfig { enabled: false })
        );
        assert_eq!(
            DiaryDiagConfig::from_lookup(&|_| Some("1".to_owned())),
            Ok(DiaryDiagConfig { enabled: true })
        );
        for bad in ["true", "yes", "0", " 1", "1 "] {
            assert_eq!(
                DiaryDiagConfig::from_lookup(&|_| Some(bad.to_owned())),
                Err(DiaryDiagError::InvalidConfig)
            );
        }
    }

    #[test]
    fn structure_snapshot_contains_only_schema_counts_bytes_and_timestamps() -> Result<(), DiaryDiagError> {
        let conn = synthetic_diary_db()?;
        let snap = snapshot_from_sqlite(&conn, DiaryHealthStatus::Ok, 1_700_000_010_000)?;
        assert_eq!(snap.schema_version(), 7);
        assert_eq!(snap.health(), DiaryHealthStatus::Ok);
        assert_eq!(snap.captured_at_ms(), 1_700_000_010_000);
        assert_eq!(snap.counts().entries, 2);
        assert_eq!(snap.counts().attachments, 1);
        assert_eq!(snap.counts().tags, 2);
        assert_eq!(snap.counts().attachment_bytes, 1024);
        // 27 + 28 body bytes + 1024 attachment bytes = 1079
        assert_eq!(snap.counts().total_bytes, 27 + 28 + 1024);
        assert_eq!(snap.last_write_at_ms(), Some(1_700_000_005_000));
        assert_eq!(snap.tables().len(), 3);

        let json = serde_json::to_string(&snap).map_err(|_| DiaryDiagError::PrivacyViolation)?;
        for canary in [
            "CANARY_TITLE_ALPHA",
            "CANARY_TITLE_BETA",
            "CANARY_BODY_ONE_DO_NOT_LEAK",
            "CANARY_BODY_TWO_DO_NOT_LEAK",
            "CANARY_FILENAME",
            "CANARY_TAG_NAME",
            "CANARY_SECOND_TAG",
            "SYNTH_DEFAULT_SECRET_TITLE",
            "/var/tmp/synthetic",
        ] {
            assert!(
                !json.contains(canary),
                "snapshot leaked forbidden canary {canary}: {json}"
            );
        }
        Ok(())
    }

    #[test]
    fn structure_snapshot_rejects_unsafe_table_names() -> Result<(), DiaryDiagError> {
        let conn = Connection::open_in_memory().map_err(|_| DiaryDiagError::SqliteError)?;
        conn.execute_batch("CREATE TABLE \"bad-name\"(id INTEGER PRIMARY KEY);")
            .map_err(|_| DiaryDiagError::SqliteError)?;
        assert_eq!(
            snapshot_from_sqlite(&conn, DiaryHealthStatus::Ok, 1),
            Err(DiaryDiagError::SchemaInvalid)
        );
        Ok(())
    }

    #[test]
    fn sanitized_log_parser_strips_all_extra_fields_and_collapses_free_text() -> Result<(), DiaryDiagError> {
        let raw = r#"{
            "timestamp_ms": 1700000009000,
            "code": "storage_busy_503",
            "subsystem": "storage",
            "http_status": 503,
            "reason": "my private entry quote 'hello world' at /var/tmp/alice/notes.md",
            "message": "CANARY_MESSAGE_SECRET",
            "body": "CANARY_ENTRY_BODY",
            "title": "CANARY_TITLE",
            "username": "alice",
            "email": "alice@example.test",
            "path": "/var/lib/diary-store/entry.md",
            "token": "nvs_0123456789abcdef0123456789abcdef"
        }"#;
        let entry = parse_sanitized_log_line(raw)?;
        assert_eq!(entry.timestamp_ms(), 1_700_000_009_000);
        assert_eq!(entry.code(), "storage_busy_503");
        assert_eq!(entry.subsystem(), DiarySubsystem::Storage);
        assert_eq!(entry.http_status(), Some(503));
        assert_eq!(entry.redacted_reason(), RedactedReason::Redacted);

        let json = serde_json::to_string(&entry).map_err(|_| DiaryDiagError::PrivacyViolation)?;
        for canary in [
            "CANARY_MESSAGE_SECRET",
            "CANARY_ENTRY_BODY",
            "CANARY_TITLE",
            "alice",
            "example.test",
            "/var/tmp/",
            "/var/",
            "hello world",
            "nvs_",
        ] {
            assert!(!json.contains(canary), "log entry leaked {canary}: {json}");
        }
        Ok(())
    }

    #[test]
    fn sanitized_log_parser_preserves_allowlisted_reason_and_rejects_bad_codes() -> Result<(), DiaryDiagError> {
        let ok_line = r#"{"ts":1700000012000,"code":"vault_401","subsystem":"vault","status":401,"reason":"step_up_required"}"#;
        let parsed = parse_sanitized_log_line(ok_line)?;
        assert_eq!(parsed.redacted_reason(), RedactedReason::StepUpRequired);
        assert_eq!(parsed.subsystem(), DiarySubsystem::Vault);

        for bad_line in [
            r#"{"ts":1,"code":"/etc/passwd","subsystem":"vault"}"#,
            r#"{"ts":1,"code":"nvs_secret1234","subsystem":"auth"}"#,
            r#"{"ts":1,"code":"err.nvs_secret1234","subsystem":"auth"}"#,
            r#"{"ts":1,"code":"a.eyJhbGciOiJIUzI1NiJ9.eyJhIjoiYiJ9","subsystem":"auth"}"#,
            r#"{"ts":1,"code":"diary.db","subsystem":"storage"}"#,
            r#"{"ts":1,"code":"secret_notes.md","subsystem":"storage"}"#,
            r#"{"ts":1,"code":"quote'bad","subsystem":"sync"}"#,
            r#"{"ts":1,"code":"alice@example.test","subsystem":"sync"}"#,
            r#"{"ts":1,"code":"ok","status":999}"#,
            r#"{"ts":1,"code":"aaaaaaaaaaaaaaaaaaaa12345678901234567890"}"#,
        ] {
            assert!(
                parse_sanitized_log_line(bad_line).is_err(),
                "expected rejection for {bad_line}"
            );
        }
        assert!(SafeCodeToken::try_new("disk-full").is_ok());

        let huge = format!(r#"{{"ts":1,"code":"ok","pad":"{}"}}"#, "x".repeat(MAX_RAW_LOG_LINE_BYTES));
        assert_eq!(parse_sanitized_log_line(&huge), Err(DiaryDiagError::Oversized));
        Ok(())
    }

    #[test]
    fn filter_sanitized_logs_enforces_limit_and_drops_bad_lines() {
        let lines = [
            "not json",
            r#"{"ts":10,"code":"ok_one","subsystem":"sync","reason":"timeout"}"#,
            r#"{"ts":11,"code":"bad/path","subsystem":"sync"}"#,
            r#"{"ts":12,"code":"ok_two","subsystem":"backup","reason":"storage_busy"}"#,
            r#"{"ts":13,"code":"ok_three","subsystem":"vault","reason":"unauthorized"}"#,
        ];
        let out = filter_sanitized_logs(&lines, 2);
        assert_eq!(out.len(), 2);
        assert_eq!(out.first().map(SanitizedErrorLogEntry::code), Some("ok_one"));
        assert_eq!(out.get(1).map(SanitizedErrorLogEntry::code), Some("ok_two"));
    }

    #[test]
    fn slice_fix_brief_accepts_minimal_brief_and_rejects_unredacted_or_oversized() -> Result<(), DiaryDiagError> {
        let brief = SliceFixBrief::try_new(
            "rs/bins/noevia-server/src/diary_origin.rs:serve_diary_origin",
            "handover_replay_401",
            DiarySubsystem::Handover,
            Some(401),
            RedactedReason::Unauthorized,
            "Return 401 with zero vault headers when parent session is missing",
        )?;
        let json = brief.to_redacted_json()?;
        assert!(json.len() <= MAX_BRIEF_TOTAL_BYTES);
        assert!(json.contains("handover_replay_401"));

        // Adversarial rejections (must fail closed with zero truncation).
        let win_path = format!("{}:\\{}\\alice\\diary.rs", "C", "Users");
        let rel_home = format!("{}/alice/notes", "home");
        let rel_users = format!("{}/alice/diary", "Users");
        let bad_scopes = [
            "/var/lib/diary-store/entry.md",
            "rs/../secrets.rs",
            win_path.as_str(),
            rel_home.as_str(),
            rel_users.as_str(),
            "https://app.example.test/diary",
            "OpenCloud-Drive/notes",
            "nvs_0123456789abcdef0123456789abcdef",
            "rs/src/sk-0123456789abcdef.rs",
            "bearer:tok123",
            "scope with spaces",
        ];
        for s in bad_scopes {
            assert!(
                SliceFixBrief::try_new(
                    s,
                    "err_500",
                    DiarySubsystem::Sync,
                    Some(500),
                    RedactedReason::StorageBusy,
                    "Retry after backoff",
                )
                .is_err(),
                "expected scope rejection for {s}"
            );
        }

        let synth_home_summary = format!("Failed reading /{}/synthetic/note.md", "home");
        let bad_summaries = [
            "User wrote 'dear diary synthetic secret' here",
            "Line one\nLine two",
            synth_home_summary.as_str(),
            "Failed reading /srv/private/note",
            "Array [1, 2, 3] leaked",
            "Failed on C:private",
            "Failed for alice@example.test",
            "See https://evil.example.org/payload",
            "Header contained Bearer synthetic_token_1234",
            "Header bearer:tok123",
            "token:nvs_0123456789abcdef0123",
            "(sk-0123456789abcdef0123)",
            "jwt:eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ",
            "Token nvs_abcdef0123456789abcdef0123456789",
            "Raw JSON {\"entry\":\"body\"} leaked",
            "Opaque AbCdEfGhIjKlMnOpQrStUvWxYz0123456789",
        ];
        for msg in bad_summaries {
            assert!(
                SliceFixBrief::try_new(
                    "diary.sync.retry",
                    "err_500",
                    DiarySubsystem::Sync,
                    Some(500),
                    RedactedReason::StorageBusy,
                    msg,
                )
                .is_err(),
                "expected summary rejection for {msg}"
            );
        }

        // Combined serialized length exceeding MAX_BRIEF_TOTAL_BYTES (512) even when every
        // individual field fits within its own cap.
        let max_scope = "a".repeat(MAX_SLICE_SCOPE_LEN);
        let max_code = "c".repeat(MAX_TOKEN_LEN);
        let max_summary = "ok ".repeat(80); // 240 bytes including trailing space -> 239 trimmed
        assert_eq!(
            SliceFixBrief::try_new(
                &max_scope,
                &max_code,
                DiarySubsystem::Connector,
                Some(503),
                RedactedReason::IntegrityCheckFailed,
                &max_summary,
            ),
            Err(DiaryDiagError::Oversized)
        );

        // Oversized summary rejected.
        let long_summary = "a ".repeat(130);
        assert_eq!(
            SliceFixBrief::try_new(
                "diary.sync.retry",
                "err_500",
                DiarySubsystem::Sync,
                Some(500),
                RedactedReason::StorageBusy,
                &long_summary,
            ),
            Err(DiaryDiagError::Oversized)
        );
        Ok(())
    }

    #[test]
    fn slice_scope_allows_multi_segment_repo_paths_with_digits_and_blocks_opaque_segments(
    ) -> Result<(), DiaryDiagError> {
        for ok_scope in [
            "rs/bins/noevia-server/src/t3_bridge.rs",
            "rs/bins/noevia-server/src/t3_bridge.rs:serve_frame_host",
            "web/src/v2/surfaces/DiaryLock.tsx",
        ] {
            let parsed = SafeSliceScope::try_new(ok_scope)?;
            assert_eq!(parsed.as_str(), ok_scope);
        }
        for bad_scope in [
            "rs/src/eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ",
            "rs/src/token_nvs_0123456789abcdef.rs",
            "rs/src/token-nvs_0123456789abcdef.rs",
            "rs/bins/0123456789abcdef0123456789abcdef.rs",
        ] {
            assert_eq!(
                SafeSliceScope::try_new(bad_scope),
                Err(DiaryDiagError::PrivacyViolation),
                "expected rejection for {bad_scope}"
            );
        }
        // Underscore- and hyphen-joined token prefixes rejected in SafeSummaryText & SafeCodeToken.
        assert_eq!(
            SafeSummaryText::try_new("Saw token_nvs_0123456789abcdef"),
            Err(DiaryDiagError::PrivacyViolation)
        );
        assert_eq!(
            SafeSummaryText::try_new("Saw token-nvs_0123456789abcdef"),
            Err(DiaryDiagError::PrivacyViolation)
        );
        assert_eq!(
            SafeCodeToken::try_new("err-sk-0123456789abcdef"),
            Err(DiaryDiagError::PrivacyViolation)
        );
        assert_eq!(
            SafeAuditId::try_new("audit-nvs_0123456789abcdef"),
            Err(DiaryDiagError::PrivacyViolation)
        );
        assert_eq!(
            SafeAuditId::try_new("0123456789abcdef0123456789abcdef"),
            Err(DiaryDiagError::PrivacyViolation)
        );
        Ok(())
    }

    #[test]
    fn slice_delegate_envelope_enforces_paths_synthetic_first_and_byte_cap(
    ) -> Result<(), DiaryDiagError> {
        let brief = SliceFixBrief::try_new(
            "rs/bins/noevia-server/src/t3_bridge.rs:serve_frame_host",
            "bridge_403",
            DiarySubsystem::Vault,
            Some(403),
            RedactedReason::ForbiddenOrigin,
            "Return 403 when origin header mismatches",
        )?;

        // Valid synthetic-first envelope with multi-segment repo code paths.
        let env = SliceDelegateEnvelope::try_new(
            brief.clone(),
            &[
                "rs/bins/noevia-server/src/t3_bridge.rs",
                "rs/bins/noevia-server/src/diary_origin.rs",
            ],
            true,
            None,
            false,
        )?;
        assert!(env.synthetic_first());
        assert!(!env.testing_mode());
        assert_eq!(env.allowed_files().len(), 2);
        let json = env.to_redacted_json()?;
        assert!(json.len() <= MAX_ENVELOPE_TOTAL_BYTES);

        // Non-synthetic requires BOTH testing_mode=true AND a valid real_slice_audit_id.
        assert_eq!(
            SliceDelegateEnvelope::try_new(
                brief.clone(),
                &["rs/bins/noevia-server/src/diary_origin.rs"],
                false,
                None,
                true,
            ),
            Err(DiaryDiagError::PrivacyViolation)
        );
        assert_eq!(
            SliceDelegateEnvelope::try_new(
                brief.clone(),
                &["rs/bins/noevia-server/src/diary_origin.rs"],
                false,
                Some("audit-20270102-0001"),
                false,
            ),
            Err(DiaryDiagError::PrivacyViolation)
        );
        assert_eq!(
            SliceDelegateEnvelope::try_new(
                brief.clone(),
                &["rs/bins/noevia-server/src/diary_origin.rs"],
                true,
                Some("audit-20270102-0001"),
                false,
            ),
            Err(DiaryDiagError::PrivacyViolation)
        );
        let real_testing = SliceDelegateEnvelope::try_new(
            brief.clone(),
            &["rs/bins/noevia-server/src/diary_origin.rs"],
            false,
            Some("11111111-1111-4111-8111-111111111111"),
            true,
        )?;
        assert!(!real_testing.synthetic_first());
        assert!(real_testing.testing_mode());
        assert_eq!(
            real_testing.real_slice_audit_id(),
            Some("11111111-1111-4111-8111-111111111111")
        );

        // Forbidden repo code paths (licence wall, Diary, home, memory, env, secrets, traversal).
        let synth_home_path = format!("{}/alice/diary.rs", "home");
        let synth_ssh_path = format!("rs/{}/config.rs", "ssh");
        let synth_leading_ssh_path = format!("{}/config.rs", "ssh");
        let bad_paths = [
            "rs/../../etc/passwd.rs",
            "/abs/src/main.rs",
            synth_home_path.as_str(),
            synth_ssh_path.as_str(),
            synth_leading_ssh_path.as_str(),
            ".rs",
            "rs/.json",
            "hub/idea-sources/reddit-2027-01-01/src/lib.rs",
            "rs/bins/noevia-server/.env.json",
            "rs/bins/noevia-server/secrets.toml",
            "rs/bins/noevia-server/src/credentials.rs",
            "novie-home/state.json",
            "novie-memory/index.json",
            "noevia-diary/store.rs",
            "diaryro/data.sql",
            "notes/entry.md",
            "rs/bins/noevia-server/src/tls.pem",
            "rs/bins/noevia-server/src/signing.key",
            "rs/src/nvs_0123456789abcdef.rs",
            "rs/src/token-nvs_0123456789.rs",
            "rs/bins/noevia-server/src/0123456789abcdef0123456789abcdef.rs",
        ];
        for bad in bad_paths {
            assert_eq!(
                SliceDelegateEnvelope::try_new(brief.clone(), &[bad], true, None, false),
                Err(DiaryDiagError::PrivacyViolation),
                "expected allowed_files rejection for {bad}"
            );
        }

        // Empty list, duplicate path, and > MAX_ALLOWED_FILES rejected.
        assert_eq!(
            SliceDelegateEnvelope::try_new(brief.clone(), &[], true, None, false),
            Err(DiaryDiagError::PrivacyViolation)
        );
        assert_eq!(
            SliceDelegateEnvelope::try_new(
                brief.clone(),
                &[
                    "rs/bins/noevia-server/src/diary_origin.rs",
                    "rs/bins/noevia-server/src/diary_origin.rs",
                ],
                true,
                None,
                false,
            ),
            Err(DiaryDiagError::SchemaInvalid)
        );
        let too_many = [
            "rs/a.rs", "rs/b.rs", "rs/c.rs", "rs/d.rs", "rs/e.rs", "rs/f.rs", "rs/g.rs", "rs/h.rs",
            "rs/i.rs",
        ];
        assert_eq!(
            SliceDelegateEnvelope::try_new(brief, &too_many, true, None, false),
            Err(DiaryDiagError::Oversized)
        );
        Ok(())
    }

    #[test]
    fn audit_record_and_cloud_exception_check() -> Result<(), DiaryDiagError> {
        let brief = SliceFixBrief::try_new(
            "rs/bins/noevia-server/src/t3_bridge.rs",
            "bridge_403",
            DiarySubsystem::Vault,
            Some(403),
            RedactedReason::ForbiddenOrigin,
            "Reject mismatched origin cleanly",
        )?;
        let env = SliceDelegateEnvelope::try_new(
            brief,
            &["rs/bins/noevia-server/src/t3_bridge.rs"],
            false,
            Some("audit-20270102-0001"),
            true,
        )?;
        assert_eq!(
            DiaryFixAccessAuditRecord::from_envelope(
                "wrong-audit-id-0001",
                1_700_000_020_000,
                DiaryFixActor::Novie,
                &env,
            ),
            Err(DiaryDiagError::PrivacyViolation)
        );
        let rec = DiaryFixAccessAuditRecord::from_envelope(
            "audit-20270102-0001",
            1_700_000_020_000,
            DiaryFixActor::Novie,
            &env,
        )?;
        assert_eq!(rec.actor(), DiaryFixActor::Novie);
        assert!(!rec.synthetic());
        assert!(rec.testing_mode_only());
        assert_eq!(rec.symptom_code(), "bridge_403");
        let rec_json = serde_json::to_string(&rec).map_err(|_| DiaryDiagError::PrivacyViolation)?;
        assert!(!rec_json.contains("allowed_files"));
        assert!(!rec_json.contains("expected_behavior"));

        // Non-synthetic outside testing_mode_only is forbidden.
        assert_eq!(
            DiaryFixAccessAuditRecord::try_new(
                "audit-20270102-0002",
                1_700_000_020_001,
                DiaryFixActor::CodeDelegate,
                "diary.sync",
                false,
                "err_500",
                false,
            ),
            Err(DiaryDiagError::PrivacyViolation)
        );

        // Deterministic cloud-exception shutoff predicate.
        assert!(!turn_off_cloud_exception_check(false, false));
        assert!(!turn_off_cloud_exception_check(true, false));
        assert!(!turn_off_cloud_exception_check(false, true));
        assert!(turn_off_cloud_exception_check(true, true));
        Ok(())
    }

    #[test]
    fn returned_patch_validator_accepts_scoped_diff_and_fails_closed() -> Result<(), DiaryDiagError>
    {
        let valid_diff = "\
diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs
index 1234567..89abcdef 100644
--- a/rs/bins/noevia-server/src/diary_diag.rs
+++ b/rs/bins/noevia-server/src/diary_diag.rs
@@ -10,3 +10,4 @@
 pub const A: usize = 1;
-pub const B: usize = 2;
+pub const B: usize = 3;
+pub const C: usize = 4;
 pub const D: usize = 5;
";
        let proposal = SlicePatchProposal::try_new(
            "audit-20270102-0100",
            &["rs/bins/noevia-server/src/diary_diag.rs"],
            false,
            valid_diff,
        )?;
        let receipt = validate_returned_patch(&proposal)?;
        assert_eq!(receipt.audit_id(), "audit-20270102-0100");
        assert_eq!(
            receipt.validated_paths(),
            &["rs/bins/noevia-server/src/diary_diag.rs".to_owned()]
        );
        assert_eq!(receipt.added_lines(), 2);
        assert_eq!(receipt.removed_lines(), 1);
        assert_eq!(receipt.verdict(), "accepted_for_review");
        assert_eq!(receipt.patch_sha256(), server_auth::js::digest(valid_diff));

        // Explicit new file allowed ONLY when allow_new_files == true and mode == 100644.
        let new_file_diff = "\
diff --git a/rs/bins/noevia-server/src/new_helper.rs b/rs/bins/noevia-server/src/new_helper.rs
new file mode 100644
index 0000000..abcdef1
--- /dev/null
+++ b/rs/bins/noevia-server/src/new_helper.rs
@@ -0,0 +1,3 @@
+pub fn ok() -> bool {
+    true
+}
";
        let new_denied = SlicePatchProposal::try_new(
            "audit-20270102-0101",
            &["rs/bins/noevia-server/src/new_helper.rs"],
            false,
            new_file_diff,
        )?;
        assert_eq!(
            validate_returned_patch(&new_denied),
            Err(DiaryDiagError::PrivacyViolation)
        );
        let new_allowed = SlicePatchProposal::try_new(
            "audit-20270102-0101",
            &["rs/bins/noevia-server/src/new_helper.rs"],
            true,
            new_file_diff,
        )?;
        assert_eq!(validate_returned_patch(&new_allowed)?.added_lines(), 3);

        // Forbidden allowed_paths rejected at proposal construction.
        let synth_home = format!("{}/novie/notes.rs", "home");
        let synth_ssh = format!(".{}/config.rs", "ssh");
        for bad_allowed in [
            "rs/Cargo.lock",
            "noevia-diary/store.rs",
            synth_home.as_str(),
            synth_ssh.as_str(),
            "hub/idea-sources/reddit-2027-01-01/src/lib.rs",
            "rs/bins/noevia-server/.env.json",
        ] {
            assert!(
                SlicePatchProposal::try_new(
                    "audit-20270102-0102",
                    &[bad_allowed],
                    false,
                    valid_diff,
                )
                .is_err(),
                "expected forbidden allowed_path rejection: {bad_allowed}"
            );
        }

        // Adversarial diffs ALL fail closed.
        let diary_marker = format!("noevia-{}", "diary");
        let secret_tok = format!("nvs_{}", "supersecret123456");
        let bad_diffs = [
            // Path outside allowed_paths.
            "diff --git a/rs/bins/noevia-server/src/other.rs b/rs/bins/noevia-server/src/other.rs\n--- a/rs/bins/noevia-server/src/other.rs\n+++ b/rs/bins/noevia-server/src/other.rs\n@@ -1 +1 @@\n-a\n+b\n".to_owned(),
            // Rename mismatch.
            "diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/other.rs\nrename from a\nrename to b\n".to_owned(),
            // Mode change / symlink 120000.
            "diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\nnew file mode 120000\nindex 0000000..1234567\n--- /dev/null\n+++ b/rs/bins/noevia-server/src/diary_diag.rs\n@@ -0,0 +1 @@\n+x\n".to_owned(),
            // Binary patch.
            "diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\nGIT binary patch\n".to_owned(),
            "diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\nBinary files a/x and b/x differ\n".to_owned(),
            // Deleted file mode.
            "diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\ndeleted file mode 100644\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n".to_owned(),
            // Secret prefix in hunk line.
            format!("diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ b/rs/bins/noevia-server/src/diary_diag.rs\n@@ -1 +1 @@\n-a\n+let tok = \"{secret_tok}\";\n"),
            // Diary marker in hunk line.
            format!("diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ b/rs/bins/noevia-server/src/diary_diag.rs\n@@ -1 +1 @@\n-a\n+// read {diary_marker}\n"),
            // Truncated hunk (declared 2 added lines, only 1 provided).
            "diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ b/rs/bins/noevia-server/src/diary_diag.rs\n@@ -1,1 +1,2 @@\n-a\n+b\n".to_owned(),
            // Unmatched +++ header.
            "diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ b/rs/bins/noevia-server/src/other.rs\n@@ -1 +1 @@\n-a\n+b\n".to_owned(),
            // Forbidden secret / Diary marker in hunk header context tail.
            format!("diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ b/rs/bins/noevia-server/src/diary_diag.rs\n@@ -1 +1 @@ fn f() /* {secret_tok} */\n-a\n+b\n"),
            format!("diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ b/rs/bins/noevia-server/src/diary_diag.rs\n@@ -1 +1 @@ // {diary_marker}\n-a\n+b\n"),
            // Malformed hunk header trailing text without leading space.
            "diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ b/rs/bins/noevia-server/src/diary_diag.rs\n@@ -1 +1 @@garbage\n-a\n+b\n".to_owned(),
            // Zero-width / Trojan Source bidi override inside hunk.
            "diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ b/rs/bins/noevia-server/src/diary_diag.rs\n@@ -1 +1 @@\n-a\n+n\u{200b}vs_split\n".to_owned(),
            "diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ b/rs/bins/noevia-server/src/diary_diag.rs\n@@ -1 +1 @@\n-a\n+// \u{202e}bidi\n".to_owned(),
        ];
        for (idx, bad) in bad_diffs.iter().enumerate() {
            let p = SlicePatchProposal::try_new(
                "audit-20270102-0103",
                &["rs/bins/noevia-server/src/diary_diag.rs"],
                true,
                bad,
            );
            assert!(
                p.and_then(|prop| validate_returned_patch(&prop)).is_err(),
                "expected rejection for bad_diffs[{idx}]"
            );
        }

        // Line-count cap and byte-size cap fail closed.
        let too_many_lines = format!(
            "diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ b/rs/bins/noevia-server/src/diary_diag.rs\n@@ -0,0 +1,{} @@\n{}",
            MAX_PATCH_LINES,
            "+x\n".repeat(MAX_PATCH_LINES)
        );
        assert_eq!(
            SlicePatchProposal::try_new(
                "audit-20270102-0104",
                &["rs/bins/noevia-server/src/diary_diag.rs"],
                false,
                &too_many_lines,
            ),
            Err(DiaryDiagError::Oversized)
        );
        let too_big = "x".repeat(MAX_PATCH_BYTES + 1);
        assert_eq!(
            SlicePatchProposal::try_new(
                "audit-20270102-0105",
                &["rs/bins/noevia-server/src/diary_diag.rs"],
                false,
                &too_big,
            ),
            Err(DiaryDiagError::Oversized)
        );
        Ok(())
    }
}
