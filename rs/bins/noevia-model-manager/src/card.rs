//! A repo's card at a pinned revision: `GET /api/v1/card?repo=&file=[&revision=]`.
//!
//! The repo (usually a quant repo) is looked up once for its commit, file sizes and
//! `base_model`; the card files are then read at that commit (and the base model's at its own),
//! parsed by the `model-card-settings` crate and cached on disk under `repo@revision`.
//!
//! The fetch is closed: one origin (`https://huggingface.co`), redirects followed only back to the
//! same origin (the Hub's own `/api/resolve-cache/` hop), a size cap per file, a timeout per
//! request and one deadline for the whole card. The token, when there is one, only ever goes to
//! that origin because nothing else is asked.

use crate::check_updates::{hub_auth, hub_id, HubAuth};
use model_card_settings::{CardSettings, Inputs, ModelShape, Source, SourceKind};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// The one origin asked.
pub const HUB: &str = "https://huggingface.co";
/// The largest repo description read (file list included).
pub const MAX_INFO_BYTES: usize = 4 * 1024 * 1024;
/// One request, connect to last byte.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// One card, every request of it.
const DEADLINE: Duration = Duration::from_secs(60);
/// Same-origin redirect hops followed.
const MAX_REDIRECTS: usize = 3;
/// How long a repo description (which names the newest commit) is reused.
const INFO_FRESH: Duration = Duration::from_secs(300);
const INFO_ENTRIES: usize = 64;
/// Most files read from one repo description.
const MAX_FILES: usize = 4096;

/// Why there is no card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardError {
    BadRepo,
    BadRevision,
    NotFound,
    /// The Hub wants a token or a licence acceptance.
    Gated,
    /// A redirect left the origin.
    OffOrigin,
    TooLarge,
    RateLimited,
    Unreachable,
}

impl CardError {
    pub fn status(self) -> u16 {
        match self {
            Self::BadRepo | Self::BadRevision => 400,
            Self::NotFound => 404,
            Self::Gated => 403,
            Self::RateLimited => 429,
            Self::OffOrigin | Self::TooLarge | Self::Unreachable => 502,
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::BadRepo => "Choose a Hugging Face repository (owner/name).",
            Self::BadRevision => "The revision must be a full commit id.",
            Self::NotFound => "That repository was not found on Hugging Face.",
            Self::Gated => "Hugging Face wants a token or an accepted licence for this repository.",
            Self::OffOrigin => "Hugging Face sent the request somewhere else, so it was refused.",
            Self::TooLarge => "Hugging Face sent more than the card reader accepts.",
            Self::RateLimited => "Hugging Face is rate limiting requests. Try again shortly.",
            Self::Unreachable => "Could not reach Hugging Face.",
        }
    }
}

/// What one repo says about itself at a commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repo {
    pub id: String,
    pub revision: String,
    /// `(path, bytes)`, as listed.
    pub files: Vec<(String, u64)>,
    pub base_model: Option<String>,
    /// The Hub's task label (`text-generation`, `feature-extraction`, ...).
    pub task: Option<String>,
    /// The Hub's own GGUF header summary, when it has one.
    pub architecture: Option<String>,
    pub context_length: Option<u64>,
}

impl Repo {
    /// The bytes of a model file: every shard of a split one. `None` when it is not listed.
    pub fn model_bytes(&self, file: &str) -> Option<u64> {
        self.files.iter().find(|(p, _)| p == file)?;
        let (base, index, _) = model_files::shard_key(file);
        Some(
            self.files
                .iter()
                .filter(|(p, _)| {
                    p == file || (index.is_some() && model_files::shard_key(p).0 == base)
                })
                .fold(0u64, |sum, (_, n)| sum.saturating_add(*n)),
        )
    }
}

/// One card file that was asked for.
#[derive(Clone, Debug)]
struct Read {
    repo: String,
    kind: SourceKind,
    status: &'static str,
    bytes: Option<Vec<u8>>,
}

/// A repo's card.
#[derive(Clone, Debug)]
pub struct Card {
    pub repo: Repo,
    /// The base model the card was read from, with its commit.
    pub base: Option<(String, String)>,
    pub settings: CardSettings,
    /// From the base model's `config.json` (or the repo's own).
    pub shape: Option<ModelShape>,
    pub chat_template: bool,
    /// The base model's task label, which a quant repo often leaves out.
    base_task: Option<String>,
    reads: Vec<Read>,
}

impl Card {
    /// The files read, for the download to keep: `(source, repo, bytes)`.
    pub fn files(&self) -> impl Iterator<Item = (SourceKind, &str, &[u8])> {
        self.reads
            .iter()
            .filter_map(|r| Some((r.kind, r.repo.as_str(), r.bytes.as_deref()?)))
    }

    /// The model's own card files as text, with the commit they were read at (what the auto-tune
    /// keeps beside a model). The first read of each kind wins; unreadable text is left out.
    pub fn file_texts(&self) -> Value {
        let mut files = serde_json::Map::new();
        for (kind, _, bytes) in self.files() {
            if let Ok(text) = std::str::from_utf8(bytes) {
                files
                    .entry(kind.file_name())
                    .or_insert_with(|| Value::String(text.to_owned()));
            }
        }
        json!({"revision": self.repo.revision, "files": files})
    }

    /// The card in the shape the web's model card line reads.
    pub fn facts(&self) -> Value {
        let mut sampling = serde_json::Map::new();
        if !self.settings.modes.is_empty() {
            for (name, value) in self.settings.recommended().native_request_fields() {
                sampling.insert(name.to_owned(), json!(value));
            }
        }
        json!({
            "sampling": sampling,
            "kind": self.kind(),
            "architecture": self.architecture(),
            "chatTemplate": self.chat_template,
            "contextLength": self.context_length(),
        })
    }

    /// What the model is for: `chat`, `embedding` or `reranker`. The Hub's task label decides;
    /// without one, a model that ships a chat template is a chat model. `None` when unsure.
    pub fn kind(&self) -> Option<&'static str> {
        match self.repo.task.as_deref().or(self.base_task.as_deref()) {
            Some("text-generation" | "image-text-to-text" | "conversational") => Some("chat"),
            Some("feature-extraction" | "sentence-similarity") => Some("embedding"),
            Some("text-ranking" | "text-classification") => Some("reranker"),
            Some(_) => None,
            None => self.chat_template.then_some("chat"),
        }
    }

    pub fn architecture(&self) -> Option<&str> {
        self.repo.architecture.as_deref().or_else(|| {
            self.shape
                .as_ref()
                .map(|s| s.architecture.as_str())
                .filter(|s| !s.is_empty())
        })
    }

    pub fn context_length(&self) -> Option<u64> {
        self.settings.context_cap().or(self.repo.context_length)
    }

    pub fn view(&self, file: Option<&str>) -> Value {
        let preset: serde_json::Map<String, Value> = self
            .settings
            .preset_values()
            .into_iter()
            .map(|(k, v)| (k.to_owned(), Value::String(v)))
            .collect();
        let sources: Vec<Value> = self
            .reads
            .iter()
            .map(|r| {
                json!({
                    "repo": r.repo,
                    "file": r.kind.file_name(),
                    "status": r.status,
                    "bytes": r.bytes.as_ref().map(Vec::len),
                })
            })
            .collect();
        let facts = self.facts();
        let mut out = json!({
            "repo": self.repo.id,
            "revision": self.repo.revision,
            "base": self.base.as_ref().map(|(r, rev)| json!({"repo": r, "revision": rev})),
            "file": file,
            "quant": file.and_then(model_files::infer_quant),
            "fileBytes": file.and_then(|f| self.repo.model_bytes(f)),
            "preset": preset,
            "recommended": (!self.settings.modes.is_empty()).then(|| self.settings.recommended()),
            "settings": self.settings,
            "shape": self.shape,
            "sources": sources,
        });
        if let (Some(out), Value::Object(facts)) = (out.as_object_mut(), facts) {
            out.extend(facts);
        }
        out
    }
}

/// The fetcher.
pub struct Cards {
    origin: reqwest::Url,
    client: reqwest::Client,
    database: PathBuf,
    cache: PathBuf,
    setups: crate::setup::Setups,
    permits: tokio::sync::Semaphore,
    infos: std::sync::Mutex<Vec<(String, Instant, Arc<Repo>)>>,
}

fn same_origin(a: &reqwest::Url, b: &reqwest::Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
        && b.username().is_empty()
        && b.password().is_none()
}

/// A repo id the fetcher will ask for: `owner/name`.
pub fn repo_ok(repo: &str) -> bool {
    repo.len() <= 200 && repo.matches('/').count() == 1 && hub_id(repo)
}

fn parse_repo(id: &str, body: &[u8]) -> Option<Repo> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let revision = value.get("sha")?.as_str()?.to_ascii_lowercase();
    if !model_card_settings::is_pinned_revision(&revision) {
        return None;
    }
    let files = value
        .get("siblings")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .take(MAX_FILES)
                .filter_map(|f| {
                    let path = f.get("rfilename")?.as_str()?;
                    (path.len() <= 512).then(|| {
                        let bytes = f.get("size").and_then(Value::as_u64).unwrap_or(0);
                        (path.to_owned(), bytes)
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let base = value.get("cardData").and_then(|c| c.get("base_model"));
    let base_model = base
        .and_then(|b| b.as_str().or_else(|| b.get(0).and_then(Value::as_str)))
        .filter(|b| repo_ok(b))
        .map(str::to_owned);
    let task = value
        .get("pipeline_tag")
        .and_then(Value::as_str)
        .filter(|t| t.len() <= 64)
        .map(str::to_owned);
    let gguf = value.get("gguf");
    Some(Repo {
        id: id.to_owned(),
        revision,
        files,
        base_model,
        task,
        architecture: gguf
            .and_then(|g| g.get("architecture"))
            .and_then(Value::as_str)
            .filter(|a| a.len() <= 64)
            .map(str::to_owned),
        context_length: gguf
            .and_then(|g| g.get("context_length"))
            .and_then(Value::as_u64)
            .filter(|n| (1..=16_777_216).contains(n)),
    })
}

impl Cards {
    /// `data` is `DATA_DIR`: its model manager database holds the token, and `card-cache/` the files.
    pub fn new(data: &Path) -> Result<Self, &'static str> {
        Self::with_origin(data, HUB)
    }

    /// Tests point the fetcher at a local fake.
    pub fn with_origin(data: &Path, origin: &str) -> Result<Self, &'static str> {
        let origin = reqwest::Url::parse(origin).map_err(|_| "invalid hub origin")?;
        let client = reqwest::Client::builder()
            .connect_timeout(REQUEST_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|_| "card HTTP client unavailable")?;
        Ok(Self {
            origin,
            client,
            database: data.join("model_loader.db"),
            cache: data.join("card-cache"),
            setups: crate::setup::Setups::new(data),
            permits: tokio::sync::Semaphore::new(2),
            infos: std::sync::Mutex::new(Vec::new()),
        })
    }

    /// The download setup records beside this cache.
    pub fn setups(&self) -> &crate::setup::Setups {
        &self.setups
    }

    /// One GET of `path` on the origin: `None` for a 404.
    async fn get(&self, path: &str, cap: usize) -> Result<Option<Vec<u8>>, CardError> {
        let mut url = self.origin.join(path).map_err(|_| CardError::Unreachable)?;
        let database = self.database.clone();
        let auth = tokio::task::spawn_blocking(move || hub_auth(&database))
            .await
            .map_err(|_| CardError::Unreachable)?;
        for _ in 0..=MAX_REDIRECTS {
            if !same_origin(&self.origin, &url) {
                return Err(CardError::OffOrigin);
            }
            let mut request = self.client.get(url.clone());
            if let HubAuth::Value(value) = &auth {
                let mut value = value.clone();
                value.set_sensitive(true);
                request = request.header(reqwest::header::AUTHORIZATION, value);
            }
            let mut response = request.send().await.map_err(|_| CardError::Unreachable)?;
            let status = response.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                url = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|l| l.to_str().ok())
                    .and_then(|l| url.join(l).ok())
                    .ok_or(CardError::Unreachable)?;
                continue;
            }
            match status {
                200 => {}
                404 => return Ok(None),
                401 | 403 => return Err(CardError::Gated),
                429 => return Err(CardError::RateLimited),
                _ => return Err(CardError::Unreachable),
            }
            if response.content_length().is_some_and(|n| n > cap as u64) {
                return Err(CardError::TooLarge);
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| CardError::Unreachable)? {
                if body.len().saturating_add(chunk.len()) > cap {
                    return Err(CardError::TooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            return Ok(Some(body));
        }
        Err(CardError::Unreachable)
    }

    /// The repo at `revision` (or its newest commit).
    pub async fn repo(&self, id: &str, revision: Option<&str>) -> Result<Arc<Repo>, CardError> {
        if !repo_ok(id) {
            return Err(CardError::BadRepo);
        }
        if revision.is_some_and(|r| !model_card_settings::is_pinned_revision(r)) {
            return Err(CardError::BadRevision);
        }
        let key = format!("{id}@{}", revision.unwrap_or(""));
        {
            let infos = self
                .infos
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((_, _, repo)) = infos
                .iter()
                .find(|(k, at, _)| *k == key && at.elapsed() < INFO_FRESH)
            {
                return Ok(repo.clone());
            }
        }
        let path = match revision {
            Some(rev) => format!("/api/models/{id}/revision/{rev}?blobs=true"),
            None => format!("/api/models/{id}?blobs=true"),
        };
        let body = self
            .get(&path, MAX_INFO_BYTES)
            .await?
            .ok_or(CardError::NotFound)?;
        let repo = Arc::new(parse_repo(id, &body).ok_or(CardError::Unreachable)?);
        let mut infos = self
            .infos
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        infos.retain(|(k, at, _)| *k != key && at.elapsed() < INFO_FRESH);
        if infos.len() >= INFO_ENTRIES {
            infos.remove(0);
        }
        infos.push((key, Instant::now(), repo.clone()));
        Ok(repo)
    }

    /// One card file at a pinned commit, from the cache or the origin.
    async fn file(&self, repo: &Repo, kind: SourceKind) -> Read {
        let name = kind.file_name();
        let read = |status, bytes| Read {
            repo: repo.id.clone(),
            kind,
            status,
            bytes,
        };
        // A repo that lists its files and not this one has nothing to ask for.
        if !repo.files.is_empty() && !repo.files.iter().any(|(p, _)| p == name) {
            return read("absent", None);
        }
        let cached = self.cache.join(&repo.id).join(&repo.revision).join(name);
        let (path, cap) = (cached.clone(), kind.cap());
        let hit = tokio::task::spawn_blocking(move || {
            let meta = std::fs::symlink_metadata(&path).ok()?;
            (meta.is_file() && meta.len() <= cap as u64)
                .then(|| std::fs::read(&path).ok())
                .flatten()
        })
        .await
        .ok()
        .flatten();
        if let Some(bytes) = hit {
            return read("read", Some(bytes));
        }
        let url = format!("/{}/resolve/{}/{name}", repo.id, repo.revision);
        match self.get(&url, cap).await {
            Ok(Some(bytes)) => {
                let stored = bytes.clone();
                let root = self.cache.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    store(&cached, &stored);
                    prune(&root, MAX_CACHE_BYTES);
                })
                .await;
                read("read", Some(bytes))
            }
            Ok(None) => read("absent", None),
            Err(CardError::TooLarge) => read("too-large", None),
            Err(CardError::Gated) => read("gated", None),
            Err(CardError::OffOrigin) => read("refused", None),
            Err(_) => read("unreachable", None),
        }
    }

    /// The card of `id` (at `revision` when given).
    pub async fn card(&self, id: &str, revision: Option<&str>) -> Result<Card, CardError> {
        tokio::time::timeout(DEADLINE, self.read(id, revision))
            .await
            .map_err(|_| CardError::Unreachable)?
    }

    async fn read(&self, id: &str, revision: Option<&str>) -> Result<Card, CardError> {
        let _permit = self
            .permits
            .acquire()
            .await
            .map_err(|_| CardError::Unreachable)?;
        let repo = self.repo(id, revision).await?;
        let own = self.file(&repo, SourceKind::Readme).await;
        let base_id = own
            .bytes
            .as_deref()
            .and_then(model_card_settings::base_model)
            .or_else(|| repo.base_model.clone())
            .filter(|b| b != id && repo_ok(b));
        // A base model that cannot be read (gated, gone) leaves the repo's own files.
        let base = match base_id {
            Some(b) => self.repo(&b, None).await.ok(),
            None => None,
        };
        let from = base.as_deref().unwrap_or(&repo);
        let mut reads = Vec::new();
        let main = match base {
            Some(_) => self.file(from, SourceKind::Readme).await,
            None => own.clone(),
        };
        reads.push(main);
        for kind in [
            SourceKind::GenerationConfig,
            SourceKind::Config,
            SourceKind::TokenizerConfig,
            SourceKind::ChatTemplate,
        ] {
            reads.push(self.file(from, kind).await);
        }
        if base.is_some() {
            reads.push(Read {
                kind: SourceKind::QuantReadme,
                ..own
            });
        }
        let source = |kind: SourceKind| {
            let read = reads.iter().find(|r| r.kind == kind)?;
            let revision = if kind == SourceKind::QuantReadme {
                &repo.revision
            } else {
                &from.revision
            };
            Some(Source {
                bytes: read.bytes.as_deref()?,
                revision,
            })
        };
        let settings = model_card_settings::parse(&Inputs {
            readme: source(SourceKind::Readme),
            generation_config: source(SourceKind::GenerationConfig),
            config: source(SourceKind::Config),
            tokenizer_config: source(SourceKind::TokenizerConfig),
            chat_template: source(SourceKind::ChatTemplate),
            quant_readme: source(SourceKind::QuantReadme),
        });
        let shape =
            source(SourceKind::Config).and_then(|s| model_card_settings::model_shape(s.bytes));
        let chat_template = source(SourceKind::ChatTemplate).is_some()
            || source(SourceKind::TokenizerConfig)
                .and_then(|s| serde_json::from_slice::<Value>(s.bytes).ok())
                .is_some_and(|v| v.get("chat_template").is_some());
        let base_task = base.as_ref().and_then(|b| b.task.clone());
        let base = base.map(|b| (b.id.clone(), b.revision.clone()));
        Ok(Card {
            repo: (*repo).clone(),
            base,
            settings,
            shape,
            chat_template,
            base_task,
            reads,
        })
    }
}

/// The most the card cache holds.
pub const MAX_CACHE_BYTES: u64 = 64 * 1024 * 1024;

/// Removes the oldest `<owner>/<name>/<commit>` folders until the cache is within `cap`. Links are
/// never followed.
pub fn prune(root: &Path, cap: u64) {
    fn folders(dir: &Path) -> impl Iterator<Item = std::path::PathBuf> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
    }
    let mut revisions: Vec<(std::time::SystemTime, u64, std::path::PathBuf)> = folders(root)
        .flat_map(|owner| folders(&owner).collect::<Vec<_>>())
        .flat_map(|name| folders(&name).collect::<Vec<_>>())
        .map(|rev| {
            let mut newest = std::time::UNIX_EPOCH;
            let mut bytes = 0u64;
            for entry in std::fs::read_dir(&rev).into_iter().flatten().flatten() {
                if let Ok(meta) = entry.metadata() {
                    bytes = bytes.saturating_add(meta.len());
                    newest = newest.max(meta.modified().unwrap_or(std::time::UNIX_EPOCH));
                }
            }
            (newest, bytes, rev)
        })
        .collect();
    let mut total: u64 = revisions.iter().map(|r| r.1).sum();
    revisions.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));
    for (_, bytes, rev) in revisions {
        if total <= cap {
            break;
        }
        if std::fs::remove_dir_all(&rev).is_ok() {
            total = total.saturating_sub(bytes);
            // The repository and owner folders go when they are empty.
            for parent in rev.ancestors().skip(1).take(2) {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }
}

/// Write a cache entry whole (temp file then rename). A failure leaves no entry.
fn store(path: &Path, bytes: &[u8]) {
    use std::io::Write;
    let Some(dir) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let Ok(mut file) = tempfile::NamedTempFile::new_in(dir) else {
        return;
    };
    if file.write_all(bytes).is_ok() {
        let _ = file.persist(path);
    }
}
