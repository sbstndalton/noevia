//! Which served models may answer a chat (sbstndalton/noevia#3516): decided by what each model is
//! assigned to and by how the router started it, never by the model's name or its file's name.
//!
//! A served model is not a chat model when
//! - `models.roles.json` beside `models.ini` gives its section an explicit role other than `chat`
//!   (`system-routing` is the system-one / decision role);
//! - it is the model a non-chat service is assigned: the embedding service (its environment and
//!   `embedding-config.json`), the reranker (the deployment's environment and the saved reranker
//!   settings), or the decision and sensitivity services (their saved settings and environment);
//! - the router started it with an embedding or reranking flag (`--embedding(s)`, `--rerank(ing)`:
//!   its labels).
//!
//! The router's own listing carries no embedding or pooling field (a loaded embedding model is
//! listed with `output_modalities: ["text"]`), so its launch flags are the only model metadata it
//! gives; the GGUF files are readable by this front only where the models directory is mounted
//! beside it. The assignments are what the rest of the app already uses to send work to a model.

use crate::decision_state::{DecisionEnv, DecisionState};
use crate::App;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// The explicit section role that marks a chat model; every other explicit role is not one.
pub const CHAT_ROLE: &str = "chat";

/// The model names assigned to a non-chat service (trimmed).
#[derive(Debug, Clone, Default)]
pub struct Assigned {
    non_chat: HashSet<String>,
}

impl Assigned {
    /// The given names (trimmed; empty ones are skipped).
    pub fn of<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Assigned {
            non_chat: names
                .into_iter()
                .map(|n| n.as_ref().trim().to_owned())
                .filter(|n| !n.is_empty())
                .collect(),
        }
    }

    /// Whether `name` is the model of a non-chat service.
    pub fn is_non_chat(&self, name: &str) -> bool {
        self.non_chat.contains(name.trim())
    }

    /// The current assignments. Blocking (a settings file and one store read): run it on the
    /// blocking pool. A store that cannot be read leaves the embedding service's environment.
    pub fn read(app: &App) -> Self {
        let mut names: HashSet<String> = app
            .config
            .data_dir
            .as_deref()
            .and_then(|dir| crate::auto_roles_routes::sidecar_names_native(app, dir).ok())
            .unwrap_or_else(|| {
                app.config
                    .embedding_admin
                    .sidecar_env_names()
                    .into_iter()
                    .collect()
            });
        if let Ok(store) = app.identity.store_blocking() {
            let state = DecisionState::new(DecisionEnv::from_lookup(&|k| std::env::var(k).ok()));
            if let Ok(described) = store.read(|r| state.describe(r)) {
                for service in ["decision", "sensitivity"] {
                    if let Some(model) = described.get(service).get("model").as_str() {
                        names.insert(model.to_owned());
                    }
                }
            }
        }
        Assigned::of(names)
    }
}

/// [`Assigned::read`] on the blocking pool (none when the task fails).
pub async fn assigned(app: &Arc<App>) -> Assigned {
    let app = Arc::clone(app);
    tokio::task::spawn_blocking(move || Assigned::read(&app))
        .await
        .unwrap_or_default()
}

/// A label the router's launch flags give a model that returns vectors or scores.
pub fn is_non_chat_label(label: &str) -> bool {
    matches!(
        label.to_ascii_lowercase().as_str(),
        "embedding" | "embeddings" | "rerank" | "reranking" | "reranker"
    )
}

/// Whether the served model `name` can answer a chat prompt: no explicit non-chat section role, not
/// a non-chat service's model, and no embedding or reranking launch label. The name itself decides
/// nothing.
pub fn is_chat_model(
    section_roles: &HashMap<String, String>,
    assigned: &Assigned,
    name: &str,
    labels: &[String],
) -> bool {
    let key = name.trim();
    if key.is_empty() {
        return false;
    }
    if section_roles
        .get(key)
        .is_some_and(|role| role.as_str() != CHAT_ROLE)
    {
        return false;
    }
    !assigned.is_non_chat(key) && !labels.iter().any(|l| is_non_chat_label(l))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn roles_and_assignments_decide_never_the_name() {
        let none = HashMap::new();
        let nobody = Assigned::default();
        let no_labels: [String; 0] = [];
        // A name says nothing: these are chat models until something assigns them otherwise.
        for name in [
            "syn-chat",
            "syn-embeddinggemma",
            "syn-bge-reranker",
            "syn-router",
        ] {
            assert!(is_chat_model(&none, &nobody, name, &no_labels), "{name}");
        }
        assert!(!is_chat_model(&none, &nobody, "", &no_labels));
        assert!(!is_chat_model(&none, &nobody, "  ", &no_labels));
        // The embedding/reranker/decision services' models.
        let assigned = Assigned::of([
            " syn-embeddinggemma ",
            "syn-bge-reranker",
            "",
            "syn-decider",
        ]);
        for name in [
            "syn-embeddinggemma",
            "syn-bge-reranker",
            "syn-decider",
            " syn-decider ",
        ] {
            assert!(!is_chat_model(&none, &assigned, name, &no_labels), "{name}");
        }
        assert!(is_chat_model(&none, &assigned, "syn-chat", &no_labels));
        // The router's launch labels.
        for label in ["embeddings", "Embedding", "reranking", "RERANK", "reranker"] {
            assert!(
                !is_chat_model(&none, &nobody, "syn-chat", &[label.to_owned()]),
                "{label}"
            );
        }
        assert!(is_chat_model(
            &none,
            &nobody,
            "syn-chat",
            &["vision".to_owned()]
        ));
        // Explicit section roles: any role but chat is not a chat model; chat does not override a
        // non-chat assignment.
        let roles = crate::model_kind::roles_of(
            r#"{"syn-router":" System-Routing ","syn-chat":"chat","syn-embeddinggemma":"chat","syn-other":"vectors"}"#,
        );
        assert!(!is_chat_model(&roles, &nobody, "syn-router", &no_labels));
        assert!(!is_chat_model(&roles, &nobody, "syn-other", &no_labels));
        assert!(is_chat_model(&roles, &nobody, "syn-chat", &no_labels));
        assert!(!is_chat_model(
            &roles,
            &assigned,
            "syn-embeddinggemma",
            &no_labels
        ));
    }
}
