//! The deployment's default provider row, the secret keys and a fresh seal nonce: the parts of the
//! provider routes (`rust-storage-reads`) that ungated modules also use (the chat framing deployment,
//! the project store's key rotation, secrets rotation). This module has no feature gate, so a
//! featureless build compiles (sbstndalton/noevia#3127, #3135); what only the provider routes read is
//! allowed to stay unused there.

use js_json::JValue;
use rand_core::{OsRng, RngCore};
use server_auth::secrets::SecretKeys;
use std::path::Path;
use zeroize::Zeroizing;

/// What core index.cjs reads from the environment for the default provider row.
pub(crate) struct Deployment {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) base_url: String,
    pub(crate) key: Zeroizing<String>,
    /// `MODEL_MANAGER_KIND`, as read (the engine capabilities match it exactly).
    pub(crate) kind: String,
    /// core `modelManager.enabled`: the kind (any case) is `lemonade` or `llamacpp`.
    #[cfg_attr(not(feature = "rust-storage-reads"), allow(dead_code))]
    pub(crate) manager_enabled: bool,
}

/// The deployment over any environment lookup (an empty value counts as unset, as `||` does in core).
pub(crate) fn deployment_from(lookup: impl Fn(&str) -> Option<String>) -> Deployment {
    let env = |k: &str| lookup(k).filter(|v| !v.is_empty());
    let kind = env("MODEL_MANAGER_KIND").unwrap_or_else(|| {
        if env("LEMONADE_BASE_URL").is_some() {
            "lemonade".into()
        } else {
            "none".into()
        }
    });
    Deployment {
        id: env("DEFAULT_PROVIDER_ID").unwrap_or_else(|| "default".into()),
        label: env("DEFAULT_PROVIDER_LABEL").unwrap_or_else(|| "Local inference".into()),
        base_url: env("INFERENCE_BASE_URL")
            .or_else(|| env("LEMONADE_BASE_URL"))
            .unwrap_or_else(|| "http://host.docker.internal:11434".into()),
        key: Zeroizing::new(
            env("INFERENCE_API_KEY")
                .or_else(|| env("LEMONADE_API_KEY"))
                .unwrap_or_default(),
        ),
        manager_enabled: matches!(kind.to_lowercase().as_str(), "lemonade" | "llamacpp"),
        kind,
    }
}

impl Deployment {
    /// The row core's workspace puts first in every view: `{ ...defaultProvider, shared: true }`.
    pub(crate) fn row(&self) -> JValue {
        let mut items = vec![
            ("id".to_string(), JValue::Str(self.id.clone())),
            ("label".to_string(), JValue::Str(self.label.clone())),
            ("baseUrl".to_string(), JValue::Str(self.base_url.clone())),
            ("apiKey".to_string(), JValue::Str(self.key.to_string())),
            ("shared".to_string(), JValue::Bool(true)),
        ];
        // core providers.cjs `engineCapabilities(kind)`.
        if self.kind == "llamacpp" {
            items.push((
                "capabilities".into(),
                JValue::obj([("jsonSchemaParam", JValue::Bool(true))]),
            ));
        }
        JValue::Obj(items)
    }
}

/// The deployment's default row as core's workspace puts it first in every merged view (with its key),
/// and the id core's `DEFAULT_PROVIDER_ID` names. `getProvider(DEFAULT_PROVIDER_ID)` always answers this
/// row: a shared or account row of that id is dropped from the view (`mergeProviders`).
pub(crate) fn default_row_from(lookup: impl Fn(&str) -> Option<String>) -> (String, JValue) {
    let dep = deployment_from(lookup);
    let row = dep.row();
    (dep.id, row)
}

#[cfg_attr(not(feature = "rust-storage-reads"), allow(dead_code))]
pub(crate) fn load_keys(data_dir: &Path) -> Option<SecretKeys> {
    let previous = std::env::var("SECRETS_KEY_PREVIOUS")
        .ok()
        .map(Zeroizing::new);
    server_auth::secrets::load_existing(data_dir, previous.as_deref().map(String::as_str)).ok()
}

#[cfg_attr(not(feature = "rust-storage-reads"), allow(dead_code))]
pub(crate) fn nonce() -> [u8; 12] {
    let mut out = [0u8; 12];
    OsRng.fill_bytes(&mut out);
    out
}
