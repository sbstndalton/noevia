//! Provider driver registry (`GET /api/providers/drivers`, behind `aiProviders`).
//!
//! All driver definitions live in one `const` table (`DRIVERS`). Vendor names appear only as
//! display labels; no model names appear anywhere in driver logic.

use js_json::JValue;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Secret,
    Url,
    Int,
}

impl FieldKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            FieldKind::Text => "text",
            FieldKind::Secret => "secret",
            FieldKind::Url => "url",
            FieldKind::Int => "int",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: FieldKind,
    pub required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    pub featured: bool,
    pub default_base_url: Option<&'static str>,
    pub default_port: Option<u16>,
    pub key_required: bool,
    pub fields: &'static [FieldSpec],
}

const CLOUD_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        key: "label",
        label: "Display name",
        kind: FieldKind::Text,
        required: true,
    },
    FieldSpec {
        key: "baseUrl",
        label: "Base URL",
        kind: FieldKind::Url,
        required: true,
    },
    FieldSpec {
        key: "apiKey",
        label: "API key",
        kind: FieldKind::Secret,
        required: true,
    },
    FieldSpec {
        key: "defaultModel",
        label: "Default model",
        kind: FieldKind::Text,
        required: false,
    },
    FieldSpec {
        key: "contextTokens",
        label: "Context window (tokens)",
        kind: FieldKind::Int,
        required: false,
    },
];

const COMPAT_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        key: "label",
        label: "Display name",
        kind: FieldKind::Text,
        required: true,
    },
    FieldSpec {
        key: "baseUrl",
        label: "Base URL",
        kind: FieldKind::Url,
        required: true,
    },
    FieldSpec {
        key: "apiKey",
        label: "API key",
        kind: FieldKind::Secret,
        required: false,
    },
    FieldSpec {
        key: "defaultModel",
        label: "Default model",
        kind: FieldKind::Text,
        required: false,
    },
    FieldSpec {
        key: "contextTokens",
        label: "Context window (tokens)",
        kind: FieldKind::Int,
        required: false,
    },
];

const ENGINE_FIELDS: &[FieldSpec] = &[FieldSpec {
    key: "machineId",
    label: "Machine",
    kind: FieldKind::Text,
    required: false,
}];

pub const DRIVERS: &[DriverSpec] = &[
    DriverSpec {
        id: "noevia-engine",
        label: "Noevia engine",
        icon: "cpu",
        featured: true,
        default_base_url: None,
        default_port: None,
        key_required: false,
        fields: ENGINE_FIELDS,
    },
    DriverSpec {
        id: "chatgpt",
        label: "ChatGPT",
        icon: "chatgpt",
        featured: true,
        default_base_url: None,
        default_port: None,
        key_required: false,
        fields: &[],
    },
    DriverSpec {
        id: "anthropic",
        label: "Anthropic",
        icon: "anthropic",
        featured: true,
        default_base_url: Some("https://api.anthropic.com/v1"),
        default_port: None,
        key_required: true,
        fields: CLOUD_FIELDS,
    },
    DriverSpec {
        id: "openai",
        label: "OpenAI",
        icon: "openai",
        featured: true,
        default_base_url: Some("https://api.openai.com/v1"),
        default_port: None,
        key_required: true,
        fields: CLOUD_FIELDS,
    },
    DriverSpec {
        id: "gemini",
        label: "Gemini",
        icon: "gemini",
        featured: true,
        default_base_url: Some("https://generativelanguage.googleapis.com/v1beta/openai"),
        default_port: None,
        key_required: true,
        fields: CLOUD_FIELDS,
    },
    DriverSpec {
        id: "openrouter",
        label: "OpenRouter",
        icon: "openrouter",
        featured: true,
        default_base_url: Some("https://openrouter.ai/api/v1"),
        default_port: None,
        key_required: true,
        fields: CLOUD_FIELDS,
    },
    DriverSpec {
        id: "openai-compatible",
        label: "OpenAI-compatible",
        icon: "plug",
        featured: true,
        default_base_url: None,
        default_port: None,
        key_required: false,
        fields: COMPAT_FIELDS,
    },
    DriverSpec {
        id: "unsloth-studio",
        label: "Unsloth Studio",
        icon: "server",
        featured: false,
        default_base_url: None,
        default_port: Some(8888),
        key_required: false,
        fields: COMPAT_FIELDS,
    },
    DriverSpec {
        id: "ollama",
        label: "Ollama",
        icon: "server",
        featured: false,
        default_base_url: None,
        default_port: Some(11434),
        key_required: false,
        fields: COMPAT_FIELDS,
    },
    DriverSpec {
        id: "lm-studio",
        label: "LM Studio",
        icon: "server",
        featured: false,
        default_base_url: None,
        default_port: Some(1234),
        key_required: false,
        fields: COMPAT_FIELDS,
    },
    DriverSpec {
        id: "vllm",
        label: "vLLM",
        icon: "server",
        featured: false,
        default_base_url: None,
        default_port: Some(8000),
        key_required: false,
        fields: COMPAT_FIELDS,
    },
];

pub fn find(id: &str) -> Option<&'static DriverSpec> {
    DRIVERS.iter().find(|d| d.id == id)
}

pub fn is_known(id: &str) -> bool {
    find(id).is_some()
}

pub fn is_cloud(id: &str) -> bool {
    matches!(
        id,
        "chatgpt" | "anthropic" | "openai" | "gemini" | "openrouter"
    )
}

/// Infer a row's driver at read time when no `driver` field is stored on disk.
pub fn infer_driver(is_default: bool, is_chatgpt: bool) -> &'static str {
    if is_chatgpt {
        "chatgpt"
    } else if is_default {
        "noevia-engine"
    } else {
        "openai-compatible"
    }
}

pub fn to_json() -> JValue {
    let drivers = DRIVERS
        .iter()
        .map(|d| {
            let fields = d
                .fields
                .iter()
                .map(|f| {
                    JValue::obj([
                        ("key", JValue::Str(f.key.into())),
                        ("label", JValue::Str(f.label.into())),
                        ("kind", JValue::Str(f.kind.as_str().into())),
                        ("required", JValue::Bool(f.required)),
                    ])
                })
                .collect();
            let default_base_url = match d.default_base_url {
                Some(u) => JValue::Str(u.into()),
                None => JValue::Null,
            };
            let default_port = match d.default_port {
                Some(p) => JValue::Num(f64::from(p)),
                None => JValue::Null,
            };
            JValue::obj([
                ("id", JValue::Str(d.id.into())),
                ("label", JValue::Str(d.label.into())),
                ("icon", JValue::Str(d.icon.into())),
                ("featured", JValue::Bool(d.featured)),
                ("defaultBaseUrl", default_base_url),
                ("defaultPort", default_port),
                ("fields", JValue::Arr(fields)),
                ("keyRequired", JValue::Bool(d.key_required)),
            ])
        })
        .collect();
    JValue::obj([("drivers", JValue::Arr(drivers))])
}
