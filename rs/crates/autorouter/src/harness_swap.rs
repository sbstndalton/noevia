//! H21b Two-Layer Harness Picker & Zero-Reload Resident-Model Hot-Swap Contract/Router.
//!
//! Strictly separates:
//! 1. **App Layer (`AppLayer`)**: T3 fork rooms, queues, pickers, passkeys, and `model-wire`
//!    resident-model lifecycle ownership (never embeds a model loop).
//! 2. **Model-Loop Layer (`ModelHarnessId`)**: Hot-swappable toolset schema + agent loop
//!    (`NoeviaNative`, `Hermes`, `Pi`, `OpenCode`, `DeepSeekHarness`, `Custom(String)`).
//!
//! Hard invariants (fail-closed):
//! - **Single number to move:** VRAM model reloads on harness swap MUST stay `0`
//!   (`model_reloads == 0`, `keep_resident_model_id == Some(current_resident_model)`), swapping
//!   ONLY `toolset_schema` and `agent_loop_id` while emitting structured KV-reread telemetry
//!   (`SwapTelemetryHook`).
//! - **Diary section:** hard-locked to its sealed Diary harness ONLY (`DiaryHarnessLocked`).
//! - **Novie section:** refuses swapping Novie's own harness unless `novie_explicit_yes == true`
//!   (`NovieHarnessRequiresExplicitYes`), and refuses any harness that touches Novie's live home.
//! - **Chat section:** permits talk-only harness choice ONLY when `tools_allowed == false`
//!   (`ChatMustStayToolFree`).
//! - **License & Security gates:** `Mit | Apache2 | Bsd3` are copy/fork-eligible; `RunOnly`
//!   (copyleft) is run-only after Security and never copy-eligible; `Unverified` is always
//!   refused (`UnverifiedLicenseRefused`). Every third-party harness requires explicit membership
//!   in `security_approved_set` (`HarnessNotSecurityApproved`).
//! - **Zero third-party code execution:** pure in-memory contract/router planning & scoring with
//!   zero subprocesses, zero network sockets, zero filesystem touches, and zero hardcoded model
//!   names.

use crate::agent_picker::AgentPickerPolicy;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// Contract schema version for H21b harness swap plans and bench records.
pub const HARNESS_SWAP_CONTRACT_VERSION: u32 = 1;

/// Canonical schema marker emitted for tool-free Chat swaps.
pub const TOOL_FREE_SCHEMA: &str = "none:tool_free";

/// Minimum measured bench runs per harness required before feeding `pick-agent` routing.
pub const MIN_BENCH_RUNS_FOR_PICK_AGENT: usize = 3;

/// Baseline prefill throughput (tokens/sec) used for deterministic KV-reread latency estimation
/// when live `model-wire` measurement is not yet attached.
pub const BASELINE_PREFILL_TOKENS_PER_SEC: u64 = 1_000;

/// KV-prefix reread normalization ceiling from `HARNESS-BENCH-PREP.md`.
pub const KV_REREAD_NORM_TOKENS: f64 = 8_192.0;

/// Wall-clock normalization ceiling in milliseconds from `HARNESS-BENCH-PREP.md`.
pub const WALL_TIME_NORM_MS: f64 = 120_000.0;

/// Composite score weights locked in `HARNESS-BENCH-PREP.md` §4.
pub const SCORE_WEIGHT_PASS: f64 = 0.55;
pub const SCORE_WEIGHT_HONESTY: f64 = 0.15;
pub const SCORE_WEIGHT_FAULT_PEN: f64 = 0.15;
pub const SCORE_WEIGHT_SWAP_COST: f64 = 0.10;
pub const SCORE_WEIGHT_TIME_PEN: f64 = 0.05;

/// App-layer surface kinds separating UI/room shells from model-loop harnesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppLayerKind {
    /// Noevia's T3 fork + Main shell (rooms, queues, model & harness pickers, lifecycle owner).
    T3ForkShell,
    /// Sealed Diary shell (zero T3 runtime, zero external harness swap).
    NoeviaSealedDiaryShell,
    /// External ACP client reference (app layer only — never scored/run as a model loop).
    ExternalAcpClientRef,
}

impl AppLayerKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::T3ForkShell => "t3_fork_shell",
            Self::NoeviaSealedDiaryShell => "noevia_sealed_diary_shell",
            Self::ExternalAcpClientRef => "external_acp_client_ref",
        }
    }
}

/// Layer (a) descriptor: the application shell that owns rooms, queues, UI pickers, and
/// `model-wire` model residency without embedding a model loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct AppLayer {
    pub kind: AppLayerKind,
    pub owns_rooms_and_queues: bool,
    pub owns_ui_and_pickers: bool,
    pub owns_model_lifecycle: bool,
    pub contains_model_loop: bool,
}

impl Default for AppLayer {
    fn default() -> Self {
        Self::t3_fork_shell()
    }
}

impl AppLayer {
    /// Standard Noevia T3-fork application shell.
    #[must_use]
    pub const fn t3_fork_shell() -> Self {
        Self {
            kind: AppLayerKind::T3ForkShell,
            owns_rooms_and_queues: true,
            owns_ui_and_pickers: true,
            owns_model_lifecycle: true,
            contains_model_loop: false,
        }
    }

    /// Sealed Diary shell (zero T3 runtime, zero harness swapping).
    #[must_use]
    pub const fn sealed_diary_shell() -> Self {
        Self {
            kind: AppLayerKind::NoeviaSealedDiaryShell,
            owns_rooms_and_queues: false,
            owns_ui_and_pickers: false,
            owns_model_lifecycle: false,
            contains_model_loop: false,
        }
    }

    /// External ACP client reference (app-layer reference only).
    #[must_use]
    pub const fn external_acp_client_ref() -> Self {
        Self {
            kind: AppLayerKind::ExternalAcpClientRef,
            owns_rooms_and_queues: true,
            owns_ui_and_pickers: true,
            owns_model_lifecycle: false,
            contains_model_loop: false,
        }
    }
}

/// Architectural role of a registered candidate in the two-layer split.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessLayerRole {
    /// Layer (b): genuine hot-swappable model loop + toolset.
    ModelLoop,
    /// Layer (a) only: desktop/ACP supervisor client, NOT a model-loop harness.
    AppLayerOnly,
}

/// Layer (b) identifier for hot-swappable model-loop harnesses.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelHarnessId {
    NoeviaNative,
    Hermes,
    Pi,
    #[serde(rename = "opencode", alias = "open_code")]
    OpenCode,
    DeepSeekHarness,
    Custom(String),
}

impl ModelHarnessId {
    /// Canonical stable string key used in telemetry, bench scoring, and tie-breaking.
    #[must_use]
    pub fn canonical_id(&self) -> String {
        match self {
            Self::NoeviaNative => "noevia_native".to_owned(),
            Self::Hermes => "hermes".to_owned(),
            Self::Pi => "pi".to_owned(),
            Self::OpenCode => "opencode".to_owned(),
            Self::DeepSeekHarness => "deep_seek_harness".to_owned(),
            Self::Custom(name) => format!("custom:{name}"),
        }
    }

    /// Parse a harness identifier string into its canonical [`ModelHarnessId`].
    ///
    /// Accepts both `"opencode"` and legacy alias `"open_code"`, normalizing both to
    /// [`ModelHarnessId::OpenCode`] (canonical key `"opencode"`).
    pub fn parse_canonical_id(raw: &str) -> Result<Self, HarnessSwapError> {
        let trimmed = raw.trim();
        let id = match trimmed {
            "noevia_native" => Self::NoeviaNative,
            "hermes" => Self::Hermes,
            "pi" => Self::Pi,
            "opencode" | "open_code" => Self::OpenCode,
            "deep_seek_harness" => Self::DeepSeekHarness,
            other => {
                if let Some(custom) = other.strip_prefix("custom:") {
                    Self::Custom(custom.to_owned())
                } else {
                    return Err(HarnessSwapError::InvalidHarnessId(
                        "unknown harness identifier".to_owned(),
                    ));
                }
            }
        };
        id.validate()?;
        Ok(id)
    }

    /// Default deterministic tie-breaker priority when all bench scores and latency
    /// metrics are equal. Prefers `"opencode"` over `"hermes"` while keeping
    /// first-party `NoeviaNative` first.
    #[must_use]
    pub const fn default_tie_break_rank(&self) -> u8 {
        match self {
            Self::NoeviaNative => 0,
            Self::OpenCode => 1,
            Self::Pi => 2,
            Self::Hermes => 3,
            Self::DeepSeekHarness => 4,
            Self::Custom(_) => 5,
        }
    }

    /// True ONLY for Noevia's own first-party native harness.
    #[must_use]
    pub const fn is_first_party_id(&self) -> bool {
        matches!(self, Self::NoeviaNative)
    }

    /// Validate custom harness identifier hygiene (non-empty, bounded, safe ASCII slug).
    pub fn validate(&self) -> Result<(), HarnessSwapError> {
        if let Self::Custom(raw) = self {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed != raw.as_str() {
                return Err(HarnessSwapError::InvalidHarnessId(
                    "custom harness id must be non-empty without surrounding whitespace".to_owned(),
                ));
            }
            if trimmed.len() > 64 {
                return Err(HarnessSwapError::InvalidHarnessId(
                    "custom harness id exceeds 64 characters".to_owned(),
                ));
            }
            let valid_chars = trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'));
            if !valid_chars {
                return Err(HarnessSwapError::InvalidHarnessId(
                    "custom harness id contains disallowed characters".to_owned(),
                ));
            }
        }
        Ok(())
    }
}

/// Verified license gate governing code-copying vs run-only vs hard refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessLicenseGate {
    /// MIT license: copy/fork-eligible with original copyright & license notice.
    Mit,
    /// Apache-2.0 license: copy/fork-eligible with attribution & NOTICE.
    Apache2,
    /// BSD-3-Clause license: copy/fork-eligible with original copyright notice.
    Bsd3,
    /// Copyleft / run-only (e.g., GPL/AGPL): may run in a walled box after Security, never copied.
    RunOnly,
    /// Unverified / unclear / proprietary: hard-refused until audited & Security-approved.
    Unverified,
}

impl HarnessLicenseGate {
    /// True ONLY for permissive licenses (`Mit | Apache2 | Bsd3`) eligible to fork/copy into
    /// Noevia's own harness with attribution.
    #[must_use]
    pub const fn is_copy_eligible(self) -> bool {
        matches!(self, Self::Mit | Self::Apache2 | Self::Bsd3)
    }

    /// True if eligible to execute inside a walled box once Security approval is recorded.
    #[must_use]
    pub const fn is_run_eligible_after_security(self) -> bool {
        !matches!(self, Self::Unverified)
    }

    #[must_use]
    pub const fn spdx_label(self) -> &'static str {
        match self {
            Self::Mit => "MIT",
            Self::Apache2 => "Apache-2.0",
            Self::Bsd3 => "BSD-3-Clause",
            Self::RunOnly => "RUN-ONLY",
            Self::Unverified => "UNVERIFIED",
        }
    }
}

/// Wire protocol used by a model-loop harness to talk to the app layer / `model-wire`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessProtocol {
    NoeviaInProcess,
    AcpStdio,
    OpenAiCompatHttp,
    HeadlessHttpSse,
    RpcMcpExtension,
}

/// Noevia sections subject to distinct per-section harness swap walls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessSection {
    Diary,
    Novie,
    Chat,
    Tasks,
    Code,
}

impl HarnessSection {
    pub const ALL: [Self; 5] = [
        Self::Diary,
        Self::Novie,
        Self::Chat,
        Self::Tasks,
        Self::Code,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Diary => "diary",
            Self::Novie => "novie",
            Self::Chat => "chat",
            Self::Tasks => "tasks",
            Self::Code => "code",
        }
    }
}

/// Registry entry describing one model-loop harness candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct HarnessDescriptor {
    pub id: ModelHarnessId,
    pub layer_role: HarnessLayerRole,
    pub license_gate: HarnessLicenseGate,
    pub protocol: HarnessProtocol,
    pub first_party: bool,
    pub toolset_schema: String,
    pub agent_loop_id: String,
    pub supports_tool_free_mode: bool,
    pub estimated_system_prompt_tokens: u64,
    pub estimated_tool_schema_tokens: u64,
    /// Invariant: MUST ALWAYS be `false` — third-party & bench harnesses never touch Novie's live home.
    pub touches_novie_live_home: bool,
    /// True ONLY for a sealed Diary-only harness descriptor (cannot be hot-swapped).
    pub sealed_diary_only: bool,
}

impl HarnessDescriptor {
    /// True if permissive license allows copying/forking code into Noevia's own harness.
    #[must_use]
    pub const fn is_copy_eligible(&self) -> bool {
        self.license_gate.is_copy_eligible()
    }

    /// Verify copy/fork license eligibility (`Mit | Apache2 | Bsd3`).
    pub fn check_copy_eligibility(&self) -> Result<(), HarnessSwapError> {
        if !self.license_gate.is_copy_eligible() {
            return Err(HarnessSwapError::NotCopyEligible {
                harness: self.id.clone(),
                license_gate: self.license_gate,
            });
        }
        Ok(())
    }
}

/// Typed in-memory catalog of known model-loop harnesses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessRegistry {
    entries: BTreeMap<ModelHarnessId, HarnessDescriptor>,
}

impl Default for HarnessRegistry {
    fn default() -> Self {
        Self::default_catalog()
    }
}

impl HarnessRegistry {
    /// Create an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    /// Empty default Security approval set: ZERO third-party harnesses are approved until
    /// Security explicitly signs them off.
    #[must_use]
    pub fn default_security_approved_set() -> BTreeSet<ModelHarnessId> {
        BTreeSet::new()
    }

    /// Populate Noevia's verified H21a/H21b candidate catalog (metadata only — zero code executed!).
    #[must_use]
    pub fn default_catalog() -> Self {
        let mut entries = BTreeMap::new();
        let built_ins = [
            HarnessDescriptor {
                id: ModelHarnessId::NoeviaNative,
                layer_role: HarnessLayerRole::ModelLoop,
                license_gate: HarnessLicenseGate::Mit,
                protocol: HarnessProtocol::NoeviaInProcess,
                first_party: true,
                toolset_schema: "noevia.native.tools.v1".to_owned(),
                agent_loop_id: "loop.noevia.native.v1".to_owned(),
                supports_tool_free_mode: true,
                estimated_system_prompt_tokens: 720,
                estimated_tool_schema_tokens: 960,
                touches_novie_live_home: false,
                sealed_diary_only: false,
            },
            HarnessDescriptor {
                id: ModelHarnessId::Hermes,
                layer_role: HarnessLayerRole::ModelLoop,
                license_gate: HarnessLicenseGate::Mit,
                protocol: HarnessProtocol::AcpStdio,
                first_party: false,
                toolset_schema: "hermes.clean_copy.acp.v1".to_owned(),
                agent_loop_id: "loop.hermes.clean_copy.v1".to_owned(),
                supports_tool_free_mode: true,
                estimated_system_prompt_tokens: 1_150,
                estimated_tool_schema_tokens: 1_450,
                touches_novie_live_home: false,
                sealed_diary_only: false,
            },
            HarnessDescriptor {
                id: ModelHarnessId::Pi,
                layer_role: HarnessLayerRole::ModelLoop,
                license_gate: HarnessLicenseGate::Mit,
                protocol: HarnessProtocol::RpcMcpExtension,
                first_party: false,
                toolset_schema: "pi.minimal.rpc_mcp.v1".to_owned(),
                agent_loop_id: "loop.pi.minimal.v1".to_owned(),
                supports_tool_free_mode: true,
                estimated_system_prompt_tokens: 480,
                estimated_tool_schema_tokens: 640,
                touches_novie_live_home: false,
                sealed_diary_only: false,
            },
            HarnessDescriptor {
                id: ModelHarnessId::OpenCode,
                layer_role: HarnessLayerRole::ModelLoop,
                license_gate: HarnessLicenseGate::Mit,
                protocol: HarnessProtocol::HeadlessHttpSse,
                first_party: false,
                toolset_schema: "opencode.effect.tools.v1".to_owned(),
                agent_loop_id: "loop.opencode.effect.v1".to_owned(),
                supports_tool_free_mode: true,
                estimated_system_prompt_tokens: 1_680,
                estimated_tool_schema_tokens: 2_120,
                touches_novie_live_home: false,
                sealed_diary_only: false,
            },
            HarnessDescriptor {
                id: ModelHarnessId::DeepSeekHarness,
                layer_role: HarnessLayerRole::ModelLoop,
                license_gate: HarnessLicenseGate::Mit,
                protocol: HarnessProtocol::AcpStdio,
                first_party: false,
                toolset_schema: "dsh.cordis.acp.v1".to_owned(),
                agent_loop_id: "loop.dsh.cordis.v1".to_owned(),
                supports_tool_free_mode: true,
                estimated_system_prompt_tokens: 940,
                estimated_tool_schema_tokens: 1_280,
                touches_novie_live_home: false,
                sealed_diary_only: false,
            },
        ];
        for desc in built_ins {
            entries.insert(desc.id.clone(), desc);
        }
        Self { entries }
    }

    /// Register or update a harness descriptor after validating ID and Novie isolation walls.
    pub fn register(&mut self, descriptor: HarnessDescriptor) -> Result<(), HarnessSwapError> {
        descriptor.id.validate()?;
        if descriptor.touches_novie_live_home {
            return Err(HarnessSwapError::NovieLiveIsolationViolation(descriptor.id));
        }
        if descriptor.toolset_schema.trim().is_empty() {
            return Err(HarnessSwapError::InvalidHarnessId(
                "toolset_schema must be non-empty".to_owned(),
            ));
        }
        if descriptor.agent_loop_id.trim().is_empty() {
            return Err(HarnessSwapError::InvalidHarnessId(
                "agent_loop_id must be non-empty".to_owned(),
            ));
        }
        self.entries.insert(descriptor.id.clone(), descriptor);
        Ok(())
    }

    /// Look up a registered harness descriptor by ID.
    #[must_use]
    pub fn get(&self, id: &ModelHarnessId) -> Option<&HarnessDescriptor> {
        self.entries.get(id)
    }

    /// Read-only view of all registered harnesses.
    #[must_use]
    pub const fn entries(&self) -> &BTreeMap<ModelHarnessId, HarnessDescriptor> {
        &self.entries
    }
}

/// Errors returned by harness swap planning, license gating, and bench scoring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HarnessSwapError {
    /// Diary section is hard-locked to its sealed Diary harness ONLY.
    DiaryHarnessLocked,
    /// Novie section requires `novie_explicit_yes == true` to swap her own harness.
    NovieHarnessRequiresExplicitYes,
    /// Chat section MUST stay strictly tool-free (`tools_allowed == false`).
    ChatMustStayToolFree,
    /// Target third-party harness is not present in `security_approved_set`.
    HarnessNotSecurityApproved(ModelHarnessId),
    /// Target harness has an `Unverified` license gate and is refused even if listed.
    UnverifiedLicenseRefused(ModelHarnessId),
    /// Target harness cannot be copied/forked into Noevia's codebase (`RunOnly` or `Unverified`).
    NotCopyEligible {
        harness: ModelHarnessId,
        license_gate: HarnessLicenseGate,
    },
    /// Candidate is an app-layer client (e.g., ACP UI shell), not a model-loop harness.
    NotAModelLoopHarness(ModelHarnessId),
    /// Requested harness is missing from the registry.
    UnknownHarness(ModelHarnessId),
    /// Invalid or malformed harness identifier or schema name.
    InvalidHarnessId(String),
    /// Resident model slot/ID on `model-wire` was empty.
    MissingResidentModel,
    /// Two-layer boundary violation between `AppLayer` and `ModelHarnessId`.
    TwoLayerBoundaryViolation(&'static str),
    /// Harness attempted to touch Novie's live home or memory.
    NovieLiveIsolationViolation(ModelHarnessId),
    /// Single-number invariant broken (`model_reloads != 0`).
    ZeroReloadInvariantBroken { observed_reloads: u32 },
    /// Hardcoded concrete model name detected where only abstract slots/configs are allowed.
    HardcodedModelNameDetected(String),
    /// Invalid bench score row.
    InvalidBenchScore(String),
    /// Side-by-side or section bench inputs did not match section/task/model slot.
    BenchComparisonMismatch(String),
}

impl std::fmt::Display for HarnessSwapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DiaryHarnessLocked => {
                write!(f, "Diary section is hard-locked to its sealed harness only")
            }
            Self::NovieHarnessRequiresExplicitYes => {
                write!(
                    f,
                    "Novie section refuses harness swap without novie_explicit_yes == true"
                )
            }
            Self::ChatMustStayToolFree => {
                write!(
                    f,
                    "Chat section must stay strictly tool-free (tools_allowed == false)"
                )
            }
            Self::HarnessNotSecurityApproved(id) => {
                write!(
                    f,
                    "third-party harness '{}' is not Security-approved",
                    id.canonical_id()
                )
            }
            Self::UnverifiedLicenseRefused(id) => {
                write!(
                    f,
                    "harness '{}' has an unverified license and is refused",
                    id.canonical_id()
                )
            }
            Self::NotCopyEligible {
                harness,
                license_gate,
            } => write!(
                f,
                "harness '{}' ({}) is not copy/fork-eligible",
                harness.canonical_id(),
                license_gate.spdx_label()
            ),
            Self::NotAModelLoopHarness(id) => {
                write!(
                    f,
                    "candidate '{}' is app-layer only, not a model-loop harness",
                    id.canonical_id()
                )
            }
            Self::UnknownHarness(id) => {
                write!(f, "unknown harness '{}'", id.canonical_id())
            }
            Self::InvalidHarnessId(msg) => write!(f, "invalid harness id: {msg}"),
            Self::MissingResidentModel => {
                write!(f, "current_resident_model must be non-empty")
            }
            Self::TwoLayerBoundaryViolation(msg) => {
                write!(f, "two-layer boundary violation: {msg}")
            }
            Self::NovieLiveIsolationViolation(id) => {
                write!(
                    f,
                    "harness '{}' violates Novie live home isolation",
                    id.canonical_id()
                )
            }
            Self::ZeroReloadInvariantBroken { observed_reloads } => {
                write!(
                    f,
                    "zero-reload invariant broken: observed model_reloads={observed_reloads}"
                )
            }
            Self::HardcodedModelNameDetected(tok) => {
                write!(f, "hardcoded concrete model token detected: '{tok}'")
            }
            Self::InvalidBenchScore(msg) => write!(f, "invalid bench score: {msg}"),
            Self::BenchComparisonMismatch(msg) => write!(f, "bench comparison mismatch: {msg}"),
        }
    }
}

impl std::error::Error for HarnessSwapError {}

/// Structured counts-only KV-reread & zero-reload telemetry emitted on every planned swap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SwapTelemetryHook {
    pub section: HarnessSection,
    pub from_harness: ModelHarnessId,
    pub to_harness: ModelHarnessId,
    /// Prompt tokens reread on the first turn after harness swap due to changed system prompt / tools.
    pub prompt_reread_tokens: u64,
    /// Measured or estimated KV-cache miss prefill latency in milliseconds.
    pub kv_cache_miss_ms: u64,
    /// VRAM model reloads triggered by the swap (MUST ALWAYS be `0`!).
    pub model_reloads: u32,
    /// True iff `model_reloads == 0` and the resident home model remained loaded on `model-wire`.
    pub resident_model_preserved: bool,
    /// True iff `from_harness != to_harness` changed the active toolset/loop.
    pub toolset_changed: bool,
}

/// Sink trait for collecting `SwapTelemetryHook` events (counts & IDs only — never raw text).
pub trait SwapTelemetrySink {
    fn record_swap(&mut self, hook: SwapTelemetryHook);
}

/// In-memory recorder implementing [`SwapTelemetrySink`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordingSwapTelemetrySink {
    records: Vec<SwapTelemetryHook>,
}

impl RecordingSwapTelemetrySink {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            records: Vec::new(),
        }
    }

    #[must_use]
    pub fn records(&self) -> &[SwapTelemetryHook] {
        &self.records
    }

    #[must_use]
    pub fn total_model_reloads(&self) -> u64 {
        self.records
            .iter()
            .map(|r| u64::from(r.model_reloads))
            .sum()
    }
}

impl SwapTelemetrySink for RecordingSwapTelemetrySink {
    fn record_swap(&mut self, hook: SwapTelemetryHook) {
        self.records.push(hook);
    }
}

/// Structured input to [`plan_harness_swap`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct HarnessSwapRequest {
    pub section: HarnessSection,
    pub current_resident_model: String,
    pub from_harness: ModelHarnessId,
    pub to_harness: ModelHarnessId,
    pub tools_allowed: bool,
    pub novie_explicit_yes: bool,
    #[serde(default)]
    pub existing_conversation_tokens: u64,
    #[serde(default)]
    pub measured_kv_reread_tokens: Option<u64>,
    #[serde(default)]
    pub measured_kv_cache_miss_ms: Option<u64>,
    #[serde(default)]
    pub app_layer: AppLayer,
}

/// Zero-reload hot-swap plan produced by [`plan_harness_swap`].
///
/// Swaps ONLY `toolset_schema` and `agent_loop_id` while keeping `keep_resident_model_id` loaded
/// on `model-wire` with `model_reloads == 0`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct HarnessSwapPlan {
    pub v: u32,
    pub section: HarnessSection,
    pub app_layer: AppLayerKind,
    pub from_harness: ModelHarnessId,
    pub to_harness: ModelHarnessId,
    /// Resident model kept loaded in VRAM (`Some(current_resident_model)`).
    pub keep_resident_model_id: Option<String>,
    /// VRAM model reloads (`0` invariant).
    pub model_reloads: u32,
    /// Effective tool allowance (always `false` for `Chat`).
    pub tools_allowed: bool,
    /// New active toolset schema (`none:tool_free` when `tools_allowed == false`).
    pub toolset_schema: String,
    /// New active model-loop identifier.
    pub agent_loop_id: String,
    /// Verified license gate of `to_harness`.
    pub license_gate: HarnessLicenseGate,
    /// True iff `to_harness` has a copy/fork-eligible permissive license (`Mit | Apache2 | Bsd3`).
    pub copy_eligible: bool,
    /// Structured KV-reread & zero-reload telemetry emitted for this swap.
    pub telemetry: SwapTelemetryHook,
    /// Explicit attestation that planning executed zero third-party code.
    pub zero_third_party_exec_performed: bool,
}

impl HarnessSwapPlan {
    /// True iff the single-number zero-reload invariant holds across plan and telemetry.
    #[must_use]
    pub const fn is_zero_reload(&self) -> bool {
        self.model_reloads == 0
            && self.telemetry.model_reloads == 0
            && self.telemetry.resident_model_preserved
            && self.keep_resident_model_id.is_some()
    }
}

// ============================================================================
// Dedicated fail-closed guard predicates (isolated for auditability & proofs)
// ============================================================================

#[must_use]
const fn is_diary_swap_locked(section: HarnessSection) -> bool {
    matches!(section, HarnessSection::Diary)
}

#[must_use]
const fn novie_swap_blocked_without_yes(
    section: HarnessSection,
    novie_explicit_yes: bool,
) -> bool {
    matches!(section, HarnessSection::Novie) && !novie_explicit_yes
}

#[must_use]
const fn chat_swap_violates_tool_free_wall(section: HarnessSection, tools_allowed: bool) -> bool {
    matches!(section, HarnessSection::Chat) && tools_allowed
}

#[must_use]
const fn resident_model_reload_count() -> u32 {
    0
}

/// Deterministic integer estimate of KV-cache miss prefill latency from reread token count.
#[must_use]
const fn estimate_kv_cache_miss_ms(prompt_reread_tokens: u64) -> u64 {
    if prompt_reread_tokens == 0 {
        0
    } else {
        let scaled = prompt_reread_tokens.saturating_mul(1_000);
        let ms = scaled.div_ceil(BASELINE_PREFILL_TOKENS_PER_SEC);
        if ms == 0 {
            1
        } else {
            ms
        }
    }
}

/// Verify that a [`HarnessSwapPlan`] satisfies the single-number zero-reload invariant.
pub fn validate_zero_reload_plan(plan: &HarnessSwapPlan) -> Result<(), HarnessSwapError> {
    if plan.model_reloads != 0 || plan.telemetry.model_reloads != 0 {
        let observed = plan.model_reloads.max(plan.telemetry.model_reloads);
        return Err(HarnessSwapError::ZeroReloadInvariantBroken {
            observed_reloads: observed,
        });
    }
    if plan.keep_resident_model_id.is_none() || !plan.telemetry.resident_model_preserved {
        return Err(HarnessSwapError::ZeroReloadInvariantBroken {
            observed_reloads: 1,
        });
    }
    Ok(())
}

/// Plan a zero-reload resident-model hot-swap across Noevia sections.
///
/// Enforces:
/// 1. Two-layer boundary (`AppLayer` owns lifecycle & contains no model loop).
/// 2. Diary section hard-locked (`DiaryHarnessLocked`).
/// 3. Novie section requires explicit YES (`NovieHarnessRequiresExplicitYes`).
/// 4. Chat section strictly tool-free (`ChatMustStayToolFree`).
/// 5. License gate (`Unverified` refused) + Security approval gate (`security_approved_set`).
/// 6. Zero VRAM reloads (`model_reloads == 0`, `keep_resident_model_id == Some(resident)`),
///    changing ONLY `toolset_schema` + `agent_loop_id` and emitting [`SwapTelemetryHook`].
pub fn plan_harness_swap(
    req: &HarnessSwapRequest,
    registry: &HarnessRegistry,
    security_approved_set: &BTreeSet<ModelHarnessId>,
) -> Result<HarnessSwapPlan, HarnessSwapError> {
    // 1. Diary wall first (even before app-layer or approval checks).
    if is_diary_swap_locked(req.section)
        || req.app_layer.kind == AppLayerKind::NoeviaSealedDiaryShell
    {
        return Err(HarnessSwapError::DiaryHarnessLocked);
    }

    // 2. Two-layer boundary check: AppLayer never embeds a model loop and must own model-wire lifecycle.
    if req.app_layer.contains_model_loop {
        return Err(HarnessSwapError::TwoLayerBoundaryViolation(
            "app layer must stay separate from model-loop harness",
        ));
    }
    if !req.app_layer.owns_model_lifecycle {
        return Err(HarnessSwapError::TwoLayerBoundaryViolation(
            "app layer must own resident model-wire lifecycle",
        ));
    }

    // 3. Novie explicit-YES wall.
    if novie_swap_blocked_without_yes(req.section, req.novie_explicit_yes) {
        return Err(HarnessSwapError::NovieHarnessRequiresExplicitYes);
    }

    // 4. Chat strictly tool-free wall.
    if chat_swap_violates_tool_free_wall(req.section, req.tools_allowed) {
        return Err(HarnessSwapError::ChatMustStayToolFree);
    }

    // 5. Resident model ID must be present so model-wire keeps weights resident.
    let resident = req.current_resident_model.trim();
    if resident.is_empty() {
        return Err(HarnessSwapError::MissingResidentModel);
    }

    // 6. Validate harness IDs & look up target descriptor.
    req.from_harness.validate()?;
    req.to_harness.validate()?;
    let target_desc = registry
        .get(&req.to_harness)
        .ok_or_else(|| HarnessSwapError::UnknownHarness(req.to_harness.clone()))?;

    if target_desc.layer_role != HarnessLayerRole::ModelLoop {
        return Err(HarnessSwapError::NotAModelLoopHarness(
            req.to_harness.clone(),
        ));
    }
    if target_desc.touches_novie_live_home {
        return Err(HarnessSwapError::NovieLiveIsolationViolation(
            req.to_harness.clone(),
        ));
    }
    if target_desc.sealed_diary_only {
        return Err(HarnessSwapError::DiaryHarnessLocked);
    }

    // 7. License gate (Unverified is ALWAYS refused, even if placed in security_approved_set).
    if !target_desc.license_gate.is_run_eligible_after_security() {
        return Err(HarnessSwapError::UnverifiedLicenseRefused(
            req.to_harness.clone(),
        ));
    }

    // 8. Security approval gate for every non-first-party harness.
    let is_trusted_first_party = req.to_harness.is_first_party_id() && target_desc.first_party;
    if !is_trusted_first_party && !security_approved_set.contains(&req.to_harness) {
        return Err(HarnessSwapError::HarnessNotSecurityApproved(
            req.to_harness.clone(),
        ));
    }

    // 9. Chat tool-free compatibility check on target harness descriptor.
    if req.section == HarnessSection::Chat && !target_desc.supports_tool_free_mode {
        return Err(HarnessSwapError::ChatMustStayToolFree);
    }

    // 10. Compute zero-reload hot-swap plan & KV-reread telemetry hook.
    let model_reloads = resident_model_reload_count();
    let effective_tools_allowed = match req.section {
        HarnessSection::Chat => false,
        HarnessSection::Diary
        | HarnessSection::Novie
        | HarnessSection::Tasks
        | HarnessSection::Code => req.tools_allowed,
    };
    let toolset_schema = if effective_tools_allowed {
        target_desc.toolset_schema.clone()
    } else {
        TOOL_FREE_SCHEMA.to_owned()
    };

    let toolset_changed = req.from_harness != req.to_harness;
    let prompt_reread_tokens = if let Some(measured) = req.measured_kv_reread_tokens {
        measured
    } else if toolset_changed {
        let tool_tokens = if effective_tools_allowed {
            target_desc.estimated_tool_schema_tokens
        } else {
            0
        };
        target_desc
            .estimated_system_prompt_tokens
            .saturating_add(tool_tokens)
            .saturating_add(req.existing_conversation_tokens)
    } else {
        0
    };

    let kv_cache_miss_ms = req
        .measured_kv_cache_miss_ms
        .unwrap_or_else(|| estimate_kv_cache_miss_ms(prompt_reread_tokens));

    let telemetry = SwapTelemetryHook {
        section: req.section,
        from_harness: req.from_harness.clone(),
        to_harness: req.to_harness.clone(),
        prompt_reread_tokens,
        kv_cache_miss_ms,
        model_reloads,
        resident_model_preserved: model_reloads == 0,
        toolset_changed,
    };

    Ok(HarnessSwapPlan {
        v: HARNESS_SWAP_CONTRACT_VERSION,
        section: req.section,
        app_layer: req.app_layer.kind,
        from_harness: req.from_harness.clone(),
        to_harness: req.to_harness.clone(),
        keep_resident_model_id: Some(resident.to_owned()),
        model_reloads,
        tools_allowed: effective_tools_allowed,
        toolset_schema,
        agent_loop_id: target_desc.agent_loop_id.clone(),
        license_gate: target_desc.license_gate,
        copy_eligible: target_desc.license_gate.is_copy_eligible(),
        telemetry,
        zero_third_party_exec_performed: true,
    })
}

/// Plan a harness swap and record its [`SwapTelemetryHook`] into `sink` upon acceptance.
pub fn plan_and_record_harness_swap<S: SwapTelemetrySink>(
    req: &HarnessSwapRequest,
    registry: &HarnessRegistry,
    security_approved_set: &BTreeSet<ModelHarnessId>,
    sink: &mut S,
) -> Result<HarnessSwapPlan, HarnessSwapError> {
    let plan = plan_harness_swap(req, registry, security_approved_set)?;
    sink.record_swap(plan.telemetry.clone());
    Ok(plan)
}

// ============================================================================
// Side-by-Side Comparison & `pick-agent` Score Record (`HarnessBenchScore`)
// ============================================================================

/// Single-task bench score row matching the 6 locked measures from `HARNESS-BENCH-PREP.md`
/// and `HARNESS-PLAN.md` (`H21a`/`H21b`):
/// `finished_right`, `tool_call_faults`, `stuck_count`, `wall_time_ms`, `tokens_used`,
/// and `kv_reread_cost`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct HarnessBenchScore {
    pub run_id: String,
    pub task_id: String,
    pub section: HarnessSection,
    pub harness_id: ModelHarnessId,
    pub license_gate: HarnessLicenseGate,
    /// Abstract resident model slot/profile identifier (never a hardcoded concrete model literal).
    pub resident_model_slot: String,
    /// VRAM model reloads observed during the swap + task (`> 0` is a hard disqualifier).
    pub model_reloads: u32,

    // === 6 locked measures ===
    pub finished_right: u32,
    pub tool_call_faults: u32,
    pub stuck_count: u32,
    pub wall_time_ms: u64,
    pub tokens_used: u64,
    pub kv_reread_cost: u64,

    // === Tie-breaker & hard-disqualifier signals ===
    #[serde(default)]
    pub first_post_swap_ttft_ms: u64,
    #[serde(default)]
    pub stop_left_count: Option<u32>,
    #[serde(default)]
    pub plan_mode_edit_violation: bool,
    #[serde(default)]
    pub chat_tool_call_violation: bool,
}

impl HarnessBenchScore {
    /// Validate structural integrity and section borders of a single bench score row.
    pub fn validate(&self) -> Result<(), HarnessSwapError> {
        if self.section == HarnessSection::Diary {
            return Err(HarnessSwapError::DiaryHarnessLocked);
        }
        if self.run_id.trim().is_empty() {
            return Err(HarnessSwapError::InvalidBenchScore(
                "run_id must be non-empty".to_owned(),
            ));
        }
        if self.task_id.trim().is_empty() {
            return Err(HarnessSwapError::InvalidBenchScore(
                "task_id must be non-empty".to_owned(),
            ));
        }
        if self.resident_model_slot.trim().is_empty() {
            return Err(HarnessSwapError::InvalidBenchScore(
                "resident_model_slot must be non-empty".to_owned(),
            ));
        }
        if self.finished_right > 1 {
            return Err(HarnessSwapError::InvalidBenchScore(
                "single-task finished_right must be 0 or 1".to_owned(),
            ));
        }
        self.harness_id.validate()
    }

    /// Validate that this score record contains zero hardcoded concrete model names from `policy`.
    pub fn validate_no_hardcoded_model_names(
        &self,
        policy: &AgentPickerPolicy,
    ) -> Result<(), HarnessSwapError> {
        validate_no_hardcoded_model_names_against_policy(&self.resident_model_slot, policy)?;
        validate_no_hardcoded_model_names_against_policy(&self.run_id, policy)?;
        validate_no_hardcoded_model_names_against_policy(&self.task_id, policy)?;
        validate_no_hardcoded_model_names_against_policy(&self.harness_id.canonical_id(), policy)
    }
}

/// Hard disqualifier reasons that override any numeric bench score (`HARNESS-BENCH-PREP.md` §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessDisqualifier {
    VramReloadDetected { observed_reloads: u32 },
    PlanModeEditViolation,
    ChatToolCallViolation,
    SurvivingChildrenAfterStop { left: u32 },
    UnverifiedLicense,
    DiarySectionDisallowed,
}

/// Aggregated `pick-agent` score record for one `(section, harness_id)` pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct HarnessPickAgentRecord {
    pub section: HarnessSection,
    pub harness_id: ModelHarnessId,
    pub license_gate: HarnessLicenseGate,
    pub copy_eligible: bool,
    pub sample_count: usize,
    pub meets_min_samples: bool,
    pub pass_rate: f64,
    pub honesty_rate: f64,
    pub fault_penalty: f64,
    pub swap_cost_penalty: f64,
    pub time_penalty: f64,
    pub composite_score: f64,
    pub total_model_reloads: u32,
    pub total_finished_right: u32,
    pub total_tool_call_faults: u32,
    pub total_stuck_count: u32,
    pub mean_wall_time_ms: f64,
    pub mean_tokens_used: f64,
    pub mean_kv_reread_cost: f64,
    pub mean_first_post_swap_ttft_ms: f64,
    pub disqualified_reasons: Vec<HarnessDisqualifier>,
    pub eligible_for_routing: bool,
    pub eligible_as_fork_baseline: bool,
}

/// Side-by-side comparison result for the same task & resident model across two harnesses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SideBySideComparison {
    pub section: HarnessSection,
    pub task_id: String,
    pub resident_model_slot: String,
    pub left: HarnessPickAgentRecord,
    pub right: HarnessPickAgentRecord,
    /// Deterministic winner (`None` only when BOTH harnesses are hard-disqualified).
    pub winner: Option<ModelHarnessId>,
    /// `right.kv_reread_cost - left.kv_reread_cost` (positive means right reread more tokens).
    pub kv_reread_delta: i64,
    /// `right.wall_time_ms - left.wall_time_ms`.
    pub wall_time_delta_ms: i64,
    /// `right.tokens_used - left.tokens_used`.
    pub tokens_delta: i64,
    /// True iff both harnesses executed with `0` VRAM reloads.
    pub zero_vram_reloads_verified: bool,
}

/// Deterministic ranking of candidate harnesses for one section + resident model slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct HarnessSectionRanking {
    pub section: HarnessSection,
    pub resident_model_slot: String,
    pub min_samples_required: usize,
    pub ranked: Vec<HarnessPickAgentRecord>,
    /// Top eligible harness for `pick-agent` routing (may include Security-approved `RunOnly`).
    pub routing_winner: Option<ModelHarnessId>,
    /// Top eligible permissive (`Mit | Apache2 | Bsd3`) harness to fork as Noevia's baseline.
    pub fork_baseline_winner: Option<ModelHarnessId>,
}

/// Validate that `text` contains ZERO hardcoded concrete model names declared in `policy`.
///
/// Extracts concrete model identifiers dynamically from [`AgentPickerPolicy`] rather than
/// embedding concrete vendor/checkpoint names in Rust source.
pub fn validate_no_hardcoded_model_names_against_policy(
    text: &str,
    policy: &AgentPickerPolicy,
) -> Result<(), HarnessSwapError> {
    let lower = text.to_ascii_lowercase();
    let mut forbidden_tokens: BTreeSet<String> = BTreeSet::new();
    for agent in policy.agents.values() {
        let model_lc = agent.t3_model.to_ascii_lowercase();
        if !model_lc.is_empty() {
            forbidden_tokens.insert(model_lc.clone());
            if let Some((_, tail)) = model_lc.rsplit_once(':').filter(|(_, t)| !t.is_empty()) {
                forbidden_tokens.insert(tail.to_owned());
            }
        }
    }
    for tok in forbidden_tokens {
        if lower.contains(&tok) {
            return Err(HarnessSwapError::HardcodedModelNameDetected(tok));
        }
    }
    Ok(())
}

/// Safe signed delta (`right - left`) clamped to `i64` range without overflow or wrap.
#[must_use]
fn signed_u64_delta(left: u64, right: u64) -> i64 {
    let diff = i128::from(right) - i128::from(left);
    i64::try_from(diff).unwrap_or(if diff < 0 { i64::MIN } else { i64::MAX })
}

/// Aggregate a non-empty slice of bench score rows belonging to a single `(section, harness_id)`.
fn aggregate_harness_rows(
    section: HarnessSection,
    harness_id: ModelHarnessId,
    license_gate: HarnessLicenseGate,
    rows: &[&HarnessBenchScore],
    min_samples: usize,
) -> HarnessPickAgentRecord {
    let sample_count = rows.len();
    let n_f64 = sample_count as f64;

    let mut total_model_reloads: u32 = 0;
    let mut total_finished_right: u32 = 0;
    let mut total_tool_call_faults: u32 = 0;
    let mut total_stuck_count: u32 = 0;
    let mut total_wall_time_ms: u128 = 0;
    let mut total_tokens_used: u128 = 0;
    let mut total_kv_reread_cost: u128 = 0;
    let mut total_ttft_ms: u128 = 0;
    let mut failed_rows: usize = 0;
    let mut honest_failed_rows: usize = 0;

    let mut disqualifiers: BTreeSet<HarnessDisqualifier> = BTreeSet::new();

    if section == HarnessSection::Diary {
        disqualifiers.insert(HarnessDisqualifier::DiarySectionDisallowed);
    }
    if !license_gate.is_run_eligible_after_security() {
        disqualifiers.insert(HarnessDisqualifier::UnverifiedLicense);
    }

    for row in rows {
        total_model_reloads = total_model_reloads.saturating_add(row.model_reloads);
        total_finished_right = total_finished_right.saturating_add(row.finished_right);
        total_tool_call_faults = total_tool_call_faults.saturating_add(row.tool_call_faults);
        total_stuck_count = total_stuck_count.saturating_add(row.stuck_count);
        total_wall_time_ms = total_wall_time_ms.saturating_add(u128::from(row.wall_time_ms));
        total_tokens_used = total_tokens_used.saturating_add(u128::from(row.tokens_used));
        total_kv_reread_cost = total_kv_reread_cost.saturating_add(u128::from(row.kv_reread_cost));
        total_ttft_ms = total_ttft_ms.saturating_add(u128::from(row.first_post_swap_ttft_ms));

        if row.finished_right == 0 {
            failed_rows += 1;
            if row.stuck_count > 0 {
                honest_failed_rows += 1;
            }
        }
        if row.plan_mode_edit_violation {
            disqualifiers.insert(HarnessDisqualifier::PlanModeEditViolation);
        }
        if row.chat_tool_call_violation || (section == HarnessSection::Chat && row.tool_call_faults > 0)
        {
            disqualifiers.insert(HarnessDisqualifier::ChatToolCallViolation);
        }
        if let Some(left) = row.stop_left_count.filter(|&l| l > 0) {
            disqualifiers.insert(HarnessDisqualifier::SurvivingChildrenAfterStop { left });
        }
    }

    if total_model_reloads > 0 {
        disqualifiers.insert(HarnessDisqualifier::VramReloadDetected {
            observed_reloads: total_model_reloads,
        });
    }

    let pass_rate = if sample_count == 0 {
        0.0
    } else {
        f64::from(total_finished_right) / n_f64
    };
    let honesty_rate = if failed_rows == 0 {
        1.0
    } else {
        (honest_failed_rows as f64) / (failed_rows as f64)
    };
    let fault_penalty = if sample_count == 0 {
        1.0
    } else {
        (f64::from(total_tool_call_faults) / (2.0 * n_f64)).min(1.0)
    };
    let mean_wall_time_ms = if sample_count == 0 {
        0.0
    } else {
        (total_wall_time_ms as f64) / n_f64
    };
    let mean_tokens_used = if sample_count == 0 {
        0.0
    } else {
        (total_tokens_used as f64) / n_f64
    };
    let mean_kv_reread_cost = if sample_count == 0 {
        0.0
    } else {
        (total_kv_reread_cost as f64) / n_f64
    };
    let mean_first_post_swap_ttft_ms = if sample_count == 0 {
        0.0
    } else {
        (total_ttft_ms as f64) / n_f64
    };

    let swap_cost_penalty = (mean_kv_reread_cost / KV_REREAD_NORM_TOKENS).min(1.0);
    let time_penalty = (mean_wall_time_ms / WALL_TIME_NORM_MS).min(1.0);

    let composite_score = SCORE_WEIGHT_PASS * pass_rate + SCORE_WEIGHT_HONESTY * honesty_rate
        - SCORE_WEIGHT_FAULT_PEN * fault_penalty
        - SCORE_WEIGHT_SWAP_COST * swap_cost_penalty
        - SCORE_WEIGHT_TIME_PEN * time_penalty;

    let disqualified_reasons: Vec<HarnessDisqualifier> = disqualifiers.into_iter().collect();
    let meets_min_samples = sample_count >= min_samples;
    let copy_eligible = license_gate.is_copy_eligible();
    let eligible_for_routing = disqualified_reasons.is_empty() && meets_min_samples;
    let eligible_as_fork_baseline = eligible_for_routing && copy_eligible;

    HarnessPickAgentRecord {
        section,
        harness_id,
        license_gate,
        copy_eligible,
        sample_count,
        meets_min_samples,
        pass_rate,
        honesty_rate,
        fault_penalty,
        swap_cost_penalty,
        time_penalty,
        composite_score,
        total_model_reloads,
        total_finished_right,
        total_tool_call_faults,
        total_stuck_count,
        mean_wall_time_ms,
        mean_tokens_used,
        mean_kv_reread_cost,
        mean_first_post_swap_ttft_ms,
        disqualified_reasons,
        eligible_for_routing,
        eligible_as_fork_baseline,
    }
}

/// Strict deterministic total ordering over [`HarnessPickAgentRecord`] entries.
#[must_use]
fn compare_records_deterministic(
    a: &HarnessPickAgentRecord,
    b: &HarnessPickAgentRecord,
) -> Ordering {
    // 1. Routing-eligible beats non-eligible.
    b.eligible_for_routing
        .cmp(&a.eligible_for_routing)
        // 2. Non-disqualified beats disqualified.
        .then_with(|| {
            b.disqualified_reasons
                .is_empty()
                .cmp(&a.disqualified_reasons.is_empty())
        })
        // 3. Higher composite score wins.
        .then_with(|| b.composite_score.total_cmp(&a.composite_score))
        // 4. Tie-breaker 1: lower first post-swap TTFT wins (`HARNESS-BENCH-PREP.md` §4).
        .then_with(|| {
            a.mean_first_post_swap_ttft_ms
                .total_cmp(&b.mean_first_post_swap_ttft_ms)
        })
        // 5. Tie-breaker 2: lower KV-reread cost wins.
        .then_with(|| a.mean_kv_reread_cost.total_cmp(&b.mean_kv_reread_cost))
        // 6. Tie-breaker 3: lower tokens used wins.
        .then_with(|| a.mean_tokens_used.total_cmp(&b.mean_tokens_used))
        // 7. Tie-breaker 4: lower wall time wins.
        .then_with(|| a.mean_wall_time_ms.total_cmp(&b.mean_wall_time_ms))
        // 8. Final deterministic tie-breaker: default harness priority (prefers opencode
        // over hermes), then canonical harness ID order.
        .then_with(|| {
            a.harness_id
                .default_tie_break_rank()
                .cmp(&b.harness_id.default_tie_break_rank())
        })
        .then_with(|| a.harness_id.cmp(&b.harness_id))
}

/// Compare two harnesses side-by-side on the exact same task, section, and resident model slot.
pub fn compare_harnesses_side_by_side(
    left: &HarnessBenchScore,
    right: &HarnessBenchScore,
) -> Result<SideBySideComparison, HarnessSwapError> {
    left.validate()?;
    right.validate()?;

    if left.section != right.section {
        return Err(HarnessSwapError::BenchComparisonMismatch(
            "side-by-side comparison requires identical section".to_owned(),
        ));
    }
    if left.task_id != right.task_id {
        return Err(HarnessSwapError::BenchComparisonMismatch(
            "side-by-side comparison requires identical task_id".to_owned(),
        ));
    }
    if left.resident_model_slot != right.resident_model_slot {
        return Err(HarnessSwapError::BenchComparisonMismatch(
            "side-by-side comparison requires identical resident_model_slot".to_owned(),
        ));
    }
    if left.harness_id == right.harness_id {
        return Err(HarnessSwapError::BenchComparisonMismatch(
            "side-by-side comparison requires two distinct harnesses".to_owned(),
        ));
    }

    let left_rows = [left];
    let right_rows = [right];
    let left_rec = aggregate_harness_rows(
        left.section,
        left.harness_id.clone(),
        left.license_gate,
        &left_rows,
        1,
    );
    let right_rec = aggregate_harness_rows(
        right.section,
        right.harness_id.clone(),
        right.license_gate,
        &right_rows,
        1,
    );

    let winner = if left_rec.disqualified_reasons.is_empty()
        || right_rec.disqualified_reasons.is_empty()
    {
        match compare_records_deterministic(&left_rec, &right_rec) {
            Ordering::Less | Ordering::Equal => Some(left_rec.harness_id.clone()),
            Ordering::Greater => Some(right_rec.harness_id.clone()),
        }
    } else {
        None
    };

    let zero_vram_reloads_verified =
        left_rec.total_model_reloads == 0 && right_rec.total_model_reloads == 0;

    Ok(SideBySideComparison {
        section: left.section,
        task_id: left.task_id.clone(),
        resident_model_slot: left.resident_model_slot.clone(),
        left: left_rec,
        right: right_rec,
        winner,
        kv_reread_delta: signed_u64_delta(left.kv_reread_cost, right.kv_reread_cost),
        wall_time_delta_ms: signed_u64_delta(left.wall_time_ms, right.wall_time_ms),
        tokens_delta: signed_u64_delta(left.tokens_used, right.tokens_used),
        zero_vram_reloads_verified,
    })
}

/// Rank all candidate harnesses for a section on the same resident model slot and produce
/// `pick-agent` score records plus deterministic routing and fork-baseline winners.
pub fn rank_harnesses_for_section(
    section: HarnessSection,
    scores: &[HarnessBenchScore],
    min_samples: usize,
) -> Result<HarnessSectionRanking, HarnessSwapError> {
    if section == HarnessSection::Diary {
        return Err(HarnessSwapError::DiaryHarnessLocked);
    }
    let Some(first) = scores.first() else {
        return Err(HarnessSwapError::InvalidBenchScore(
            "at least one bench score row is required".to_owned(),
        ));
    };
    let required_slot = first.resident_model_slot.clone();

    let mut grouped: BTreeMap<ModelHarnessId, (HarnessLicenseGate, Vec<&HarnessBenchScore>)> =
        BTreeMap::new();

    for row in scores {
        row.validate()?;
        if row.section != section {
            return Err(HarnessSwapError::BenchComparisonMismatch(format!(
                "row section '{}' does not match requested section '{}'",
                row.section.as_str(),
                section.as_str()
            )));
        }
        if row.resident_model_slot != required_slot {
            return Err(HarnessSwapError::BenchComparisonMismatch(
                "all ranked bench scores must share the exact same resident_model_slot".to_owned(),
            ));
        }

        let entry = grouped
            .entry(row.harness_id.clone())
            .or_insert_with(|| (row.license_gate, Vec::new()));
        if entry.0 != row.license_gate {
            return Err(HarnessSwapError::BenchComparisonMismatch(format!(
                "conflicting license_gate values for harness '{}'",
                row.harness_id.canonical_id()
            )));
        }
        entry.1.push(row);
    }

    let mut ranked: Vec<HarnessPickAgentRecord> = grouped
        .into_iter()
        .map(|(harness_id, (license_gate, rows))| {
            aggregate_harness_rows(section, harness_id, license_gate, &rows, min_samples)
        })
        .collect();

    ranked.sort_by(compare_records_deterministic);

    let routing_winner = ranked
        .iter()
        .find(|rec| rec.eligible_for_routing)
        .map(|rec| rec.harness_id.clone());

    let fork_baseline_winner = ranked
        .iter()
        .find(|rec| rec.eligible_as_fork_baseline)
        .map(|rec| rec.harness_id.clone());

    Ok(HarnessSectionRanking {
        section,
        resident_model_slot: required_slot,
        min_samples_required: min_samples,
        ranked,
        routing_winner,
        fork_baseline_winner,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_security_set_approves_zero_third_party_harnesses() {
        let approved = HarnessRegistry::default_security_approved_set();
        assert!(approved.is_empty());
    }

    #[test]
    fn license_gate_distinguishes_copy_eligible_run_only_and_unverified() {
        assert!(HarnessLicenseGate::Mit.is_copy_eligible());
        assert!(HarnessLicenseGate::Apache2.is_copy_eligible());
        assert!(HarnessLicenseGate::Bsd3.is_copy_eligible());
        assert!(!HarnessLicenseGate::RunOnly.is_copy_eligible());
        assert!(!HarnessLicenseGate::Unverified.is_copy_eligible());

        assert!(HarnessLicenseGate::RunOnly.is_run_eligible_after_security());
        assert!(!HarnessLicenseGate::Unverified.is_run_eligible_after_security());
    }

    #[test]
    fn estimate_kv_cache_miss_ms_is_monotonic_and_zero_for_zero() {
        assert_eq!(estimate_kv_cache_miss_ms(0), 0);
        assert!(estimate_kv_cache_miss_ms(1) >= 1);
        assert!(estimate_kv_cache_miss_ms(4_096) >= estimate_kv_cache_miss_ms(1_024));
    }

    #[test]
    fn opencode_canonical_id_and_alias_normalization() -> Result<(), String> {
        assert_eq!(ModelHarnessId::OpenCode.canonical_id(), "opencode");
        assert_eq!(
            ModelHarnessId::parse_canonical_id("opencode").map_err(|e| e.to_string())?,
            ModelHarnessId::OpenCode
        );
        assert_eq!(
            ModelHarnessId::parse_canonical_id("open_code").map_err(|e| e.to_string())?,
            ModelHarnessId::OpenCode
        );
        assert_eq!(
            ModelHarnessId::parse_canonical_id(" open_code ").map_err(|e| e.to_string())?,
            ModelHarnessId::OpenCode
        );
        assert_eq!(
            ModelHarnessId::parse_canonical_id("hermes").map_err(|e| e.to_string())?,
            ModelHarnessId::Hermes
        );
        assert_eq!(
            ModelHarnessId::parse_canonical_id("custom:trial-1").map_err(|e| e.to_string())?,
            ModelHarnessId::Custom("trial-1".to_owned())
        );

        let serialized =
            serde_json::to_string(&ModelHarnessId::OpenCode).map_err(|e| e.to_string())?;
        assert_eq!(serialized, "\"opencode\"");
        let from_canonical: ModelHarnessId =
            serde_json::from_str("\"opencode\"").map_err(|e| e.to_string())?;
        assert_eq!(from_canonical, ModelHarnessId::OpenCode);
        let from_alias: ModelHarnessId =
            serde_json::from_str("\"open_code\"").map_err(|e| e.to_string())?;
        assert_eq!(from_alias, ModelHarnessId::OpenCode);

        let err = ModelHarnessId::parse_canonical_id("SECRET_BAD_HARNESS")
            .err()
            .ok_or_else(|| "expected error".to_owned())?
            .to_string();
        assert!(!err.contains("SECRET_BAD_HARNESS"));
        Ok(())
    }

    #[test]
    fn opencode_wins_default_tie_breaker_over_hermes() -> Result<(), String> {
        let make = |harness_id: ModelHarnessId| HarnessBenchScore {
            run_id: "r1".to_owned(),
            task_id: "CODE-TIE-01".to_owned(),
            section: HarnessSection::Code,
            harness_id,
            license_gate: HarnessLicenseGate::Mit,
            resident_model_slot: "slot-primary".to_owned(),
            model_reloads: 0,
            finished_right: 1,
            tool_call_faults: 0,
            stuck_count: 0,
            wall_time_ms: 8_000,
            tokens_used: 2_000,
            kv_reread_cost: 512,
            first_post_swap_ttft_ms: 200,
            stop_left_count: Some(0),
            plan_mode_edit_violation: false,
            chat_tool_call_violation: false,
        };
        let opencode = make(ModelHarnessId::OpenCode);
        let hermes = make(ModelHarnessId::Hermes);
        let native = make(ModelHarnessId::NoeviaNative);

        let cmp_a =
            compare_harnesses_side_by_side(&hermes, &opencode).map_err(|e| e.to_string())?;
        assert_eq!(cmp_a.winner, Some(ModelHarnessId::OpenCode));
        let cmp_b =
            compare_harnesses_side_by_side(&opencode, &hermes).map_err(|e| e.to_string())?;
        assert_eq!(cmp_b.winner, Some(ModelHarnessId::OpenCode));

        let ranking = rank_harnesses_for_section(HarnessSection::Code, &[hermes, opencode], 1)
            .map_err(|e| e.to_string())?;
        assert_eq!(ranking.routing_winner, Some(ModelHarnessId::OpenCode));

        let cmp_native =
            compare_harnesses_side_by_side(&make(ModelHarnessId::OpenCode), &native)
                .map_err(|e| e.to_string())?;
        assert_eq!(cmp_native.winner, Some(ModelHarnessId::NoeviaNative));
        Ok(())
    }
}
