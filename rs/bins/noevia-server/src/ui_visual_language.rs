//! Modular UI description format, visual-language theme validation, non-moddable protected
//! surface guard, built-in presets, and bounded in-memory preview/apply/undo transaction store.
//!
//! Strictly OFF by default (`NOEVIA_UI_MODULAR_API` unset or empty) and NOT wired to any live
//! route. Pure in-memory validation and state logic: zero `std::fs`, zero `std::process::Command`,
//! zero network calls, zero floating-point arithmetic, and zero CSS/HTML/JS/URL
//! injection surface.

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

/// Environment switch enabling the modular UI description API (unset or empty = OFF).
pub const UI_MODULAR_API_ENV: &str = "NOEVIA_UI_MODULAR_API";

/// Only supported schema version for UI descriptions and patches.
pub const UI_SCHEMA_VERSION_V1: u16 = 1;

/// Built-in visual language preset identifiers.
pub const PRESET_V3_DEFAULT_ID: &str = "v3-default";
pub const PRESET_V2_CLASSIC_ID: &str = "v2-classic";

/// Structural bounds for layouts, strings, patches, and undo history.
pub const MAX_BARS: usize = 4;
pub const MAX_SIDEBARS: usize = 4;
pub const MAX_PANELS: usize = 16;
pub const MAX_OVERLAYS: usize = 8;
pub const MAX_ID_LEN: usize = 48;
pub const MAX_LABEL_LEN: usize = 64;
pub const MAX_PATCH_OPS: usize = 16;
pub const MAX_UNDO_REVISIONS: usize = 32;

/// Pure-integer WCAG 2.1 contrast thresholds scaled by 100 (e.g. `450` = `4.50:1`).
pub const MIN_TEXT_CONTRAST_X100: u32 = 450;
pub const MIN_SECONDARY_CONTRAST_X100: u32 = 300;
pub const MIN_ACCENT_CONTRAST_X100: u32 = 300;
pub const MIN_BORDER_CONTRAST_X100: u32 = 120;

/// Scale factor for relative luminance: `L_scaled = 2126 * r + 7152 * g + 722 * b`,
/// where each linear channel is in `0..=1_000_000`, so `L_scaled` is in `0..=10_000_000_000`.
const LUMINANCE_OFFSET: u128 = 500_000_000;

/// Precomputed sRGB byte (`0..=255`) to linear luminance component scaled by `1_000_000`.
/// Avoids all floating-point arithmetic at runtime while matching WCAG 2.1 transfer math.
const SRGB_TO_LINEAR_MILLIONTHS: [u32; 256] = [
    0, 304, 607, 911, 1214, 1518, 1821, 2125,
    2428, 2732, 3035, 3347, 3677, 4025, 4391, 4777,
    5182, 5605, 6049, 6512, 6995, 7499, 8023, 8568,
    9134, 9721, 10330, 10960, 11612, 12286, 12983, 13702,
    14444, 15209, 15996, 16807, 17642, 18500, 19382, 20289,
    21219, 22174, 23153, 24158, 25187, 26241, 27321, 28426,
    29557, 30713, 31896, 33105, 34340, 35601, 36889, 38204,
    39546, 40915, 42311, 43735, 45186, 46665, 48172, 49707,
    51269, 52861, 54480, 56128, 57805, 59511, 61246, 63010,
    64803, 66626, 68478, 70360, 72272, 74214, 76185, 78187,
    80220, 82283, 84376, 86500, 88656, 90842, 93059, 95307,
    97587, 99899, 102242, 104616, 107023, 109462, 111932, 114435,
    116971, 119538, 122139, 124772, 127438, 130136, 132868, 135633,
    138432, 141263, 144128, 147027, 149960, 152926, 155926, 158961,
    162029, 165132, 168269, 171441, 174647, 177888, 181164, 184475,
    187821, 191202, 194618, 198069, 201556, 205079, 208637, 212231,
    215861, 219526, 223228, 226966, 230740, 234551, 238398, 242281,
    246201, 250158, 254152, 258183, 262251, 266356, 270498, 274677,
    278894, 283149, 287441, 291771, 296138, 300544, 304987, 309469,
    313989, 318547, 323143, 327778, 332452, 337164, 341914, 346704,
    351533, 356400, 361307, 366253, 371238, 376262, 381326, 386429,
    391572, 396755, 401978, 407240, 412543, 417885, 423268, 428690,
    434154, 439657, 445201, 450786, 456411, 462077, 467784, 473531,
    479320, 485150, 491021, 496933, 502886, 508881, 514918, 520996,
    527115, 533276, 539479, 545724, 552011, 558340, 564712, 571125,
    577580, 584078, 590619, 597202, 603827, 610496, 617207, 623960,
    630757, 637597, 644480, 651406, 658375, 665387, 672443, 679542,
    686685, 693872, 701102, 708376, 715694, 723055, 730461, 737910,
    745404, 752942, 760525, 768151, 775822, 783538, 791298, 799103,
    806952, 814847, 822786, 830770, 838799, 846873, 854993, 863157,
    871367, 879622, 887923, 896269, 904661, 913099, 921582, 930111,
    938686, 947307, 955973, 964686, 973445, 982251, 991102, 1000000,
];

/// Max percent-decoding iterations applied before security-marker checks.
const MAX_DECODE_ROUNDS: usize = 3;

/// Normalized marker groups mapped to non-moddable protected UI surfaces.
const APPROVAL_MARKERS: &[&str] = &[
    "approval",
    "approvecards",
    "approvecard",
    "approvalcard",
    "toolapproval",
    "permissioncard",
    "consentcard",
    "stepupapproval",
];

const SIGN_IN_MARKERS: &[&str] = &[
    "signin",
    "login",
    "logout",
    "authwall",
    "signinform",
    "authcard",
    "passkeyprompt",
    "credentialprompt",
    "sessiongate",
];

const DIARY_MARKERS: &[&str] = &[
    "diary",
    "diaries",
    "diarywall",
    "diaryorigin",
    "diaryvault",
    "diarylock",
    "diarygate",
    "noviediary",
];

/// Normalized lowercase CSS/markup/URL injection patterns rejected in every text field.
const INJECTION_PATTERNS: &[&str] = &[
    "url(",
    "expression(",
    "@import",
    "@charset",
    "@namespace",
    "<script",
    "javascript:",
    "vbscript:",
    "data:",
    "behavior:",
    "-moz-binding",
    "/*",
    "*/",
];

/// Parse `NOEVIA_UI_MODULAR_API` strictly from an optional string value.
/// Returns `true` ONLY for `"1"` or `"true"` (case-insensitive, ASCII whitespace trimmed).
pub fn ui_modular_api_enabled_from_str(raw: Option<&str>) -> bool {
    let Some(val) = raw else {
        return false;
    };
    let trimmed = val.trim_matches(|c: char| c.is_ascii_whitespace());
    trimmed == "1" || trimmed.eq_ignore_ascii_case("true")
}

/// Parse `NOEVIA_UI_MODULAR_API` from the process environment (non-UTF-8 fails closed to `false`).
pub fn ui_modular_api_enabled_from_env() -> bool {
    match std::env::var_os(UI_MODULAR_API_ENV) {
        None => false,
        Some(os_val) => ui_modular_api_enabled_from_str(os_val.to_str()),
    }
}

/// Appearance polarity toggle (single toggle inside a theme, never separate themes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceMode {
    Light,
    Dark,
}

impl AppearanceMode {
    pub const fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }
}

/// Strictly allowlisted font families for visual language presets and user font overrides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontFamily {
    SystemSans,
    Inter,
    AtkinsonHyperlegible,
    IbmPlexSans,
    SourceSerif4,
    JetBrainsMono,
}

impl FontFamily {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::SystemSans => "system_sans",
            Self::Inter => "inter",
            Self::AtkinsonHyperlegible => "atkinson_hyperlegible",
            Self::IbmPlexSans => "ibm_plex_sans",
            Self::SourceSerif4 => "source_serif4",
            Self::JetBrainsMono => "jet_brains_mono",
        }
    }

    pub const fn css_stack(self) -> &'static str {
        match self {
            Self::SystemSans => "system-ui, sans-serif",
            Self::Inter => "'Inter', system-ui, sans-serif",
            Self::AtkinsonHyperlegible => "'Atkinson Hyperlegible', system-ui, sans-serif",
            Self::IbmPlexSans => "'IBM Plex Sans', system-ui, sans-serif",
            Self::SourceSerif4 => "'Source Serif 4', Georgia, serif",
            Self::JetBrainsMono => "'JetBrains Mono', ui-monospace, monospace",
        }
    }

    /// Parse a font identifier strictly against the allowlist.
    /// Never echoes untrusted input in the error variant.
    pub fn parse_allowlisted(raw: &str) -> Result<Self, UiModRejection> {
        if let Some(surface) = detect_protected_surface(raw) {
            return Err(UiModRejection::ProtectedSurfaceImmutable {
                surface,
                field: "font_family".to_owned(),
            });
        }
        if detect_css_or_markup_injection(raw) {
            return Err(UiModRejection::CssOrMarkupInjection {
                field: "font_family".to_owned(),
            });
        }
        let normalized = raw.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "system_sans" | "system-sans" => Ok(Self::SystemSans),
            "inter" => Ok(Self::Inter),
            "atkinson_hyperlegible" | "atkinson-hyperlegible" => Ok(Self::AtkinsonHyperlegible),
            "ibm_plex_sans" | "ibm-plex-sans" => Ok(Self::IbmPlexSans),
            "source_serif4" | "source-serif-4" | "source_serif_4" => Ok(Self::SourceSerif4),
            "jet_brains_mono" | "jetbrains-mono" | "jetbrains_mono" => Ok(Self::JetBrainsMono),
            _ => Err(UiModRejection::InvalidFontFamily {
                field: "font_family".to_owned(),
            }),
        }
    }
}

/// Built-in visual language presets shipped with the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltInPreset {
    V3Default,
    V2Classic,
}

impl BuiltInPreset {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            PRESET_V3_DEFAULT_ID => Some(Self::V3Default),
            PRESET_V2_CLASSIC_ID => Some(Self::V2Classic),
            _ => None,
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::V3Default => PRESET_V3_DEFAULT_ID,
            Self::V2Classic => PRESET_V2_CLASSIC_ID,
        }
    }

    pub const fn default_font(self) -> FontFamily {
        match self {
            Self::V3Default => FontFamily::Inter,
            Self::V2Classic => FontFamily::AtkinsonHyperlegible,
        }
    }
}

/// Non-moddable UI surfaces that MUST never be hidden, overridden, restyled, reordered,
/// overlaid, or targeted by any UI description or patch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtectedUiSurface {
    ApprovalCards,
    SignInSurface,
    DiaryWall,
}

/// Valid dock regions for modular layout items.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockPosition {
    Top,
    Bottom,
    Left,
    Right,
    Center,
}

/// Five validated `#RRGGBB` palette tokens forming the colour part of a theme.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaletteTokensV1 {
    pub surface_bg: String,
    pub surface_fg: String,
    pub accent: String,
    pub border: String,
    pub muted_fg: String,
}

/// Visual language part of a theme: preset slug, preset default font, and optional font override.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualLanguageV1 {
    pub preset_id: String,
    pub default_font: FontFamily,
    #[serde(default)]
    pub font_override: Option<FontFamily>,
}

impl VisualLanguageV1 {
    pub const fn active_font(&self) -> FontFamily {
        match self.font_override {
            Some(font) => font,
            None => self.default_font,
        }
    }
}

/// Three-part theme structure: colours, light/dark appearance toggle, and visual language.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeV1 {
    pub colours: PaletteTokensV1,
    pub appearance_mode: AppearanceMode,
    pub visual_language: VisualLanguageV1,
}

/// A single modular layout element (bar, sidebar, or panel).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutModuleV1 {
    pub id: String,
    pub label: String,
    pub dock: DockPosition,
    pub visible: bool,
    pub order: u16,
}

/// Optional validated overlay attached to a non-protected module.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutOverlayV1 {
    pub overlay_id: String,
    pub target_id: String,
}

/// Ordered modular layout structure with strict container limits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModularLayoutV1 {
    pub bars: Vec<LayoutModuleV1>,
    pub sidebars: Vec<LayoutModuleV1>,
    pub panels: Vec<LayoutModuleV1>,
    #[serde(default)]
    pub overlays: Vec<LayoutOverlayV1>,
}

/// Versioned modular UI description document (`schema_version == 1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiDescriptionV1 {
    pub schema_version: u16,
    pub theme: ThemeV1,
    pub layout: ModularLayoutV1,
}

/// Individual atomic layout mutation inside a `UiPatchV1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModulePatchOpV1 {
    SetVisibility {
        target_id: String,
        visible: bool,
    },
    MoveDock {
        target_id: String,
        dock: DockPosition,
        order: u16,
    },
    Rename {
        target_id: String,
        label: String,
    },
    AddPanel {
        module: LayoutModuleV1,
    },
    RemovePanel {
        target_id: String,
    },
    OverrideStyle {
        target_id: String,
        token: String,
    },
    Overlay {
        target_id: String,
        overlay_id: String,
    },
}

/// Deserialize an optional nullable field (`missing` -> `None`, `null` -> `Some(None)`, `val` -> `Some(Some(val))`).
fn deserialize_double_option_font<'de, D>(
    deserializer: D,
) -> Result<Option<Option<FontFamily>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<FontFamily>::deserialize(deserializer).map(Some)
}

/// Patch document applied against the active `UiDescriptionV1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiPatchV1 {
    pub schema_version: u16,
    #[serde(default)]
    pub appearance_mode: Option<AppearanceMode>,
    #[serde(default)]
    pub preset_id: Option<String>,
    #[serde(default)]
    pub colours: Option<PaletteTokensV1>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option_font"
    )]
    pub font_override: Option<Option<FontFamily>>,
    #[serde(default)]
    pub layout: Option<ModularLayoutV1>,
    #[serde(default)]
    pub module_ops: Vec<ModulePatchOpV1>,
    #[serde(default)]
    pub target_selector: Option<String>,
    #[serde(default)]
    pub style_snippet: Option<String>,
}

/// Structured fail-closed rejection reason (never echoes untrusted raw payloads).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum UiModRejection {
    Disabled,
    UnsupportedSchemaVersion {
        version: u16,
    },
    InvalidColourToken {
        field: String,
    },
    InsufficientContrast {
        pair: String,
        ratio_x100: u32,
        min_ratio_x100: u32,
    },
    AppearancePolarityMismatch {
        mode: AppearanceMode,
        bg_luminance: u64,
        fg_luminance: u64,
    },
    InvalidSlug {
        field: String,
    },
    InvalidLabel {
        field: String,
    },
    InvalidFontFamily {
        field: String,
    },
    ProtectedSurfaceImmutable {
        surface: ProtectedUiSurface,
        field: String,
    },
    CssOrMarkupInjection {
        field: String,
    },
    ArbitrarySelectorNotAllowed {
        field: String,
    },
    LayoutBoundExceeded {
        kind: String,
        count: usize,
        max: usize,
    },
    DuplicateModuleId {
        field: String,
    },
    DuplicateModuleOrder {
        section: String,
        order: u16,
    },
    InvalidDockPosition {
        section: String,
        dock: DockPosition,
    },
    ModuleNotFound {
        field: String,
    },
    PatchTooLarge {
        count: usize,
        max: usize,
    },
    UndoStackEmpty,
    StatePoisoned,
}

impl UiModRejection {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::UnsupportedSchemaVersion { .. } => "unsupported_schema_version",
            Self::InvalidColourToken { .. } => "invalid_colour_token",
            Self::InsufficientContrast { .. } => "insufficient_contrast",
            Self::AppearancePolarityMismatch { .. } => "appearance_polarity_mismatch",
            Self::InvalidSlug { .. } => "invalid_slug",
            Self::InvalidLabel { .. } => "invalid_label",
            Self::InvalidFontFamily { .. } => "invalid_font_family",
            Self::ProtectedSurfaceImmutable { .. } => "protected_surface_immutable",
            Self::CssOrMarkupInjection { .. } => "css_or_markup_injection",
            Self::ArbitrarySelectorNotAllowed { .. } => "arbitrary_selector_not_allowed",
            Self::LayoutBoundExceeded { .. } => "layout_bound_exceeded",
            Self::DuplicateModuleId { .. } => "duplicate_module_id",
            Self::DuplicateModuleOrder { .. } => "duplicate_module_order",
            Self::InvalidDockPosition { .. } => "invalid_dock_position",
            Self::ModuleNotFound { .. } => "module_not_found",
            Self::PatchTooLarge { .. } => "patch_too_large",
            Self::UndoStackEmpty => "undo_stack_empty",
            Self::StatePoisoned => "state_poisoned",
        }
    }
}

/// Structured preview diff summary returned by `preview_patch` and `apply_patch`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiModPreview {
    pub valid: bool,
    pub schema_version: u16,
    pub changed_fields: Vec<String>,
    pub min_contrast_ratio_x100: Option<u32>,
    pub rejections: Vec<UiModRejection>,
    pub resulting_revision: u64,
}

/// Parsed 24-bit RGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rgb {
    r: u8,
    g: u8,
    b: u8,
}

/// Parse a strict `#RRGGBB` ASCII hex colour (exactly 7 bytes, no whitespace or alpha).
fn parse_hex_rgb(raw: &str) -> Option<Rgb> {
    let bytes = raw.as_bytes();
    if bytes.len() != 7 || bytes.first().copied() != Some(b'#') {
        return None;
    }
    let r = parse_hex_pair(bytes.get(1).copied()?, bytes.get(2).copied()?)?;
    let g = parse_hex_pair(bytes.get(3).copied()?, bytes.get(4).copied()?)?;
    let b = parse_hex_pair(bytes.get(5).copied()?, bytes.get(6).copied()?)?;
    Some(Rgb { r, g, b })
}

const fn parse_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_hex_pair(hi: u8, lo: u8) -> Option<u8> {
    let h = parse_hex_nibble(hi)?;
    let l = parse_hex_nibble(lo)?;
    Some((h << 4) | l)
}

/// Compute scaled WCAG 2.1 relative luminance in `0..=10_000_000_000` using pure integers.
fn relative_luminance_scaled(rgb: Rgb) -> u64 {
    let r = u64::from(
        SRGB_TO_LINEAR_MILLIONTHS
            .get(usize::from(rgb.r))
            .copied()
            .unwrap_or(0),
    );
    let g = u64::from(
        SRGB_TO_LINEAR_MILLIONTHS
            .get(usize::from(rgb.g))
            .copied()
            .unwrap_or(0),
    );
    let b = u64::from(
        SRGB_TO_LINEAR_MILLIONTHS
            .get(usize::from(rgb.b))
            .copied()
            .unwrap_or(0),
    );
    2126 * r + 7152 * g + 722 * b
}

/// Compute pure-integer WCAG 2.1 contrast ratio scaled by 100 (`450` = `4.50:1`, `2100` = `21.00:1`).
/// Returns `None` if either colour is not strict `#RRGGBB`.
pub fn contrast_ratio_x100(hex_a: &str, hex_b: &str) -> Option<u32> {
    let lum_a = relative_luminance_scaled(parse_hex_rgb(hex_a)?);
    let lum_b = relative_luminance_scaled(parse_hex_rgb(hex_b)?);
    let (hi, lo) = if lum_a >= lum_b {
        (u128::from(lum_a), u128::from(lum_b))
    } else {
        (u128::from(lum_b), u128::from(lum_a))
    };
    let ratio = ((hi + LUMINANCE_OFFSET) * 100) / (lo + LUMINANCE_OFFSET);
    u32::try_from(ratio).ok()
}

/// Return `true` for invisible, zero-width, bidi-override, or Unicode Tag format characters.
fn is_invisible_or_format(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202F}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

/// Fold fullwidth ASCII (`U+FF01..=U+FF5E`) and common homoglyphs to plain ASCII.
fn fold_confusable(ch: char) -> char {
    let code = u32::from(ch);
    if (0xFF01..=0xFF5E).contains(&code) {
        if let Some(ascii) = char::from_u32(code - 0xFEE0) {
            return ascii;
        }
    }
    match ch {
        // Common Cyrillic and Greek lookalikes
        'а' | 'А' | 'Α' | 'α' => 'a',
        'е' | 'Е' | 'Ε' | 'ε' => 'e',
        'і' | 'І' | 'Ι' | 'ι' | 'ı' => 'i',
        'о' | 'О' | 'Ο' | 'ο' => 'o',
        'р' | 'Р' | 'Ρ' | 'ρ' => 'p',
        'с' | 'С' | 'ϲ' => 'c',
        'у' | 'У' | 'Υ' => 'y',
        'х' | 'Х' | 'Χ' => 'x',
        'ѕ' | 'Ѕ' => 's',
        'ν' => 'v',
        'ɡ' => 'g',
        'ℓ' => 'l',
        _ => ch,
    }
}

/// Iteratively decode `%XX` (and fullwidth `％XX`) sequences up to `MAX_DECODE_ROUNDS`.
fn percent_decode_bounded(raw: &str) -> String {
    let mut current = raw.to_owned();
    for _ in 0..MAX_DECODE_ROUNDS {
        let mut out: Vec<u8> = Vec::with_capacity(current.len());
        let mut changed = false;
        let bytes = current.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            // Check fullwidth percent U+FF05 = EF BC 85
            let is_fw_pct = bytes.get(i) == Some(&0xEF)
                && bytes.get(i + 1) == Some(&0xBC)
                && bytes.get(i + 2) == Some(&0x85);
            let pct_len = if is_fw_pct {
                3
            } else if bytes.get(i) == Some(&b'%') {
                1
            } else {
                0
            };
            if pct_len > 0 {
                if let (Some(h), Some(l)) = (
                    bytes.get(i + pct_len).copied(),
                    bytes.get(i + pct_len + 1).copied(),
                ) {
                    if let Some(decoded) = parse_hex_pair(h, l) {
                        out.push(decoded);
                        i += pct_len + 2;
                        changed = true;
                        continue;
                    }
                }
            }
            if let Some(b) = bytes.get(i).copied() {
                out.push(b);
            }
            i += 1;
        }
        if !changed {
            break;
        }
        current = String::from_utf8_lossy(&out).into_owned();
    }
    current
}

/// Fold string into a compact alphanumeric ASCII representation after bounded percent-decoding,
/// stripping invisible chars/separators, and folding confusables. Ambiguous `'1'` is preserved
/// as `'1'` so `matches_marker_with_ambiguous_one` matches both `'i'` and `'l'` per position.
fn normalize_guard_compact(raw: &str) -> String {
    let decoded = percent_decode_bounded(raw);
    let mut out = String::with_capacity(decoded.len());
    for raw_ch in decoded.chars() {
        if raw_ch.is_control() || is_invisible_or_format(raw_ch) {
            continue;
        }
        let ch = fold_confusable(raw_ch).to_ascii_lowercase();
        let mapped = match ch {
            '0' => 'o',
            '1' => '1',
            '!' => 'i',
            '3' => 'e',
            '4' | '@' => 'a',
            '5' | '$' => 's',
            '6' | '9' => 'g',
            '7' => 't',
            '|' => 'l',
            c if c.is_ascii_alphanumeric() => c,
            _ => continue,
        };
        out.push(mapped);
    }
    out
}

/// Return `true` if `haystack` contains `marker` where `'1'` matches either `'i'` or `'l'`
/// independently at every character position.
fn contains_marker_ambiguous_one(haystack: &str, marker: &str) -> bool {
    let h = haystack.as_bytes();
    let m = marker.as_bytes();
    if m.is_empty() || m.len() > h.len() {
        return false;
    }
    for start in 0..=(h.len() - m.len()) {
        let mut matched = true;
        for offset in 0..m.len() {
            let hc = h.get(start + offset).copied().unwrap_or(0);
            let mc = m.get(offset).copied().unwrap_or(0);
            let ok = hc == mc || (hc == b'1' && (mc == b'i' || mc == b'l'));
            if !ok {
                matched = false;
                break;
            }
        }
        if matched {
            return true;
        }
    }
    false
}

fn contains_any_marker(compact: &str, markers: &[&str]) -> bool {
    markers
        .iter()
        .any(|m| contains_marker_ambiguous_one(compact, m))
}

/// Check whether `raw` attempts to reference any non-moddable protected UI surface.
pub fn detect_protected_surface(raw: &str) -> Option<ProtectedUiSurface> {
    let compact = normalize_guard_compact(raw);
    if contains_any_marker(&compact, APPROVAL_MARKERS) {
        return Some(ProtectedUiSurface::ApprovalCards);
    }
    if contains_any_marker(&compact, SIGN_IN_MARKERS) {
        return Some(ProtectedUiSurface::SignInSurface);
    }
    if contains_any_marker(&compact, DIARY_MARKERS) {
        return Some(ProtectedUiSurface::DiaryWall);
    }
    None
}

/// Strip `/* ... */` comments, ASCII whitespace, and invisible chars, lowercasing ASCII.
fn strip_for_injection_scan(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars.get(i).copied().unwrap_or('\0');
        let next = chars.get(i + 1).copied();
        if ch == '/' && next == Some('*') {
            i += 2;
            while i < chars.len() {
                if chars.get(i).copied() == Some('*') && chars.get(i + 1).copied() == Some('/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if ch.is_ascii_whitespace() || is_invisible_or_format(ch) {
            i += 1;
            continue;
        }
        out.push(fold_confusable(ch).to_ascii_lowercase());
        i += 1;
    }
    out
}

fn brackets_balanced(raw: &str) -> bool {
    let mut parens: i32 = 0;
    let mut squares: i32 = 0;
    for ch in raw.chars() {
        match ch {
            '(' => parens += 1,
            ')' => {
                parens -= 1;
                if parens < 0 {
                    return false;
                }
            }
            '[' => squares += 1,
            ']' => {
                squares -= 1;
                if squares < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    parens == 0 && squares == 0
}

/// Return `true` when `raw` contains CSS, URL, HTML, JS, escape, control, or unbalanced syntax.
pub fn detect_css_or_markup_injection(raw: &str) -> bool {
    if raw.chars().any(|c| {
        c.is_control()
            || is_invisible_or_format(c)
            || matches!(c, '\\' | '<' | '>' | '{' | '}' | ';' | '"' | '\'' | '`')
    }) {
        return true;
    }
    if !brackets_balanced(raw) {
        return true;
    }
    let decoded = percent_decode_bounded(raw);
    if decoded.chars().any(|c| {
        c.is_control() || matches!(c, '\\' | '<' | '>' | '{' | '}' | ';' | '"' | '\'' | '`')
    }) {
        return true;
    }
    if raw.contains("/*") || raw.contains("*/") || decoded.contains("/*") || decoded.contains("*/")
    {
        return true;
    }
    let folded_raw = strip_for_injection_scan(raw);
    let folded_dec = strip_for_injection_scan(&decoded);
    INJECTION_PATTERNS
        .iter()
        .any(|pat| folded_raw.contains(pat) || folded_dec.contains(pat))
}

/// Validate a safe lowercase ASCII slug (`[a-z][a-z0-9_-]*`, bounded length, no `--`,
/// not ending with `-` or `_`, and never matching protected surfaces or injection patterns).
fn validate_slug(raw: &str, field: &str) -> Result<(), UiModRejection> {
    if let Some(surface) = detect_protected_surface(raw) {
        return Err(UiModRejection::ProtectedSurfaceImmutable {
            surface,
            field: field.to_owned(),
        });
    }
    if detect_css_or_markup_injection(raw) {
        return Err(UiModRejection::CssOrMarkupInjection {
            field: field.to_owned(),
        });
    }
    if raw.is_empty() || raw.len() > MAX_ID_LEN {
        return Err(UiModRejection::InvalidSlug {
            field: field.to_owned(),
        });
    }
    let bytes = raw.as_bytes();
    let Some(first) = bytes.first().copied() else {
        return Err(UiModRejection::InvalidSlug {
            field: field.to_owned(),
        });
    };
    if !first.is_ascii_lowercase() {
        return Err(UiModRejection::InvalidSlug {
            field: field.to_owned(),
        });
    }
    if matches!(bytes.last().copied(), Some(b'-' | b'_')) {
        return Err(UiModRejection::InvalidSlug {
            field: field.to_owned(),
        });
    }
    if raw.contains("--") || raw.contains("__") {
        return Err(UiModRejection::InvalidSlug {
            field: field.to_owned(),
        });
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-' || *b == b'_')
    {
        return Err(UiModRejection::InvalidSlug {
            field: field.to_owned(),
        });
    }
    Ok(())
}

/// Validate a human-readable module label (non-empty trimmed, bounded, no protected surfaces or injection).
fn validate_label(raw: &str, field: &str) -> Result<(), UiModRejection> {
    if let Some(surface) = detect_protected_surface(raw) {
        return Err(UiModRejection::ProtectedSurfaceImmutable {
            surface,
            field: field.to_owned(),
        });
    }
    if detect_css_or_markup_injection(raw) {
        return Err(UiModRejection::CssOrMarkupInjection {
            field: field.to_owned(),
        });
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_LABEL_LEN || trimmed != raw {
        return Err(UiModRejection::InvalidLabel {
            field: field.to_owned(),
        });
    }
    if !raw.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, ' ' | '-' | '_' | '.' | ':' | '&' | '/' | '(' | ')')
    }) {
        return Err(UiModRejection::InvalidLabel {
            field: field.to_owned(),
        });
    }
    Ok(())
}

/// Validate a single strict `#RRGGBB` palette colour field.
fn validate_colour_field(raw: &str, field: &str) -> Result<Rgb, UiModRejection> {
    if detect_css_or_markup_injection(raw) {
        return Err(UiModRejection::CssOrMarkupInjection {
            field: field.to_owned(),
        });
    }
    parse_hex_rgb(raw).ok_or_else(|| UiModRejection::InvalidColourToken {
        field: field.to_owned(),
    })
}

/// Validate palette tokens, pure-integer WCAG contrast thresholds, and Light/Dark polarity.
/// Returns the minimum measured foreground/accent/secondary contrast ratio (`ratio_x100`).
pub fn validate_palette(
    colours: &PaletteTokensV1,
    mode: AppearanceMode,
) -> Result<u32, Vec<UiModRejection>> {
    let mut errors = Vec::new();
    let bg = match validate_colour_field(&colours.surface_bg, "colours.surface_bg") {
        Ok(c) => Some(c),
        Err(e) => {
            errors.push(e);
            None
        }
    };
    let fg = match validate_colour_field(&colours.surface_fg, "colours.surface_fg") {
        Ok(c) => Some(c),
        Err(e) => {
            errors.push(e);
            None
        }
    };
    let accent = match validate_colour_field(&colours.accent, "colours.accent") {
        Ok(c) => Some(c),
        Err(e) => {
            errors.push(e);
            None
        }
    };
    let border = match validate_colour_field(&colours.border, "colours.border") {
        Ok(c) => Some(c),
        Err(e) => {
            errors.push(e);
            None
        }
    };
    let muted = match validate_colour_field(&colours.muted_fg, "colours.muted_fg") {
        Ok(c) => Some(c),
        Err(e) => {
            errors.push(e);
            None
        }
    };

    if !errors.is_empty() {
        return Err(errors);
    }

    let (Some(bg_rgb), Some(fg_rgb), Some(_), Some(_), Some(_)) = (bg, fg, accent, border, muted)
    else {
        return Err(errors);
    };

    let bg_lum = relative_luminance_scaled(bg_rgb);
    let fg_lum = relative_luminance_scaled(fg_rgb);
    let polarity_ok = match mode {
        AppearanceMode::Light => bg_lum > fg_lum,
        AppearanceMode::Dark => bg_lum < fg_lum,
    };
    if !polarity_ok {
        errors.push(UiModRejection::AppearancePolarityMismatch {
            mode,
            bg_luminance: bg_lum,
            fg_luminance: fg_lum,
        });
    }

    let mut min_text_ratio = u32::MAX;
    let checks: &[(&str, &str, u32, bool)] = &[
        (
            "surface_fg/surface_bg",
            &colours.surface_fg,
            MIN_TEXT_CONTRAST_X100,
            true,
        ),
        (
            "muted_fg/surface_bg",
            &colours.muted_fg,
            MIN_SECONDARY_CONTRAST_X100,
            true,
        ),
        (
            "accent/surface_bg",
            &colours.accent,
            MIN_ACCENT_CONTRAST_X100,
            true,
        ),
        (
            "border/surface_bg",
            &colours.border,
            MIN_BORDER_CONTRAST_X100,
            false,
        ),
    ];

    for (pair, candidate, min_ratio, include_in_text_min) in checks {
        if let Some(ratio) = contrast_ratio_x100(candidate, &colours.surface_bg) {
            if *include_in_text_min && ratio < min_text_ratio {
                min_text_ratio = ratio;
            }
            if ratio < *min_ratio {
                errors.push(UiModRejection::InsufficientContrast {
                    pair: (*pair).to_owned(),
                    ratio_x100: ratio,
                    min_ratio_x100: *min_ratio,
                });
            }
        }
    }

    if errors.is_empty() {
        Ok(if min_text_ratio == u32::MAX {
            0
        } else {
            min_text_ratio
        })
    } else {
        Err(errors)
    }
}

fn validate_section(
    section_name: &str,
    items: &[LayoutModuleV1],
    max_items: usize,
    allowed_docks: &[DockPosition],
    seen_ids: &mut BTreeSet<String>,
    errors: &mut Vec<UiModRejection>,
) {
    if items.len() > max_items {
        errors.push(UiModRejection::LayoutBoundExceeded {
            kind: section_name.to_owned(),
            count: items.len(),
            max: max_items,
        });
    }
    let mut seen_orders = BTreeSet::new();
    for (idx, item) in items.iter().enumerate() {
        let id_field = format!("layout.{section_name}[{idx}].id");
        let label_field = format!("layout.{section_name}[{idx}].label");
        if let Err(e) = validate_slug(&item.id, &id_field) {
            errors.push(e);
        } else if !seen_ids.insert(item.id.clone()) {
            errors.push(UiModRejection::DuplicateModuleId { field: id_field });
        }
        if let Err(e) = validate_label(&item.label, &label_field) {
            errors.push(e);
        }
        if !allowed_docks.contains(&item.dock) {
            errors.push(UiModRejection::InvalidDockPosition {
                section: section_name.to_owned(),
                dock: item.dock,
            });
        }
        if !seen_orders.insert(item.order) {
            errors.push(UiModRejection::DuplicateModuleOrder {
                section: section_name.to_owned(),
                order: item.order,
            });
        }
    }
}

/// Validate a complete `UiDescriptionV1`, returning the minimum text/accent contrast ratio on success
/// or all collected fail-closed rejections on failure.
pub fn validate_ui_description(desc: &UiDescriptionV1) -> Result<u32, Vec<UiModRejection>> {
    let mut errors = Vec::new();
    if desc.schema_version != UI_SCHEMA_VERSION_V1 {
        errors.push(UiModRejection::UnsupportedSchemaVersion {
            version: desc.schema_version,
        });
    }
    if let Err(e) = validate_slug(
        &desc.theme.visual_language.preset_id,
        "theme.visual_language.preset_id",
    ) {
        errors.push(e);
    }

    let min_contrast = match validate_palette(&desc.theme.colours, desc.theme.appearance_mode) {
        Ok(ratio) => Some(ratio),
        Err(mut palette_errors) => {
            errors.append(&mut palette_errors);
            None
        }
    };

    let mut seen_ids = BTreeSet::new();
    validate_section(
        "bars",
        &desc.layout.bars,
        MAX_BARS,
        &[DockPosition::Top, DockPosition::Bottom],
        &mut seen_ids,
        &mut errors,
    );
    validate_section(
        "sidebars",
        &desc.layout.sidebars,
        MAX_SIDEBARS,
        &[DockPosition::Left, DockPosition::Right],
        &mut seen_ids,
        &mut errors,
    );
    validate_section(
        "panels",
        &desc.layout.panels,
        MAX_PANELS,
        &[
            DockPosition::Top,
            DockPosition::Bottom,
            DockPosition::Left,
            DockPosition::Right,
            DockPosition::Center,
        ],
        &mut seen_ids,
        &mut errors,
    );

    if desc.layout.overlays.len() > MAX_OVERLAYS {
        errors.push(UiModRejection::LayoutBoundExceeded {
            kind: "overlays".to_owned(),
            count: desc.layout.overlays.len(),
            max: MAX_OVERLAYS,
        });
    }
    let mut seen_overlay_ids = BTreeSet::new();
    for (idx, overlay) in desc.layout.overlays.iter().enumerate() {
        let oid_field = format!("layout.overlays[{idx}].overlay_id");
        let tid_field = format!("layout.overlays[{idx}].target_id");
        if let Err(e) = validate_slug(&overlay.overlay_id, &oid_field) {
            errors.push(e);
        } else if !seen_overlay_ids.insert(overlay.overlay_id.clone()) {
            errors.push(UiModRejection::DuplicateModuleId { field: oid_field });
        }
        if let Err(e) = validate_slug(&overlay.target_id, &tid_field) {
            errors.push(e);
        } else if !seen_ids.contains(&overlay.target_id) {
            errors.push(UiModRejection::ModuleNotFound { field: tid_field });
        }
    }

    if errors.is_empty() {
        Ok(min_contrast.unwrap_or(0))
    } else {
        Err(errors)
    }
}

/// Return the default validated palette for a built-in preset and appearance polarity.
pub fn default_palette(preset: BuiltInPreset, mode: AppearanceMode) -> PaletteTokensV1 {
    match (preset, mode) {
        (BuiltInPreset::V3Default, AppearanceMode::Light) => PaletteTokensV1 {
            surface_bg: "#F8FAFC".to_owned(),
            surface_fg: "#0F172A".to_owned(),
            accent: "#1D4ED8".to_owned(),
            border: "#CBD5E1".to_owned(),
            muted_fg: "#475569".to_owned(),
        },
        (BuiltInPreset::V3Default, AppearanceMode::Dark) => PaletteTokensV1 {
            surface_bg: "#0B1120".to_owned(),
            surface_fg: "#F1F5F9".to_owned(),
            accent: "#60A5FA".to_owned(),
            border: "#334155".to_owned(),
            muted_fg: "#94A3B8".to_owned(),
        },
        (BuiltInPreset::V2Classic, AppearanceMode::Light) => PaletteTokensV1 {
            surface_bg: "#FFFFFF".to_owned(),
            surface_fg: "#18181B".to_owned(),
            accent: "#0F766E".to_owned(),
            border: "#D4D4D8".to_owned(),
            muted_fg: "#52525B".to_owned(),
        },
        (BuiltInPreset::V2Classic, AppearanceMode::Dark) => PaletteTokensV1 {
            surface_bg: "#111827".to_owned(),
            surface_fg: "#F9FAFB".to_owned(),
            accent: "#2DD4BF".to_owned(),
            border: "#374151".to_owned(),
            muted_fg: "#9CA3AF".to_owned(),
        },
    }
}

/// Built-in V3 default preset (modern balanced layout, `Inter` default font, Light mode).
pub fn preset_v3_default() -> UiDescriptionV1 {
    UiDescriptionV1 {
        schema_version: UI_SCHEMA_VERSION_V1,
        theme: ThemeV1 {
            colours: default_palette(BuiltInPreset::V3Default, AppearanceMode::Light),
            appearance_mode: AppearanceMode::Light,
            visual_language: VisualLanguageV1 {
                preset_id: PRESET_V3_DEFAULT_ID.to_owned(),
                default_font: BuiltInPreset::V3Default.default_font(),
                font_override: None,
            },
        },
        layout: ModularLayoutV1 {
            bars: vec![
                LayoutModuleV1 {
                    id: "top-bar".to_owned(),
                    label: "Top Bar".to_owned(),
                    dock: DockPosition::Top,
                    visible: true,
                    order: 0,
                },
                LayoutModuleV1 {
                    id: "model-bar".to_owned(),
                    label: "Model Selector".to_owned(),
                    dock: DockPosition::Bottom,
                    visible: true,
                    order: 1,
                },
            ],
            sidebars: vec![
                LayoutModuleV1 {
                    id: "nav-sidebar".to_owned(),
                    label: "Navigation".to_owned(),
                    dock: DockPosition::Left,
                    visible: true,
                    order: 0,
                },
                LayoutModuleV1 {
                    id: "tools-sidebar".to_owned(),
                    label: "Tools".to_owned(),
                    dock: DockPosition::Right,
                    visible: false,
                    order: 1,
                },
            ],
            panels: vec![
                LayoutModuleV1 {
                    id: "chat-panel".to_owned(),
                    label: "Chat".to_owned(),
                    dock: DockPosition::Center,
                    visible: true,
                    order: 0,
                },
                LayoutModuleV1 {
                    id: "composer-panel".to_owned(),
                    label: "Composer".to_owned(),
                    dock: DockPosition::Bottom,
                    visible: true,
                    order: 1,
                },
                LayoutModuleV1 {
                    id: "tasks-panel".to_owned(),
                    label: "Tasks".to_owned(),
                    dock: DockPosition::Right,
                    visible: true,
                    order: 2,
                },
            ],
            overlays: Vec::new(),
        },
    }
}

/// Built-in V2 classic preset (classic layout language, `AtkinsonHyperlegible` default font, Light mode).
pub fn preset_v2_classic() -> UiDescriptionV1 {
    UiDescriptionV1 {
        schema_version: UI_SCHEMA_VERSION_V1,
        theme: ThemeV1 {
            colours: default_palette(BuiltInPreset::V2Classic, AppearanceMode::Light),
            appearance_mode: AppearanceMode::Light,
            visual_language: VisualLanguageV1 {
                preset_id: PRESET_V2_CLASSIC_ID.to_owned(),
                default_font: BuiltInPreset::V2Classic.default_font(),
                font_override: None,
            },
        },
        layout: ModularLayoutV1 {
            bars: vec![LayoutModuleV1 {
                id: "status-bar".to_owned(),
                label: "Status Bar".to_owned(),
                dock: DockPosition::Top,
                visible: true,
                order: 0,
            }],
            sidebars: vec![LayoutModuleV1 {
                id: "history-sidebar".to_owned(),
                label: "History".to_owned(),
                dock: DockPosition::Left,
                visible: true,
                order: 0,
            }],
            panels: vec![
                LayoutModuleV1 {
                    id: "workspace-panel".to_owned(),
                    label: "Workspace".to_owned(),
                    dock: DockPosition::Center,
                    visible: true,
                    order: 0,
                },
                LayoutModuleV1 {
                    id: "inspector-panel".to_owned(),
                    label: "Inspector".to_owned(),
                    dock: DockPosition::Right,
                    visible: false,
                    order: 1,
                },
            ],
            overlays: Vec::new(),
        },
    }
}

fn find_module_mut<'a>(
    layout: &'a mut ModularLayoutV1,
    target_id: &str,
) -> Option<(&'static str, &'a mut LayoutModuleV1)> {
    if let Some(m) = layout.bars.iter_mut().find(|m| m.id == target_id) {
        return Some(("bars", m));
    }
    if let Some(m) = layout.sidebars.iter_mut().find(|m| m.id == target_id) {
        return Some(("sidebars", m));
    }
    if let Some(m) = layout.panels.iter_mut().find(|m| m.id == target_id) {
        return Some(("panels", m));
    }
    None
}

fn record_changed(fields: &mut BTreeSet<String>, key: impl Into<String>) {
    fields.insert(key.into());
}

fn guard_target_id(target_id: &str, field: &str) -> Result<(), UiModRejection> {
    validate_slug(target_id, field)
}

fn evaluate_patch_against(
    current: &UiDescriptionV1,
    current_rev: u64,
    patch: &UiPatchV1,
) -> (Option<UiDescriptionV1>, UiModPreview) {
    let mut rejections = Vec::new();
    let mut changed = BTreeSet::new();

    if patch.schema_version != UI_SCHEMA_VERSION_V1 {
        rejections.push(UiModRejection::UnsupportedSchemaVersion {
            version: patch.schema_version,
        });
    }

    if let Some(selector) = &patch.target_selector {
        if let Some(surface) = detect_protected_surface(selector) {
            rejections.push(UiModRejection::ProtectedSurfaceImmutable {
                surface,
                field: "target_selector".to_owned(),
            });
        } else if detect_css_or_markup_injection(selector) {
            rejections.push(UiModRejection::CssOrMarkupInjection {
                field: "target_selector".to_owned(),
            });
        } else {
            rejections.push(UiModRejection::ArbitrarySelectorNotAllowed {
                field: "target_selector".to_owned(),
            });
        }
    }

    if let Some(snippet) = &patch.style_snippet {
        if let Some(surface) = detect_protected_surface(snippet) {
            rejections.push(UiModRejection::ProtectedSurfaceImmutable {
                surface,
                field: "style_snippet".to_owned(),
            });
        } else {
            rejections.push(UiModRejection::CssOrMarkupInjection {
                field: "style_snippet".to_owned(),
            });
        }
    }

    if patch.module_ops.len() > MAX_PATCH_OPS {
        rejections.push(UiModRejection::PatchTooLarge {
            count: patch.module_ops.len(),
            max: MAX_PATCH_OPS,
        });
    }

    let mut candidate = current.clone();

    if let Some(preset_id) = &patch.preset_id {
        if let Err(e) = validate_slug(preset_id, "preset_id") {
            rejections.push(e);
        } else if let Some(built_in) = BuiltInPreset::from_id(preset_id) {
            let mode = patch
                .appearance_mode
                .unwrap_or(candidate.theme.appearance_mode);
            let base = match built_in {
                BuiltInPreset::V3Default => preset_v3_default(),
                BuiltInPreset::V2Classic => preset_v2_classic(),
            };
            if candidate.theme.visual_language.preset_id != preset_id.as_str() {
                record_changed(&mut changed, "theme.visual_language.preset_id");
            }
            if candidate.theme.visual_language.default_font != base.theme.visual_language.default_font
            {
                record_changed(&mut changed, "theme.visual_language.default_font");
            }
            candidate.theme.visual_language.preset_id = preset_id.clone();
            candidate.theme.visual_language.default_font = base.theme.visual_language.default_font;
            candidate.theme.appearance_mode = mode;
            if patch.colours.is_none() {
                let next_palette = default_palette(built_in, mode);
                if candidate.theme.colours != next_palette {
                    record_changed(&mut changed, "theme.colours");
                }
                candidate.theme.colours = next_palette;
            }
            if patch.layout.is_none() && candidate.layout != base.layout {
                record_changed(&mut changed, "layout");
                candidate.layout = base.layout;
            }
        } else {
            if candidate.theme.visual_language.preset_id != preset_id.as_str() {
                record_changed(&mut changed, "theme.visual_language.preset_id");
            }
            candidate.theme.visual_language.preset_id = preset_id.clone();
        }
    }

    if let Some(mode) = patch.appearance_mode {
        if candidate.theme.appearance_mode != mode {
            record_changed(&mut changed, "theme.appearance_mode");
        }
        candidate.theme.appearance_mode = mode;
        if patch.colours.is_none() && patch.preset_id.is_none() {
            if let Some(built_in) = BuiltInPreset::from_id(&candidate.theme.visual_language.preset_id)
            {
                let next_palette = default_palette(built_in, mode);
                if candidate.theme.colours != next_palette {
                    record_changed(&mut changed, "theme.colours");
                }
                candidate.theme.colours = next_palette;
            }
        }
    }

    if let Some(colours) = &patch.colours {
        if candidate.theme.colours.surface_bg != colours.surface_bg {
            record_changed(&mut changed, "theme.colours.surface_bg");
        }
        if candidate.theme.colours.surface_fg != colours.surface_fg {
            record_changed(&mut changed, "theme.colours.surface_fg");
        }
        if candidate.theme.colours.accent != colours.accent {
            record_changed(&mut changed, "theme.colours.accent");
        }
        if candidate.theme.colours.border != colours.border {
            record_changed(&mut changed, "theme.colours.border");
        }
        if candidate.theme.colours.muted_fg != colours.muted_fg {
            record_changed(&mut changed, "theme.colours.muted_fg");
        }
        candidate.theme.colours = colours.clone();
    }

    if let Some(font_override) = patch.font_override {
        if candidate.theme.visual_language.font_override != font_override {
            record_changed(&mut changed, "theme.visual_language.font_override");
        }
        candidate.theme.visual_language.font_override = font_override;
    }

    if let Some(layout) = &patch.layout {
        if &candidate.layout != layout {
            record_changed(&mut changed, "layout");
        }
        candidate.layout = layout.clone();
    }

    for (idx, op) in patch.module_ops.iter().enumerate() {
        let prefix = format!("module_ops[{idx}]");
        match op {
            ModulePatchOpV1::SetVisibility { target_id, visible } => {
                if let Err(e) = guard_target_id(target_id, &format!("{prefix}.target_id")) {
                    rejections.push(e);
                    continue;
                }
                match find_module_mut(&mut candidate.layout, target_id) {
                    Some((section, module)) => {
                        if module.visible != *visible {
                            module.visible = *visible;
                            record_changed(&mut changed, format!("layout.{section}.{target_id}.visible"));
                        }
                    }
                    None => rejections.push(UiModRejection::ModuleNotFound {
                        field: format!("{prefix}.target_id"),
                    }),
                }
            }
            ModulePatchOpV1::MoveDock {
                target_id,
                dock,
                order,
            } => {
                if let Err(e) = guard_target_id(target_id, &format!("{prefix}.target_id")) {
                    rejections.push(e);
                    continue;
                }
                match find_module_mut(&mut candidate.layout, target_id) {
                    Some((section, module)) => {
                        if module.dock != *dock || module.order != *order {
                            module.dock = *dock;
                            module.order = *order;
                            record_changed(&mut changed, format!("layout.{section}.{target_id}.dock"));
                        }
                    }
                    None => rejections.push(UiModRejection::ModuleNotFound {
                        field: format!("{prefix}.target_id"),
                    }),
                }
            }
            ModulePatchOpV1::Rename { target_id, label } => {
                if let Err(e) = guard_target_id(target_id, &format!("{prefix}.target_id")) {
                    rejections.push(e);
                    continue;
                }
                if let Err(e) = validate_label(label, &format!("{prefix}.label")) {
                    rejections.push(e);
                    continue;
                }
                match find_module_mut(&mut candidate.layout, target_id) {
                    Some((section, module)) => {
                        if module.label != *label {
                            module.label = label.clone();
                            record_changed(&mut changed, format!("layout.{section}.{target_id}.label"));
                        }
                    }
                    None => rejections.push(UiModRejection::ModuleNotFound {
                        field: format!("{prefix}.target_id"),
                    }),
                }
            }
            ModulePatchOpV1::AddPanel { module } => {
                if let Err(e) = validate_slug(&module.id, &format!("{prefix}.module.id")) {
                    rejections.push(e);
                    continue;
                }
                if let Err(e) = validate_label(&module.label, &format!("{prefix}.module.label")) {
                    rejections.push(e);
                    continue;
                }
                candidate.layout.panels.push(module.clone());
                record_changed(&mut changed, format!("layout.panels.{}", module.id));
            }
            ModulePatchOpV1::RemovePanel { target_id } => {
                if let Err(e) = guard_target_id(target_id, &format!("{prefix}.target_id")) {
                    rejections.push(e);
                    continue;
                }
                let before = candidate.layout.panels.len();
                candidate.layout.panels.retain(|p| p.id != *target_id);
                if candidate.layout.panels.len() == before {
                    rejections.push(UiModRejection::ModuleNotFound {
                        field: format!("{prefix}.target_id"),
                    });
                } else {
                    candidate
                        .layout
                        .overlays
                        .retain(|o| o.target_id != *target_id);
                    record_changed(&mut changed, format!("layout.panels.{target_id}"));
                }
            }
            ModulePatchOpV1::OverrideStyle { target_id, token } => {
                if let Err(e) = guard_target_id(target_id, &format!("{prefix}.target_id")) {
                    rejections.push(e);
                    continue;
                }
                if let Some(surface) = detect_protected_surface(token) {
                    rejections.push(UiModRejection::ProtectedSurfaceImmutable {
                        surface,
                        field: format!("{prefix}.token"),
                    });
                    continue;
                }
                if let Err(e) = validate_colour_field(token, &format!("{prefix}.token")) {
                    rejections.push(e);
                    continue;
                }
                match find_module_mut(&mut candidate.layout, target_id) {
                    Some(_) => {
                        record_changed(&mut changed, format!("layout.style.{target_id}"));
                    }
                    None => rejections.push(UiModRejection::ModuleNotFound {
                        field: format!("{prefix}.target_id"),
                    }),
                }
            }
            ModulePatchOpV1::Overlay {
                target_id,
                overlay_id,
            } => {
                if let Err(e) = guard_target_id(target_id, &format!("{prefix}.target_id")) {
                    rejections.push(e);
                    continue;
                }
                if let Err(e) = guard_target_id(overlay_id, &format!("{prefix}.overlay_id")) {
                    rejections.push(e);
                    continue;
                }
                candidate.layout.overlays.push(LayoutOverlayV1 {
                    overlay_id: overlay_id.clone(),
                    target_id: target_id.clone(),
                });
                record_changed(&mut changed, format!("layout.overlays.{overlay_id}"));
            }
        }
    }

    let min_contrast_ratio_x100 = match validate_ui_description(&candidate) {
        Ok(ratio) => Some(ratio),
        Err(mut validation_errors) => {
            rejections.append(&mut validation_errors);
            None
        }
    };

    let valid = rejections.is_empty();
    let resulting_revision = if valid {
        current_rev.saturating_add(1)
    } else {
        current_rev
    };
    let preview = UiModPreview {
        valid,
        schema_version: patch.schema_version,
        changed_fields: changed.into_iter().collect(),
        min_contrast_ratio_x100,
        rejections,
        resulting_revision,
    };
    if valid {
        (Some(candidate), preview)
    } else {
        (None, preview)
    }
}

/// Snapshot kept inside the bounded undo ring.
#[derive(Clone, Debug)]
struct RevisionSnapshot {
    revision: u64,
    description: UiDescriptionV1,
    style_overrides: BTreeMap<String, String>,
}

#[derive(Debug)]
struct StoreInner {
    revision: u64,
    active: UiDescriptionV1,
    undo_stack: VecDeque<RevisionSnapshot>,
    style_overrides: BTreeMap<String, String>,
}

/// Bounded in-memory preview/apply/undo transaction store for modular UI descriptions.
#[derive(Clone, Debug)]
pub struct UiModTransactionStore {
    enabled: bool,
    inner: Arc<Mutex<StoreInner>>,
}

impl UiModTransactionStore {
    /// Construct a store from the environment switch (`NOEVIA_UI_MODULAR_API`), starting on `v3-default`.
    pub fn new_from_env() -> Self {
        Self::new_unchecked(ui_modular_api_enabled_from_env(), preset_v3_default())
    }

    /// Construct a store with an explicit enable flag and validated initial description.
    pub fn new_with_preset(
        enabled: bool,
        initial: UiDescriptionV1,
    ) -> Result<Self, Vec<UiModRejection>> {
        validate_ui_description(&initial)?;
        Ok(Self::new_unchecked(enabled, initial))
    }

    fn new_unchecked(enabled: bool, initial: UiDescriptionV1) -> Self {
        Self {
            enabled,
            inner: Arc::new(Mutex::new(StoreInner {
                revision: 0,
                active: initial,
                undo_stack: VecDeque::with_capacity(MAX_UNDO_REVISIONS),
                style_overrides: BTreeMap::new(),
            })),
        }
    }

    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Return the active `(revision, UiDescriptionV1)` snapshot.
    pub fn active(&self) -> Result<(u64, UiDescriptionV1), UiModRejection> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| UiModRejection::StatePoisoned)?;
        Ok((guard.revision, guard.active.clone()))
    }

    /// Return the number of stored undo revisions (always `<= MAX_UNDO_REVISIONS`).
    pub fn undo_len(&self) -> Result<usize, UiModRejection> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| UiModRejection::StatePoisoned)?;
        Ok(guard.undo_stack.len())
    }

    /// Return the validated style override token recorded for a non-protected module, if any.
    pub fn style_override_for(&self, target_id: &str) -> Result<Option<String>, UiModRejection> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| UiModRejection::StatePoisoned)?;
        Ok(guard.style_overrides.get(target_id).cloned())
    }

    /// Validate a patch without mutating active state or undo history.
    pub fn preview_patch(&self, patch: &UiPatchV1) -> UiModPreview {
        if !self.enabled {
            return UiModPreview {
                valid: false,
                schema_version: patch.schema_version,
                changed_fields: Vec::new(),
                min_contrast_ratio_x100: None,
                rejections: vec![UiModRejection::Disabled],
                resulting_revision: 0,
            };
        }
        let Ok(guard) = self.inner.lock() else {
            return UiModPreview {
                valid: false,
                schema_version: patch.schema_version,
                changed_fields: Vec::new(),
                min_contrast_ratio_x100: None,
                rejections: vec![UiModRejection::StatePoisoned],
                resulting_revision: 0,
            };
        };
        let (_, preview) = evaluate_patch_against(&guard.active, guard.revision, patch);
        preview
    }

    /// Atomically validate and commit a patch, pushing the prior revision onto the bounded undo ring.
    pub fn apply_patch(&self, patch: &UiPatchV1) -> Result<UiModPreview, UiModRejection> {
        if !self.enabled {
            return Err(UiModRejection::Disabled);
        }
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| UiModRejection::StatePoisoned)?;
        let (candidate, preview) = evaluate_patch_against(&guard.active, guard.revision, patch);
        let Some(next_active) = candidate else {
            return Err(preview
                .rejections
                .first()
                .cloned()
                .unwrap_or(UiModRejection::Disabled));
        };
        let prior = RevisionSnapshot {
            revision: guard.revision,
            description: guard.active.clone(),
            style_overrides: guard.style_overrides.clone(),
        };
        if guard.undo_stack.len() >= MAX_UNDO_REVISIONS {
            guard.undo_stack.pop_front();
        }
        guard.undo_stack.push_back(prior);
        guard.revision = preview.resulting_revision;
        guard.active = next_active;
        for op in &patch.module_ops {
            if let ModulePatchOpV1::OverrideStyle { target_id, token } = op {
                guard
                    .style_overrides
                    .insert(target_id.clone(), token.clone());
            } else if let ModulePatchOpV1::RemovePanel { target_id } = op {
                guard.style_overrides.remove(target_id);
            }
        }
        // Prune any orphaned style overrides after preset switches or full layout replacements.
        let active_ids: BTreeSet<String> = guard
            .active
            .layout
            .bars
            .iter()
            .chain(guard.active.layout.sidebars.iter())
            .chain(guard.active.layout.panels.iter())
            .map(|m| m.id.clone())
            .collect();
        guard.style_overrides.retain(|id, _| active_ids.contains(id));
        Ok(preview)
    }

    /// Restore the immediately preceding revision from the bounded undo ring.
    pub fn undo(&self) -> Result<UiDescriptionV1, UiModRejection> {
        if !self.enabled {
            return Err(UiModRejection::Disabled);
        }
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| UiModRejection::StatePoisoned)?;
        let Some(prev) = guard.undo_stack.pop_back() else {
            return Err(UiModRejection::UndoStackEmpty);
        };
        guard.revision = prev.revision;
        guard.active = prev.description.clone();
        guard.style_overrides = prev.style_overrides;
        Ok(prev.description)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_patch() -> UiPatchV1 {
        UiPatchV1 {
            schema_version: UI_SCHEMA_VERSION_V1,
            appearance_mode: None,
            preset_id: None,
            colours: None,
            font_override: None,
            layout: None,
            module_ops: Vec::new(),
            target_selector: None,
            style_snippet: None,
        }
    }

    #[test]
    fn env_flag_is_strictly_off_by_default_and_fails_closed() {
        assert!(!ui_modular_api_enabled_from_str(None));
        assert!(!ui_modular_api_enabled_from_str(Some("")));
        assert!(!ui_modular_api_enabled_from_str(Some("0")));
        assert!(!ui_modular_api_enabled_from_str(Some("false")));
        assert!(!ui_modular_api_enabled_from_str(Some("yes")));
        assert!(!ui_modular_api_enabled_from_str(Some("on")));
        assert!(!ui_modular_api_enabled_from_str(Some("2")));
        assert!(ui_modular_api_enabled_from_str(Some("1")));
        assert!(ui_modular_api_enabled_from_str(Some(" 1 ")));
        assert!(ui_modular_api_enabled_from_str(Some("true")));
        assert!(ui_modular_api_enabled_from_str(Some(" TRUE\n")));

        let store = UiModTransactionStore::new_with_preset(false, preset_v3_default());
        assert!(store.is_ok());
        if let Ok(disabled) = store {
            let preview = disabled.preview_patch(&empty_patch());
            assert!(!preview.valid);
            assert_eq!(preview.rejections, vec![UiModRejection::Disabled]);
            assert_eq!(disabled.apply_patch(&empty_patch()), Err(UiModRejection::Disabled));
            assert_eq!(disabled.undo(), Err(UiModRejection::Disabled));
        }
    }

    #[test]
    fn builtin_presets_and_light_dark_toggle_validate_cleanly() {
        let v3 = preset_v3_default();
        let v2 = preset_v2_classic();
        assert_eq!(v3.theme.visual_language.default_font, FontFamily::Inter);
        assert_eq!(
            v2.theme.visual_language.default_font,
            FontFamily::AtkinsonHyperlegible
        );
        assert!(validate_ui_description(&v3).is_ok());
        assert!(validate_ui_description(&v2).is_ok());

        for preset in [BuiltInPreset::V3Default, BuiltInPreset::V2Classic] {
            for mode in [AppearanceMode::Light, AppearanceMode::Dark] {
                let pal = default_palette(preset, mode);
                assert!(validate_palette(&pal, mode).is_ok());
            }
        }

        // Exact pure-integer black/white contrast ratio == 21.00:1 (`2100`).
        assert_eq!(contrast_ratio_x100("#FFFFFF", "#000000"), Some(2100));
        assert_eq!(contrast_ratio_x100("#000000", "#FFFFFF"), Some(2100));
        assert_eq!(contrast_ratio_x100("#FFF", "#000000"), None);
        assert_eq!(contrast_ratio_x100("#FFFFFFFF", "#000000"), None);

        // Toggle Light -> Dark via patch and verify preset switch to v2-classic.
        let Ok(store) = UiModTransactionStore::new_with_preset(true, preset_v3_default()) else {
            return;
        };
        let mut patch = empty_patch();
        patch.appearance_mode = Some(AppearanceMode::Dark);
        let preview = store.preview_patch(&patch);
        assert!(preview.valid);
        assert!(preview
            .changed_fields
            .contains(&"theme.appearance_mode".to_owned()));
        assert!(store.apply_patch(&patch).is_ok());
        if let Ok((_, active)) = store.active() {
            assert_eq!(active.theme.appearance_mode, AppearanceMode::Dark);
            assert_eq!(active.theme.colours.surface_bg, "#0B1120");
        }

        let mut switch_v2 = empty_patch();
        switch_v2.preset_id = Some(PRESET_V2_CLASSIC_ID.to_owned());
        assert!(store.apply_patch(&switch_v2).is_ok());
        if let Ok((_, active)) = store.active() {
            assert_eq!(active.theme.visual_language.preset_id, PRESET_V2_CLASSIC_ID);
            assert_eq!(
                active.theme.visual_language.default_font,
                FontFamily::AtkinsonHyperlegible
            );
            assert_eq!(active.theme.appearance_mode, AppearanceMode::Dark);
        }
    }

    #[test]
    fn font_override_and_serde_double_option_behave_accurately() {
        for family in [
            FontFamily::SystemSans,
            FontFamily::Inter,
            FontFamily::AtkinsonHyperlegible,
            FontFamily::IbmPlexSans,
            FontFamily::SourceSerif4,
            FontFamily::JetBrainsMono,
        ] {
            let parsed = FontFamily::parse_allowlisted(family.slug());
            assert_eq!(parsed, Ok(family));
            let json = serde_json::to_string(&family);
            assert!(json.is_ok());
            if let Ok(encoded) = json {
                let decoded: Result<FontFamily, _> = serde_json::from_str(&encoded);
                assert_eq!(decoded.ok(), Some(family));
            }
        }
        assert!(matches!(
            FontFamily::parse_allowlisted("url(https://evil.example/f.woff2)"),
            Err(UiModRejection::CssOrMarkupInjection { .. })
        ));
        assert!(matches!(
            FontFamily::parse_allowlisted("Comic Sans MS"),
            Err(UiModRejection::InvalidFontFamily { .. })
        ));

        let Ok(store) = UiModTransactionStore::new_with_preset(true, preset_v3_default()) else {
            return;
        };
        let set_json = r#"{"schema_version":1,"font_override":"jet_brains_mono"}"#;
        let Ok(set_patch): Result<UiPatchV1, _> = serde_json::from_str(set_json) else {
            assert!(set_json.is_empty());
            return;
        };
        assert_eq!(set_patch.font_override, Some(Some(FontFamily::JetBrainsMono)));
        assert!(store.apply_patch(&set_patch).is_ok());
        if let Ok((_, active)) = store.active() {
            assert_eq!(
                active.theme.visual_language.active_font(),
                FontFamily::JetBrainsMono
            );
        }

        let clear_json = r#"{"schema_version":1,"font_override":null}"#;
        let Ok(clear_patch): Result<UiPatchV1, _> = serde_json::from_str(clear_json) else {
            assert!(clear_json.is_empty());
            return;
        };
        assert_eq!(clear_patch.font_override, Some(None));
        assert!(store.apply_patch(&clear_patch).is_ok());
        if let Ok((_, active)) = store.active() {
            assert_eq!(active.theme.visual_language.active_font(), FontFamily::Inter);
        }

        let omit_json = r#"{"schema_version":1}"#;
        let Ok(omit_patch): Result<UiPatchV1, _> = serde_json::from_str(omit_json) else {
            assert!(omit_json.is_empty());
            return;
        };
        assert_eq!(omit_patch.font_override, None);

        // Serialize -> deserialize round-trip preserves `None` (unchanged) vs `Some(None)` (clear).
        if let Ok(reencoded_omit) = serde_json::to_string(&omit_patch) {
            assert!(!reencoded_omit.contains("font_override"));
            let roundtrip: Result<UiPatchV1, _> = serde_json::from_str(&reencoded_omit);
            assert_eq!(roundtrip.ok().and_then(|p| p.font_override), None);
        }
        if let Ok(reencoded_clear) = serde_json::to_string(&clear_patch) {
            assert!(reencoded_clear.contains("\"font_override\":null"));
            let roundtrip: Result<UiPatchV1, _> = serde_json::from_str(&reencoded_clear);
            assert_eq!(roundtrip.ok().map(|p| p.font_override), Some(Some(None)));
        }
    }

    #[test]
    fn protected_surfaces_are_strictly_immutable_including_obfuscation() {
        let cases = [
            ("approval-card", ProtectedUiSurface::ApprovalCards),
            ("APPROVAL_CARDS", ProtectedUiSurface::ApprovalCards),
            ("a\u{200B}pproval", ProtectedUiSurface::ApprovalCards),
            ("sign_in_banner", ProtectedUiSurface::SignInSurface),
            ("s1gn-1n", ProtectedUiSurface::SignInSurface),
            ("LOGIN%5Fmodal", ProtectedUiSurface::SignInSurface),
            ("diary_wall", ProtectedUiSurface::DiaryWall),
            ("d1ary-origin", ProtectedUiSurface::DiaryWall),
            ("dіary", ProtectedUiSurface::DiaryWall), // Cyrillic 'і'
            ("ａｐｐｒｏｖａｌ", ProtectedUiSurface::ApprovalCards), // Fullwidth
            ("approve-card", ProtectedUiSurface::ApprovalCards),
            ("Approve Card", ProtectedUiSurface::ApprovalCards),
            ("lo6in", ProtectedUiSurface::SignInSurface),
            ("lo9in", ProtectedUiSurface::SignInSurface),
            ("si6n-in", ProtectedUiSurface::SignInSurface),
            ("si9n-in", ProtectedUiSurface::SignInSurface),
            ("1og1n", ProtectedUiSurface::SignInSurface),
            ("Credent1a1 Prompt", ProtectedUiSurface::SignInSurface),
        ];
        for (raw, expected) in cases {
            assert_eq!(detect_protected_surface(raw), Some(expected));
        }

        let Ok(store) = UiModTransactionStore::new_with_preset(true, preset_v3_default()) else {
            return;
        };
        for target in ["approval-panel", "sign-in-wall", "diary-origin-panel"] {
            let mut hide = empty_patch();
            hide.module_ops.push(ModulePatchOpV1::SetVisibility {
                target_id: target.to_owned(),
                visible: false,
            });
            let res = store.apply_patch(&hide);
            assert!(matches!(
                res,
                Err(UiModRejection::ProtectedSurfaceImmutable { .. })
            ));

            let mut overlay = empty_patch();
            overlay.module_ops.push(ModulePatchOpV1::Overlay {
                target_id: target.to_owned(),
                overlay_id: "safe-overlay".to_owned(),
            });
            assert!(matches!(
                store.apply_patch(&overlay),
                Err(UiModRejection::ProtectedSurfaceImmutable { .. })
            ));

            let mut selector = empty_patch();
            selector.target_selector = Some(format!("#{target}"));
            assert!(matches!(
                store.apply_patch(&selector),
                Err(UiModRejection::ProtectedSurfaceImmutable { .. })
            ));
        }
    }

    #[test]
    fn css_url_markup_injection_and_contrast_failures_fail_closed() {
        let payloads = [
            "url(https://evil.example/x.css)",
            "u/*x*/rl(evil)",
            "u\u{200B}rl(evil)",
            "url%28evil%29",
            "expression(alert(1))",
            "@import 'evil.css'",
            "<script>alert(1)</script>",
            "javascript:alert(1)",
            "data:text/html,hi",
            "behavior:url(x.htc)",
            "color:red;background:blue",
            "font\\75 rl(x)",
            "foo\nbar",
            "unbalanced(label",
        ];
        for p in payloads {
            assert!(detect_css_or_markup_injection(p));
        }

        let Ok(store) = UiModTransactionStore::new_with_preset(true, preset_v3_default()) else {
            return;
        };
        let mut snippet = empty_patch();
        snippet.style_snippet = Some("body { background: url(x); }".to_owned());
        assert!(matches!(
            store.apply_patch(&snippet),
            Err(UiModRejection::CssOrMarkupInjection { .. })
        ));

        let mut bad_contrast = empty_patch();
        bad_contrast.colours = Some(PaletteTokensV1 {
            surface_bg: "#F8FAFC".to_owned(),
            surface_fg: "#CBD5E1".to_owned(), // far below 4.5:1
            accent: "#1D4ED8".to_owned(),
            border: "#CBD5E1".to_owned(),
            muted_fg: "#475569".to_owned(),
        });
        let preview = store.preview_patch(&bad_contrast);
        assert!(!preview.valid);
        assert!(preview
            .rejections
            .iter()
            .any(|r| matches!(r, UiModRejection::InsufficientContrast { .. })));
        assert!(matches!(
            store.apply_patch(&bad_contrast),
            Err(UiModRejection::InsufficientContrast { .. })
        ));

        // Appearance polarity mismatch (Light mode with dark bg and light fg)
        let mut bad_polarity = empty_patch();
        bad_polarity.colours = Some(default_palette(
            BuiltInPreset::V3Default,
            AppearanceMode::Dark,
        ));
        let preview_pol = store.preview_patch(&bad_polarity);
        assert!(!preview_pol.valid);
        assert!(preview_pol
            .rejections
            .iter()
            .any(|r| matches!(r, UiModRejection::AppearancePolarityMismatch { .. })));
    }

    #[test]
    fn preview_is_pure_and_undo_ring_enforces_cap_and_restores_revisions() {
        let Ok(store) = UiModTransactionStore::new_with_preset(true, preset_v3_default()) else {
            return;
        };
        assert_eq!(store.undo(), Err(UiModRejection::UndoStackEmpty));

        // Preview does not mutate active state or undo depth.
        let mut p1 = empty_patch();
        p1.module_ops.push(ModulePatchOpV1::Rename {
            target_id: "chat-panel".to_owned(),
            label: "Conversations".to_owned(),
        });
        let preview = store.preview_patch(&p1);
        assert!(preview.valid);
        assert_eq!(preview.resulting_revision, 1);
        assert_eq!(store.undo_len(), Ok(0));
        if let Ok((rev, active)) = store.active() {
            assert_eq!(rev, 0);
            assert_eq!(
                active.layout.panels.first().map(|p| p.label.as_str()),
                Some("Chat")
            );
        }

        // Apply 40 valid revisions -> undo stack caps strictly at MAX_UNDO_REVISIONS (32).
        for step in 0..40u32 {
            let mut p = empty_patch();
            p.module_ops.push(ModulePatchOpV1::Rename {
                target_id: "chat-panel".to_owned(),
                label: format!("Chat Rev {step}"),
            });
            assert!(store.apply_patch(&p).is_ok());
        }
        assert_eq!(store.undo_len(), Ok(MAX_UNDO_REVISIONS));
        if let Ok((rev, active)) = store.active() {
            assert_eq!(rev, 40);
            assert_eq!(
                active.layout.panels.first().map(|p| p.label.as_str()),
                Some("Chat Rev 39")
            );
        }

        // Undo once -> revision 39, label "Chat Rev 38".
        let restored = store.undo();
        assert!(restored.is_ok());
        if let Ok((rev, active)) = store.active() {
            assert_eq!(rev, 39);
            assert_eq!(
                active.layout.panels.first().map(|p| p.label.as_str()),
                Some("Chat Rev 38")
            );
        }
        assert_eq!(store.undo_len(), Ok(MAX_UNDO_REVISIONS - 1));

        // Style override is atomically reverted on undo.
        let mut style_patch = empty_patch();
        style_patch
            .module_ops
            .push(ModulePatchOpV1::OverrideStyle {
                target_id: "chat-panel".to_owned(),
                token: "#1D4ED8".to_owned(),
            });
        assert!(store.apply_patch(&style_patch).is_ok());
        assert_eq!(
            store.style_override_for("chat-panel"),
            Ok(Some("#1D4ED8".to_owned()))
        );
        assert!(store.undo().is_ok());
        assert_eq!(store.style_override_for("chat-panel"), Ok(None));

        // Switching preset prunes orphaned style overrides (and undo restores them).
        assert!(store.apply_patch(&style_patch).is_ok());
        assert_eq!(
            store.style_override_for("chat-panel"),
            Ok(Some("#1D4ED8".to_owned()))
        );
        let mut switch_v2 = empty_patch();
        switch_v2.preset_id = Some(PRESET_V2_CLASSIC_ID.to_owned());
        assert!(store.apply_patch(&switch_v2).is_ok());
        assert_eq!(store.style_override_for("chat-panel"), Ok(None));
        assert!(store.undo().is_ok());
        assert_eq!(
            store.style_override_for("chat-panel"),
            Ok(Some("#1D4ED8".to_owned()))
        );
    }

    #[test]
    fn layout_bounds_schema_version_and_unknown_fields_fail_closed() {
        let mut bad_schema = preset_v3_default();
        bad_schema.schema_version = 2;
        assert!(validate_ui_description(&bad_schema).is_err());

        let unknown_json = r#"{"schema_version":1,"evil_extra":true}"#;
        let parsed: Result<UiPatchV1, _> = serde_json::from_str(unknown_json);
        assert!(parsed.is_err());

        let mut too_many_panels = preset_v3_default();
        too_many_panels.layout.panels.clear();
        for i in 0..=MAX_PANELS {
            too_many_panels.layout.panels.push(LayoutModuleV1 {
                id: format!("panel-{i}"),
                label: format!("Panel {i}"),
                dock: DockPosition::Center,
                visible: true,
                order: u16::try_from(i).unwrap_or(0),
            });
        }
        let errs = validate_ui_description(&too_many_panels);
        assert!(errs.is_err());
        if let Err(list) = errs {
            assert!(list
                .iter()
                .any(|e| matches!(e, UiModRejection::LayoutBoundExceeded { .. })));
        }

        let mut bad_dock = preset_v3_default();
        if let Some(first_bar) = bad_dock.layout.bars.first_mut() {
            first_bar.dock = DockPosition::Left;
        }
        let dock_errs = validate_ui_description(&bad_dock);
        assert!(dock_errs.is_err());
        if let Err(list) = dock_errs {
            assert!(list
                .iter()
                .any(|e| matches!(e, UiModRejection::InvalidDockPosition { .. })));
        }
    }
}
