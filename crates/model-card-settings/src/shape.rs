//! What a repo says about a model before its weights are on disk: the base model a quant repo was
//! made from (README front matter), the shape in `config.json` (for sizing), and the card's
//! recommendation as preset values.

use crate::{CardSettings, ThinkingToggle, MAX_CARD_BYTES, MAX_JSON_BYTES};
use serde::Serialize;
use serde_json::{Map, Value};

/// Largest layer, head, expert or dimension figure accepted from a config.
const MAX_SHAPE: u64 = 16_777_216;

/// A model's shape from `config.json`; 0 where the file does not say.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelShape {
    pub architecture: String,
    pub context_length: u64,
    pub embedding_length: u64,
    pub block_count: u64,
    pub head_count: u64,
    pub head_count_kv: u64,
    pub head_length: u64,
    pub expert_count: u64,
    pub expert_used_count: u64,
    pub nextn_predict_layers: u64,
}

/// The value at the first of `keys` in the top object or in `text_config`.
fn number(obj: &Map<String, Value>, keys: &[&str]) -> u64 {
    let nested = obj.get("text_config").and_then(Value::as_object);
    keys.iter()
        .find_map(|k| {
            obj.get(*k)
                .or_else(|| nested.and_then(|t| t.get(*k)))
                .and_then(Value::as_u64)
        })
        .filter(|n| *n <= MAX_SHAPE)
        .unwrap_or(0)
}

/// The shape in a `config.json`, or `None` when it is too large, not an object or names no layers.
pub fn model_shape(config: &[u8]) -> Option<ModelShape> {
    if config.len() > MAX_JSON_BYTES {
        return None;
    }
    let value: Value = serde_json::from_slice(config).ok()?;
    let obj = value.as_object()?;
    let shape = ModelShape {
        architecture: obj
            .get("model_type")
            .and_then(Value::as_str)
            .filter(|s| {
                s.len() <= 64
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            })
            .unwrap_or_default()
            .to_owned(),
        context_length: number(obj, &["max_position_embeddings", "n_positions"]),
        embedding_length: number(obj, &["hidden_size", "n_embd", "d_model"]),
        block_count: number(obj, &["num_hidden_layers", "n_layer", "num_layers"]),
        head_count: number(obj, &["num_attention_heads", "n_head"]),
        head_count_kv: number(obj, &["num_key_value_heads"]),
        head_length: number(obj, &["head_dim"]),
        expert_count: number(
            obj,
            &[
                "num_experts",
                "num_local_experts",
                "n_routed_experts",
                "moe_num_experts",
            ],
        ),
        expert_used_count: number(obj, &["num_experts_per_tok"]),
        nextn_predict_layers: number(obj, &["num_nextn_predict_layers"]),
    };
    (shape.block_count > 0).then_some(shape)
}

fn repo_id(text: &str) -> Option<String> {
    let id = text.trim().trim_matches(['"', '\'']);
    let id = id.strip_prefix("https://huggingface.co/").unwrap_or(id);
    let mut parts = id.split('/');
    let (owner, name, rest) = (parts.next()?, parts.next()?, parts.next());
    let ok = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    (rest.is_none() && id.len() <= 200 && ok(owner) && ok(name)).then(|| id.to_owned())
}

/// The first `base_model` of a README's front matter (a plain value, a `[a, b]` list or a `- a`
/// list). Only a well-formed `owner/name` is returned.
pub fn base_model(readme: &[u8]) -> Option<String> {
    if readme.len() > MAX_CARD_BYTES {
        return None;
    }
    let text = std::str::from_utf8(readme).ok()?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let mut lines = rest
        .lines()
        .take_while(|l| *l != "---" && *l != "...")
        .skip_while(|l| !l.starts_with("base_model:"));
    let value = lines.next()?.strip_prefix("base_model:")?.trim();
    if value.is_empty() {
        return lines
            .next()?
            .trim_start()
            .strip_prefix("- ")
            .and_then(repo_id);
    }
    let first = value
        .strip_prefix('[')
        .and_then(|v| v.split([',', ']']).next())
        .unwrap_or(value);
    repo_id(first)
}

fn plain(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() {
        "0".to_owned()
    } else {
        s.to_owned()
    }
}

impl CardSettings {
    /// The card's recommended sampling and thinking switch as llama.cpp preset values. Nothing is
    /// returned for a card that gives no sampling and no switch: the engine's defaults stay. The
    /// context is not here ([`CardSettings::context_cap`] bounds whatever the placement picks).
    pub fn preset_values(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        if !self.modes.is_empty() {
            let r = self.recommended();
            if let Some(t) = r.temperature {
                out.push(("temp", plain(t)));
            }
            out.push(("top-p", plain(r.top_p)));
            out.push(("top-k", r.top_k.to_string()));
            out.push(("min-p", plain(r.min_p)));
            if let Some(p) = r.presence_penalty {
                out.push(("presence-penalty", plain(p)));
            }
            if let Some(p) = r.repeat_penalty {
                out.push(("repeat-penalty", plain(p)));
            }
        }
        if self.thinking_toggle.as_ref().map(|f| f.value)
            == Some(ThinkingToggle::EnableThinkingKwarg)
        {
            out.push((
                "chat-template-kwargs",
                format!("{{\"enable_thinking\":{}}}", self.recommended().reasoning),
            ));
        }
        out
    }

    /// The largest context the model's own files declare.
    pub fn context_cap(&self) -> Option<u64> {
        self.max_context
            .as_ref()
            .or(self.native_context.as_ref())
            .map(|f| f.value)
            .filter(|n| *n > 0)
    }
}
