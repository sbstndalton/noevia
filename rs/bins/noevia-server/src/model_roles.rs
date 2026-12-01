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

    /// The current assignments. Blocking (settings files, one store read, and the GGUF headers
    /// the cache has not seen): run it on the blocking pool. Every source is read on its own and
    /// whatever reads is kept, so a store or file that cannot be read never drops the names the
    /// others gave (it must not fail open: a model main refused by name would become a chat model).
    pub fn read(app: &App) -> Self {
        Self::read_with(app, DecisionEnv::from_lookup(&|k| std::env::var(k).ok()))
    }

    /// [`Assigned::read`] with the decision services' environment given.
    fn read_with(app: &App, decision_env: DecisionEnv) -> Self {
        let (mut names, _store_ok) =
            crate::auto_roles_routes::sidecar_names_partial(app, app.config.data_dir.as_deref());
        match app.identity.store_blocking() {
            Ok(store) => {
                let state = DecisionState::new(decision_env);
                if let Ok(described) = store.read(|r| state.describe(r)) {
                    for service in ["decision", "sensitivity"] {
                        if let Some(model) = described.get(service).get("model").as_str() {
                            names.insert(model.to_owned());
                        }
                    }
                }
            }
            Err(_) => {}
        }
        // What the model files say about themselves (cached; never a read per turn).
        names.extend(header_non_chat(&app.config.sizing).iter().cloned());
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

// ── What the model files say (sbstndalton/noevia#3516 part 1) ──────────────────────────────────

/// Encoder-only architectures: the file is an embedding model even where it declares no pooling.
const ENCODER_ARCHES: [&str; 8] = [
    "bert",
    "nomic-bert",
    "nomic-bert-moe",
    "jina-bert-v2",
    "jina-bert-v3",
    "modern-bert",
    "neo-bert",
    "gemma-embedding",
];

/// Whether a GGUF header's architecture and declared pooling type (`<arch>.pooling_type`: 1 mean,
/// 2 cls, 3 last, 4 rank) mark an embedding or reranking model. A chat model declares neither.
pub fn header_is_non_chat(arch: &str, pooling: Option<f64>) -> bool {
    matches!(pooling, Some(p) if (1.0..=4.0).contains(&p))
        || ENCODER_ARCHES.contains(&arch.trim().to_ascii_lowercase().as_str())
}

/// How long a cached answer is trusted before the files are stat'd again.
const RECHECK: std::time::Duration = std::time::Duration::from_secs(30);

type Sig = (Option<std::time::SystemTime>, u64);

struct FileEntry {
    sig: Sig,
    non_chat: bool,
}

struct SetEntry {
    sig: Sig,
    at: std::time::Instant,
    names: Arc<HashSet<String>>,
}

#[derive(Default)]
struct HeaderCache {
    files: HashMap<std::path::PathBuf, FileEntry>,
    sets: HashMap<std::path::PathBuf, SetEntry>,
}

fn header_cache() -> &'static std::sync::Mutex<HeaderCache> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<HeaderCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn sig_of(path: &std::path::Path) -> Option<Sig> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok(), meta.len()))
}

/// The preset sections whose local GGUF file declares an embedding or reranking model. Read from
/// the file's header once and cached by the file's size and modification time (and the presets
/// file's), re-checked at most every [`RECHECK`]: it is not read per turn. A file that is not
/// mounted, not readable or not GGUF says nothing.
pub fn header_non_chat(sizing: &crate::model_sizing::Sizing) -> Arc<HashSet<String>> {
    let Some(presets_path) = sizing.presets_path() else {
        return Arc::default();
    };
    let Some(presets_sig) = sig_of(presets_path) else {
        return Arc::default();
    };
    let Ok(mut cache) = header_cache().lock() else {
        return Arc::default();
    };
    if let Some(hit) = cache.sets.get(presets_path) {
        if hit.sig == presets_sig && hit.at.elapsed() < RECHECK {
            return Arc::clone(&hit.names);
        }
    }
    let Ok(presets) = crate::model_sizing::read_presets(presets_path) else {
        return Arc::default();
    };
    let mut names = HashSet::new();
    for section in presets.section_names() {
        let Some(container) = presets.files(section).0 else {
            continue;
        };
        let Some((file, _)) = sizing.local_file_path(&container) else {
            continue;
        };
        let Some(sig) = sig_of(&file) else { continue };
        let known = cache
            .files
            .get(&file)
            .filter(|e| e.sig == sig)
            .map(|e| e.non_chat);
        let non_chat = known.unwrap_or_else(|| {
            let found = crate::model_sizing::read_role_facts(&file)
                .is_ok_and(|(arch, pooling)| header_is_non_chat(&arch, pooling));
            cache.files.insert(
                file.clone(),
                FileEntry {
                    sig,
                    non_chat: found,
                },
            );
            found
        });
        if non_chat {
            names.insert(section.trim().to_owned());
        }
    }
    let names = Arc::new(names);
    cache.sets.insert(
        presets_path.to_path_buf(),
        SetEntry {
            sig: presets_sig,
            at: std::time::Instant::now(),
            names: Arc::clone(&names),
        },
    );
    names
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// An app over `dir` as its data directory; `with_store: false` leaves the database path a
    /// directory so the store cannot be opened (a reranker/decision read then fails).
    fn app_over(dir: &std::path::Path, with_store: bool, env: &[(&str, &str)]) -> Arc<App> {
        if with_store {
            let db = server_store::rusqlite::Connection::open(server_store::db_path(dir)).unwrap();
            db.execute_batch(include_str!(
                "../../../crates/server-store/tests/fixtures/node-schema.sql"
            ))
            .unwrap();
        } else {
            std::fs::create_dir(server_store::db_path(dir)).unwrap();
        }
        let data = dir.to_string_lossy().into_owned();
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let config = crate::config::Config::from_lookup(|k| match k {
            "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
            "UI_DATA_DIR" => Some(data.clone()),
            _ => env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()),
        })
        .unwrap();
        App::new(config)
    }

    fn no_decision_env() -> DecisionEnv {
        DecisionEnv::from_lookup(&|_| None)
    }

    #[test]
    fn embedding_config_names_survive_an_unreadable_store() {
        // sbstndalton/noevia#3544 finding 1: the live case. `embeddinggemma-2-Q8_0` is named only
        // in embedding-config.json; the store cannot be read, so the reranker read fails.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("embedding-config.json"),
            r#"{"active":{"model":"embeddinggemma-2-Q8_0"},"next":{"model":" nomic-next "},"previous":{"model":"default"}}"#,
        )
        .unwrap();
        let app = app_over(
            dir.path(),
            false,
            &[
                ("EMBEDDING_MODEL", "nomic-embed-text-v1"),
                ("NOEVIA_FEATURE_RAG_RERANK", "1"),
                ("RERANK_MODEL", "seed-reranker"),
            ],
        );
        assert!(crate::reranker_routes::effective_env(&app).is_err());
        let assigned = Assigned::read_with(&app, no_decision_env());
        for name in [
            "embeddinggemma-2-Q8_0",
            "nomic-next",
            "nomic-embed-text-v1",
            "seed-reranker",
        ] {
            assert!(assigned.is_non_chat(name), "{name}");
        }
        assert!(!assigned.is_non_chat("default"));
        assert!(!assigned.is_non_chat("syn-chat"));
        // The same through the role rule: a section with no embedding flag is not a chat model.
        assert!(!is_chat_model(
            &HashMap::new(),
            &assigned,
            "embeddinggemma-2-Q8_0",
            &[]
        ));
        // The old fail-closed answer for the `missingFile` path is unchanged.
        assert!(
            crate::auto_roles_routes::sidecar_names_native(&app, dir.path()).is_err(),
            "missingFile still fails closed"
        );
        // No data directory at all: the environment names still hold.
        let (names, ok) = crate::auto_roles_routes::sidecar_names_partial(&app, None);
        assert!(!ok);
        assert!(names.contains("nomic-embed-text-v1") && names.contains("seed-reranker"));
    }

    #[test]
    fn every_source_feeds_the_assignments_when_the_store_reads() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("embedding-config.json"),
            r#"{"active":{"model":"cfg-embed"}}"#,
        )
        .unwrap();
        let app = app_over(
            dir.path(),
            true,
            &[
                ("EMBEDDING_MODEL", "env-embed"),
                ("NOEVIA_FEATURE_RAG_RERANK", "true"),
                ("RERANK_MODEL", "env-rerank"),
            ],
        );
        let env = DecisionEnv::from_lookup(&|k| match k {
            "COWORK_DECISION_URL" => Some("http://127.0.0.1:8081".into()),
            "COWORK_DECISION_MODEL" => Some("syn-decider".into()),
            "COWORK_SENSITIVITY_DECISION_URL" => Some("http://127.0.0.1:8082".into()),
            "COWORK_SENSITIVITY_DECISION_MODEL" => Some("syn-sensitive".into()),
            _ => None,
        });
        let assigned = Assigned::read_with(&app, env);
        for name in [
            "env-embed",
            "cfg-embed",
            "env-rerank",
            "syn-decider",
            "syn-sensitive",
        ] {
            assert!(assigned.is_non_chat(name), "{name}");
        }
        assert!(!assigned.is_non_chat("syn-chat"));
    }

    #[test]
    fn a_reranker_off_leaves_its_model_a_chat_model_and_the_store_error_drops_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let app = app_over(
            dir.path(),
            true,
            &[
                ("NOEVIA_FEATURE_RAG_RERANK", "0"),
                ("RERANK_MODEL", "off-rerank"),
            ],
        );
        assert!(!Assigned::read_with(&app, no_decision_env()).is_non_chat("off-rerank"));
    }

    #[test]
    fn the_header_says_which_models_return_vectors_or_scores() {
        // Pooling: mean, cls, last, rank. A chat model declares none.
        for pooling in [1.0, 2.0, 3.0, 4.0] {
            assert!(header_is_non_chat("qwen3", Some(pooling)), "{pooling}");
        }
        assert!(!header_is_non_chat("qwen3", None));
        assert!(!header_is_non_chat("llama", Some(0.0)));
        assert!(!header_is_non_chat("gemma3", None));
        // Encoder-only architectures with no declared pooling.
        for arch in ["bert", "NOMIC-BERT", "modern-bert", "gemma-embedding"] {
            assert!(header_is_non_chat(arch, None), "{arch}");
        }
        assert!(!header_is_non_chat("", None));
    }

    /// A GGUF v3 header with the given string and u32 keys and no tensors.
    fn gguf_with(strings: &[(&str, &str)], ints: &[(&str, u32)]) -> Vec<u8> {
        let mut out = b"GGUF".to_vec();
        out.extend(3u32.to_le_bytes());
        out.extend(0u64.to_le_bytes());
        out.extend(((strings.len() + ints.len()) as u64).to_le_bytes());
        let key = |out: &mut Vec<u8>, k: &str| {
            out.extend((k.len() as u64).to_le_bytes());
            out.extend(k.as_bytes());
        };
        for (k, v) in strings {
            key(&mut out, k);
            out.extend(8u32.to_le_bytes());
            out.extend((v.len() as u64).to_le_bytes());
            out.extend(v.as_bytes());
        }
        for (k, v) in ints {
            key(&mut out, k);
            out.extend(4u32.to_le_bytes());
            out.extend(v.to_le_bytes());
        }
        out
    }

    #[test]
    fn the_gguf_header_marks_a_reranker_and_an_embedding_model_without_any_flag() {
        // The live case: qwen3-reranker-0.6b-q8_0 has no rerank flag and no RERANK_MODEL.
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        std::fs::create_dir(&models).unwrap();
        std::fs::write(
            models.join("rank.gguf"),
            gguf_with(
                &[("general.architecture", "qwen3")],
                &[("qwen3.pooling_type", 4)],
            ),
        )
        .unwrap();
        std::fs::write(
            models.join("enc.gguf"),
            gguf_with(&[("general.architecture", "gemma-embedding")], &[]),
        )
        .unwrap();
        std::fs::write(
            models.join("chat.gguf"),
            gguf_with(
                &[("general.architecture", "qwen3")],
                &[("qwen3.block_count", 28)],
            ),
        )
        .unwrap();
        std::fs::write(
            models.join("broken.gguf"),
            b"not a gguf file at all, just bytes",
        )
        .unwrap();
        let ini = dir.path().join("models.ini");
        std::fs::write(
            &ini,
            "[qwen3-reranker-0.6b-q8_0]\nmodel = /models/rank.gguf\n\n[embeddinggemma-2-Q8_0]\nmodel = /models/enc.gguf\n\n[syn-chat]\nmodel = /models/chat.gguf\n\n[syn-broken]\nmodel = /models/broken.gguf\n\n[syn-missing]\nmodel = /models/missing.gguf\n",
        )
        .unwrap();
        let models_dir = models.to_string_lossy().into_owned();
        let presets = ini.to_string_lossy().into_owned();
        let get = |k: &str| -> Option<String> {
            match k {
                "MODEL_MANAGER_KIND" => Some("llamacpp".into()),
                "MODEL_MANAGER_BASE_URL" => Some("http://127.0.0.1:9".into()),
                "LLAMACPP_MODELS_PATH" => Some(models_dir.clone()),
                "LLAMACPP_PRESET_PATH" => Some(presets.clone()),
                _ => None,
            }
        };
        let engine = Arc::new(server_stats::Engine::from_lookup(&get).unwrap());
        let sizing =
            crate::model_sizing::Sizing::from_lookup(engine.kind(), Arc::clone(&engine), &get);
        let found = header_non_chat(&sizing);
        assert!(found.contains("qwen3-reranker-0.6b-q8_0"), "{found:?}");
        assert!(found.contains("embeddinggemma-2-Q8_0"), "{found:?}");
        assert!(!found.contains("syn-chat"), "{found:?}");
        assert!(!found.contains("syn-broken"), "{found:?}");
        assert!(!found.contains("syn-missing"), "{found:?}");
        // Cached: a second call is the same answer without a new read of the files' headers.
        std::fs::remove_file(models.join("rank.gguf")).unwrap();
        let again = header_non_chat(&sizing);
        assert!(Arc::ptr_eq(&found, &again), "served from the cache");
    }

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
