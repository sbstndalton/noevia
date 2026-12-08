//! What a repo says about a model before its weights are on disk: base model, shape, preset values.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod common;

use common::Card;
use model_card_settings::{base_model, model_shape, ModelShape, MAX_CARD_BYTES, MAX_JSON_BYTES};

#[test]
fn the_base_model_is_read_from_front_matter_only_when_it_is_a_repo_id() {
    for (readme, want) in [
        ("---\nbase_model: qa-org/base\n---\n", Some("qa-org/base")),
        (
            "---\r\nbase_model: \"qa-org/base\"\r\n---\r\n",
            Some("qa-org/base"),
        ),
        (
            "---\nbase_model:\n  - qa-org/base\n  - qa-org/other\n---\n",
            Some("qa-org/base"),
        ),
        (
            "---\nbase_model: [qa-org/base, qa-org/other]\n---\n",
            Some("qa-org/base"),
        ),
        (
            "---\nbase_model: https://huggingface.co/qa-org/base\n---\n",
            Some("qa-org/base"),
        ),
        (
            "---\nbase_model: https://elsewhere.invalid/qa-org/base\n---\n",
            None,
        ),
        ("---\nbase_model: ../../etc\n---\n", None),
        ("---\nbase_model: qa-org/a/b\n---\n", None),
        ("---\nlicense: mit\n---\nbase_model: qa-org/base\n", None),
        ("base_model: qa-org/base\n", None),
    ] {
        assert_eq!(base_model(readme.as_bytes()).as_deref(), want, "{readme:?}");
    }
    let mut huge = b"---\nbase_model: qa-org/base\n---\n".to_vec();
    huge.resize(MAX_CARD_BYTES + 1, b' ');
    assert_eq!(base_model(&huge), None);
}

#[test]
fn the_shape_comes_from_the_config_or_its_text_section() {
    let flat = br#"{"model_type":"synthetic_moe","max_position_embeddings":8192,"hidden_size":1024,
        "num_hidden_layers":24,"num_attention_heads":16,"num_key_value_heads":4,"head_dim":64,
        "num_local_experts":8,"num_experts_per_tok":2}"#;
    assert_eq!(
        model_shape(flat),
        Some(ModelShape {
            architecture: "synthetic_moe".into(),
            context_length: 8192,
            embedding_length: 1024,
            block_count: 24,
            head_count: 16,
            head_count_kv: 4,
            head_length: 64,
            expert_count: 8,
            expert_used_count: 2,
            nextn_predict_layers: 0,
        })
    );
    let nested = br#"{"model_type":"vision","text_config":{"num_hidden_layers":12}}"#;
    assert_eq!(model_shape(nested).map(|s| s.block_count), Some(12));
    for bad in [
        &b"[]"[..],
        b"not json",
        br#"{"hidden_size":8}"#,
        br#"{"num_hidden_layers":99999999999}"#,
    ] {
        assert_eq!(model_shape(bad), None);
    }
    let mut huge = flat.to_vec();
    huge.resize(MAX_JSON_BYTES + 1, b' ');
    assert_eq!(model_shape(&huge), None);
}

#[test]
fn preset_values_are_the_cards_recommendation_and_nothing_for_a_silent_card() {
    let silent = Card {
        readme: Some(b"# Nothing to say\n".to_vec()),
        ..Card::default()
    };
    assert!(silent.parse().preset_values().is_empty());
    assert_eq!(silent.parse().context_cap(), None);

    let settings = Card::load("thinking-presence0").parse();
    let preset = settings.preset_values();
    let get = |key: &str| {
        preset
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.as_str())
    };
    let r = settings.recommended();
    assert_eq!(get("top-k"), Some(r.top_k.to_string().as_str()));
    assert!(get("temp").is_some() && get("top-p").is_some() && get("min-p").is_some());
    assert_eq!(
        get("chat-template-kwargs"),
        Some(format!("{{\"enable_thinking\":{}}}", r.reasoning).as_str())
    );
    assert!(settings.context_cap().is_some_and(|n| n > 0));
    // Never a context or a placement key: those are the planner's.
    assert!(preset
        .iter()
        .all(|(k, _)| !matches!(*k, "ctx-size" | "n-gpu-layers")));
}
