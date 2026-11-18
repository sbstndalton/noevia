//! A downloaded model's card settings (noevia#3068 part 4): when a download finishes, the files
//! its makers publish their recommended settings in are fetched at the download's pinned
//! revision, parsed by `crates/model-card-settings` and stored per model, for Settings to show.
//!
//! `NOEVIA_RUST_MODEL_CARD=1`, off by default: unset, nothing here runs, nothing is fetched or
//! stored, and every reply is byte for byte what it was.
//!
//! The hook is the model-card import (`evidence_live.rs` `import_evidence`), which Node's download
//! tracker queues when a pull completes. That import has already read the repository's model info
//! from the card source and so knows the repository's commit; this module adds, from the same
//! source only:
//!
//! - the downloaded repository's `README.md` (a quant repository's notes, or the card itself);
//! - when the model info names a base model, that repository's model info (for its commit), then
//!   its `README.md`, `generation_config.json`, `config.json`, `tokenizer_config.json` and
//!   `chat_template.jinja`. With no base model those come from the downloaded repository.
//!
//! Egress rules, all enforced here and none of them settable by a request:
//!
//! - one host: every address is built from the card source's base (`https://huggingface.co`, or
//!   the QA source a synthetic run sets) plus a validated `org/name`, a full 40-hex commit and a
//!   file name from a fixed list; a branch name or short hash is refused before any request;
//! - https only (plain http is taken only for the QA source);
//! - redirects are never followed (the client's policy is `none`): a 3xx is recorded as
//!   `redirect` and the file is left out;
//! - no credential is sent: the client carries no token, cookie or proxy;
//! - each file is capped while it streams (the parser's own cap for its kind), a declared length
//!   over the cap is refused before the body is read;
//! - each request has a time limit and the whole fetch has one deadline; at most [`MAX_FILES`]
//!   files and one model-info read are requested.
//!
//! A failed or offline fetch is stored as `unavailable` with a fixed reason word and never fails
//! the import or the download. A stored `ok` record is kept until a later fetch succeeds, and a
//! re-download at the same revision does not fetch again.
//!
//! The record never carries card text: the parser gives typed values, fixed names and
//! re-formatted numbers, and the record adds byte counts and hashes. It is checked against the
//! evidence store's credential pattern before it is written, and nothing here writes a log line.

use super::evidence as ev;
use super::evidence_live::repo_from_checkpoint;
use js_json::JValue;
use model_card_settings::{is_pinned_revision, Inputs, Source, SourceKind};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const SWITCH: &str = "NOEVIA_RUST_MODEL_CARD";
/// The most files one fetch asks for.
pub const MAX_FILES: usize = 6;
/// The stored record's layout; a record of another layout is fetched again.
const FORMAT: u64 = 1;
const INFO_CAP: usize = 1024 * 1024;
/// A stored record larger than this is not read back.
const MAX_RECORD_BYTES: u64 = 1024 * 1024;

/// The time limits of one fetch. Fixed in production ([`Limits::DEFAULT`]).
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// One request, headers and body.
    pub file: Duration,
    /// Every request of one fetch together.
    pub total: Duration,
}

impl Limits {
    pub const DEFAULT: Limits = Limits {
        file: Duration::from_secs(10),
        total: Duration::from_secs(30),
    };
}

/// The switched-on card settings store: `card-settings-<hash>/`, next to the evidence store.
#[derive(Debug)]
pub struct CardFetch {
    dir: PathBuf,
    /// The card source is the QA source (a synthetic run), which may be plain http.
    qa_source: bool,
    limits: Limits,
}

/// How one file's fetch ended. The names are the stored words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    Ok,
    /// 404: the repository has no such file at this commit.
    Missing,
    TooLarge,
    Timeout,
    /// A 3xx, not followed.
    Redirect,
    /// 401 or 403.
    Refused,
    /// No connection.
    Unreachable,
    /// Any other status.
    Status,
    /// The body ended early.
    Truncated,
}

impl FileState {
    pub fn name(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Missing => "missing",
            Self::TooLarge => "too-large",
            Self::Timeout => "timeout",
            Self::Redirect => "redirect",
            Self::Refused => "refused",
            Self::Unreachable => "unreachable",
            Self::Status => "status",
            Self::Truncated => "truncated",
        }
    }
}

/// One file to fetch: which source it is for the parser, and the repository and commit it is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    pub kind: SourceKind,
    pub repo: String,
    pub revision: String,
}

/// A fetched (or failed) file.
#[derive(Clone, Debug)]
pub struct Got {
    pub want: Want,
    pub state: FileState,
    pub bytes: Vec<u8>,
}

fn source_name(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Readme => "readme",
        SourceKind::GenerationConfig => "generation-config",
        SourceKind::Config => "config",
        SourceKind::TokenizerConfig => "tokenizer-config",
        SourceKind::ChatTemplate => "chat-template",
        SourceKind::QuantReadme => "quant-readme",
    }
}

/// The card source's base may be used: https, or plain http for the QA source only.
pub fn base_allowed(base: &str, qa_source: bool) -> bool {
    base.starts_with("https://") || (qa_source && base.starts_with("http://"))
}

/// A file's address at a pinned commit, on the card source and nowhere else. `None` for anything
/// but a plain `org/name`, a full 40-hex commit and a file the parser reads.
pub fn file_url(base: &str, repo: &str, revision: &str, kind: SourceKind) -> Option<String> {
    if repo_from_checkpoint(repo).as_deref() != Some(repo) || !is_pinned_revision(revision) {
        return None;
    }
    Some(format!(
        "{base}/api/resolve-cache/models/{repo}/{revision}/{}",
        kind.file_name()
    ))
}

/// The first base model the model info names that is a plain `org/name` other than `repo`.
pub fn base_repo(repo: &str, info: &JValue) -> Option<String> {
    let named = info.get("cardData").get("base_model");
    let first = match named {
        JValue::Str(s) => Some(s.as_str()),
        JValue::Arr(items) => items.iter().find_map(|v| v.as_str()),
        _ => None,
    }?;
    (repo_from_checkpoint(first).as_deref() == Some(first) && first != repo)
        .then(|| first.to_owned())
}

/// The files to fetch: the downloaded repository's README, and the settings files from the base
/// repository when there is one (else from the downloaded repository). Never more than
/// [`MAX_FILES`].
pub fn plan(repo: &str, revision: &str, base: Option<(&str, &str)>) -> Vec<Want> {
    let want = |kind, repo: &str, revision: &str| Want {
        kind,
        repo: repo.to_owned(),
        revision: revision.to_owned(),
    };
    let mut out = Vec::with_capacity(MAX_FILES);
    let (settings_repo, settings_rev) = match base {
        Some((b, r)) => {
            out.push(want(SourceKind::QuantReadme, repo, revision));
            out.push(want(SourceKind::Readme, b, r));
            (b, r)
        }
        None => {
            out.push(want(SourceKind::Readme, repo, revision));
            (repo, revision)
        }
    };
    for kind in [
        SourceKind::GenerationConfig,
        SourceKind::Config,
        SourceKind::TokenizerConfig,
        SourceKind::ChatTemplate,
    ] {
        out.push(want(kind, settings_repo, settings_rev));
    }
    out.truncate(MAX_FILES);
    out
}

/// One GET, never redirected, capped while it streams.
async fn get(client: &reqwest::Client, url: &str, cap: usize) -> (FileState, Vec<u8>) {
    let none = |s: FileState| (s, Vec::new());
    let mut res = match client.get(url).send().await {
        Ok(r) => r,
        Err(e) if e.is_timeout() => return none(FileState::Timeout),
        Err(_) => return none(FileState::Unreachable),
    };
    let status = res.status();
    if status.is_redirection() {
        return none(FileState::Redirect);
    }
    if !status.is_success() {
        return none(match status.as_u16() {
            404 => FileState::Missing,
            401 | 403 => FileState::Refused,
            _ => FileState::Status,
        });
    }
    if res.content_length().is_some_and(|n| n > cap as u64) {
        return none(FileState::TooLarge);
    }
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        match res.chunk().await {
            Ok(Some(chunk)) => {
                if bytes.len() + chunk.len() > cap {
                    return none(FileState::TooLarge);
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => return (FileState::Ok, bytes),
            Err(e) if e.is_timeout() => return none(FileState::Timeout),
            Err(_) => return none(FileState::Truncated),
        }
    }
}

/// [`get`] within the request's own limit and what is left of the fetch's deadline.
async fn get_within(
    client: &reqwest::Client,
    url: &str,
    cap: usize,
    limits: Limits,
    deadline: Instant,
) -> (FileState, Vec<u8>) {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return (FileState::Timeout, Vec::new());
    }
    match tokio::time::timeout(left.min(limits.file), get(client, url, cap)).await {
        Ok(r) => r,
        Err(_) => (FileState::Timeout, Vec::new()),
    }
}

/// Fetch every wanted file, one after another, all before `deadline`. A file whose address
/// cannot be built (a repository or commit that is not plain) is not requested.
pub async fn fetch_files(
    client: &reqwest::Client,
    base: &str,
    wants: Vec<Want>,
    limits: Limits,
    deadline: Instant,
) -> Vec<Got> {
    let mut out = Vec::with_capacity(wants.len().min(MAX_FILES));
    for want in wants.into_iter().take(MAX_FILES) {
        let (state, bytes) = match file_url(base, &want.repo, &want.revision, want.kind) {
            Some(url) => get_within(client, &url, want.kind.cap(), limits, deadline).await,
            None => (FileState::Status, Vec::new()),
        };
        out.push(Got { want, state, bytes });
    }
    out
}

/// The record of a finished fetch: `ok` when at least one file was read, else `unavailable` with
/// the first file's state as the reason.
pub fn record_of(
    model: &str,
    repo: &str,
    revision: &str,
    base: Option<(&str, &str)>,
    got: &[Got],
    now_ms: i64,
) -> Value {
    let src = |kind: SourceKind| {
        got.iter()
            .find(|g| g.want.kind == kind && g.state == FileState::Ok)
            .map(|g| Source {
                bytes: &g.bytes,
                revision: &g.want.revision,
            })
    };
    let files: Vec<Value> = got
        .iter()
        .map(|g| {
            let ok = g.state == FileState::Ok;
            json!({
                "source": source_name(g.want.kind),
                "repo": g.want.repo,
                "revision": g.want.revision,
                "state": g.state.name(),
                "bytes": if ok { json!(g.bytes.len()) } else { Value::Null },
                "sha256": if ok { json!(ev::sha(&g.bytes)) } else { Value::Null },
            })
        })
        .collect();
    if !got.iter().any(|g| g.state == FileState::Ok) {
        let reason = got.first().map_or("no-files", |g| g.state.name());
        let mut rec = unavailable(model, repo, Some(revision), reason, now_ms);
        if let Some(o) = rec.as_object_mut() {
            o.insert("files".into(), Value::Array(files));
        }
        return rec;
    }
    let settings = model_card_settings::parse(&Inputs {
        readme: src(SourceKind::Readme),
        generation_config: src(SourceKind::GenerationConfig),
        config: src(SourceKind::Config),
        tokenizer_config: src(SourceKind::TokenizerConfig),
        chat_template: src(SourceKind::ChatTemplate),
        quant_readme: src(SourceKind::QuantReadme),
    });
    let rec = settings.recommended();
    // The engine's own request keys (top_k, min_p and repeat_penalty are dropped by OpenAI-style
    // clients, so whoever applies these sends them under these names or as these server flags).
    let native: serde_json::Map<String, Value> = rec
        .native_request_fields()
        .into_iter()
        .map(|(k, v)| (k.to_owned(), json!(v)))
        .collect();
    json!({
        "format": FORMAT,
        "model": model,
        "repo": repo,
        "revision": revision,
        "baseRepo": base.map(|b| b.0),
        "baseRevision": base.map(|b| b.1),
        "status": "ok",
        "reason": Value::Null,
        "fetchedAt": now_ms,
        "files": files,
        "recommended": {
            "mode": rec.mode.name(),
            "reasoning": rec.reasoning,
            "maxOutputTokens": rec.max_output_tokens,
            "nativeRequestFields": native,
            "serverFlags": rec.server_flags(),
        },
        "settings": serde_json::to_value(&settings).unwrap_or(Value::Null),
    })
}

/// The record of a fetch that could not start or read nothing. `reason` is a fixed word.
pub fn unavailable(
    model: &str,
    repo: &str,
    revision: Option<&str>,
    reason: &'static str,
    now_ms: i64,
) -> Value {
    json!({
        "format": FORMAT,
        "model": model,
        "repo": repo,
        "revision": revision,
        "baseRepo": Value::Null,
        "baseRevision": Value::Null,
        "status": "unavailable",
        "reason": reason,
        "fetchedAt": now_ms,
        "files": [],
        "recommended": Value::Null,
        "settings": Value::Null,
    })
}

impl CardFetch {
    pub fn new(dir: PathBuf, qa_source: bool) -> CardFetch {
        CardFetch {
            dir,
            qa_source,
            limits: Limits::DEFAULT,
        }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    pub fn base_allowed(&self, base: &str) -> bool {
        base_allowed(base, self.qa_source)
    }

    /// The model's record file: named by the model's hash, so no model name becomes a path.
    fn file(&self, model: &str) -> PathBuf {
        self.dir.join(format!("{}.json", ev::sha(model.as_bytes())))
    }

    /// The stored record, if there is a readable one. A link, an oversized file or text that is
    /// not this layout's JSON object reads as none.
    pub fn read(&self, model: &str) -> Option<Value> {
        let path = self.file(model);
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_RECORD_BYTES {
            return None;
        }
        let v: Value = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
        (v.get("format").and_then(Value::as_u64) == Some(FORMAT)
            && v.get("model").and_then(Value::as_str) == Some(model))
        .then_some(v)
    }

    /// The model already has an `ok` record of this revision: nothing is fetched again.
    pub fn current(&self, model: &str, revision: &str) -> bool {
        self.read(model).is_some_and(|v| {
            v.get("status").and_then(Value::as_str) == Some("ok")
                && v.get("revision").and_then(Value::as_str) == Some(revision)
        })
    }

    /// Store a record: a temporary file, synced, renamed over the old one, the directory synced
    /// (the evidence store's own write). An `unavailable` record never replaces an `ok` one, and
    /// a record that looks like it carries a credential is stored as `unavailable` instead.
    pub fn write(&self, model: &str, record: &Value) -> std::io::Result<()> {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let ok = |v: &Value| v.get("status").and_then(Value::as_str) == Some("ok");
        if !ok(record) && self.read(model).is_some_and(|old| ok(&old)) {
            return Ok(());
        }
        let mut bytes = serde_json::to_vec(record)
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
        if ev::credential_shaped(&String::from_utf8_lossy(&bytes))
            || bytes.len() as u64 > MAX_RECORD_BYTES
        {
            // Nothing of the refused record is copied: any of its text may be the credential.
            let at = record.get("fetchedAt").and_then(Value::as_i64).unwrap_or(0);
            let refused = unavailable(model, "", None, "refused-content", at);
            bytes = serde_json::to_vec(&refused)
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
        }
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        let path = self.file(model);
        let tmp = path.with_extension("json.tmp");
        let result = (|| {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            std::fs::rename(&tmp, &path)?;
            std::fs::File::open(&self.dir)?.sync_all()
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }
}

/// The directory of the card settings store, next to `evidence-<suffix>/`.
pub fn store_path(data_dir: &Path, suffix: &str) -> PathBuf {
    data_dir.join(format!("card-settings-{suffix}"))
}

impl super::Maint {
    /// Record that the card could not be read at all (the card source is offline, or the model
    /// info is unusable). Nothing when the switch is off.
    pub(super) async fn card_unavailable(&self, model: &str, repo: &str, reason: &'static str) {
        let Some(card) = self.card.clone() else {
            return;
        };
        let record = unavailable(model, repo, None, reason, crate::identity::now_ms());
        let model = model.to_owned();
        let _ = tokio::task::spawn_blocking(move || card.write(&model, &record)).await;
    }

    /// Fetch, parse and store the card settings of `repo` at `revision` (the commit the model
    /// info gave). Every failure is stored as `unavailable`; none is returned.
    pub(super) async fn import_card_settings(
        &self,
        model: &str,
        repo: &str,
        revision: &JValue,
        info: &JValue,
    ) {
        let Some(card) = self.card.clone() else {
            return;
        };
        let now = crate::identity::now_ms();
        let store = |record: Value| {
            let card = card.clone();
            let model = model.to_owned();
            async move {
                let _ = tokio::task::spawn_blocking(move || card.write(&model, &record)).await;
            }
        };
        let Some(rev) = revision.as_str().filter(|r| is_pinned_revision(r)) else {
            return store(unavailable(model, repo, None, "bad-revision", now)).await;
        };
        if !card.base_allowed(&self.card_base) {
            return store(unavailable(model, repo, Some(rev), "scheme", now)).await;
        }
        let known = {
            let (card, model, rev) = (card.clone(), model.to_owned(), rev.to_owned());
            tokio::task::spawn_blocking(move || card.current(&model, &rev)).await
        };
        if !matches!(known, Ok(false)) {
            return;
        }
        let limits = card.limits();
        let deadline = Instant::now() + limits.total;
        // The base repository's commit, from its own model info on the same source. A base that
        // cannot be pinned (offline, private, no full commit) is left out; the downloaded
        // repository's own files are still read.
        let base = match base_repo(repo, info) {
            Some(b) => self.pin(&b, limits, deadline).await.map(|r| (b, r)),
            None => None,
        };
        let pair = base.as_ref().map(|(b, r)| (b.as_str(), r.as_str()));
        let got = fetch_files(
            &self.source_client,
            &self.card_base,
            plan(repo, rev, pair),
            limits,
            deadline,
        )
        .await;
        store(record_of(model, repo, rev, pair, &got, now)).await;
    }

    /// A public repository's full commit, from its model info.
    async fn pin(&self, repo: &str, limits: Limits, deadline: Instant) -> Option<String> {
        let url = format!("{}/api/models/{repo}", self.card_base);
        let (state, bytes) =
            get_within(&self.source_client, &url, INFO_CAP, limits, deadline).await;
        if state != FileState::Ok {
            return None;
        }
        let info: Value = serde_json::from_slice(&bytes).ok()?;
        if info
            .get("private")
            .is_some_and(|p| p != &Value::Bool(false))
        {
            return None;
        }
        info.get("sha")
            .and_then(Value::as_str)
            .filter(|s| is_pinned_revision(s))
            .map(str::to_ascii_lowercase)
    }

    /// The `cardSettings` block of the evidence answer: the stored record, or null. `None` when
    /// the switch is off (the answer then has no such key).
    pub(super) async fn card_settings_block(&self, model: &str) -> Option<JValue> {
        let card = self.card.clone()?;
        let model = model.to_owned();
        let stored = tokio::task::spawn_blocking(move || card.read(&model))
            .await
            .ok()
            .flatten();
        Some(
            stored
                .and_then(|v| js_json::parse(&v.to_string()).ok())
                .unwrap_or(JValue::Null),
        )
    }
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const REV: &str = "0123456789abcdef0123456789abcdef01234567";
    const BASE_REV: &str = "89abcdef0123456789abcdef0123456789abcdef";

    /// What the loopback hub answers for a path.
    #[derive(Clone)]
    enum Reply {
        Body(u16, Vec<u8>),
        /// A body sent in chunks with no declared length.
        Chunked(Vec<u8>),
        /// The head and the first bytes, then nothing.
        Stall,
        Redirect(String),
    }

    type Seen = Arc<Mutex<Vec<(String, Vec<String>)>>>;

    /// A hub on loopback (tests only): answers from `table`, 404 for the rest, and keeps each
    /// request's target and header names.
    async fn hub(table: HashMap<String, Reply>) -> (String, Seen) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                let table = table.clone();
                let log = Arc::clone(&log);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                    }
                    let head = String::from_utf8_lossy(&buf).to_string();
                    let mut lines = head.lines();
                    let target = lines
                        .next()
                        .and_then(|l| l.split(' ').nth(1))
                        .unwrap_or("")
                        .to_string();
                    let names = lines
                        .filter_map(|l| l.split_once(':'))
                        .map(|(k, _)| k.trim().to_ascii_lowercase())
                        .collect();
                    log.lock().unwrap().push((target.clone(), names));
                    let reply = table
                        .get(&target)
                        .cloned()
                        .unwrap_or(Reply::Body(404, b"{}".to_vec()));
                    match reply {
                        Reply::Body(code, body) => {
                            let head = format!(
                                "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = s.write_all(head.as_bytes()).await;
                            let _ = s.write_all(&body).await;
                        }
                        Reply::Chunked(body) => {
                            let _ = s
                                .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
                                .await;
                            for part in body.chunks(16 * 1024) {
                                let _ = s
                                    .write_all(format!("{:x}\r\n", part.len()).as_bytes())
                                    .await;
                                let _ = s.write_all(part).await;
                                if s.write_all(b"\r\n").await.is_err() {
                                    return;
                                }
                            }
                            let _ = s.write_all(b"0\r\n\r\n").await;
                        }
                        Reply::Stall => {
                            let _ = s
                                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{\"temperature\":")
                                .await;
                            std::future::pending::<()>().await;
                        }
                        Reply::Redirect(to) => {
                            let head = format!(
                                "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = s.write_all(head.as_bytes()).await;
                        }
                    }
                });
            }
        });
        (base, seen)
    }

    /// The production client's settings (mod.rs): no redirects, no proxy, no default headers.
    fn client() -> reqwest::Client {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .unwrap()
    }

    fn quick() -> Limits {
        Limits {
            file: Duration::from_millis(400),
            total: Duration::from_secs(5),
        }
    }

    fn path(repo: &str, rev: &str, file: &str) -> String {
        format!("/api/resolve-cache/models/{repo}/{rev}/{file}")
    }

    fn state_of(got: &[Got], kind: SourceKind) -> FileState {
        got.iter().find(|g| g.want.kind == kind).unwrap().state
    }

    const CARD: &str = "---\nlicense: apache-2.0\n---\n# Synthetic card\n\nRecommended sampling: temperature=0.7, top_p=0.8, top_k=20, min_p=0.05, repetition_penalty=1.05\n";

    #[tokio::test]
    async fn every_file_is_read_at_its_pinned_commit_and_parsed_into_native_fields() {
        let mut table = HashMap::new();
        table.insert(
            path("qa/synthetic-GGUF", REV, "README.md"),
            Reply::Body(200, b"# Quant notes\n\nRun with `--jinja`.\n".to_vec()),
        );
        table.insert(
            path("qa/synthetic", BASE_REV, "README.md"),
            Reply::Body(200, CARD.as_bytes().to_vec()),
        );
        table.insert(
            path("qa/synthetic", BASE_REV, "generation_config.json"),
            Reply::Body(
                200,
                br#"{"do_sample":true,"temperature":0.6,"top_p":0.95,"top_k":20}"#.to_vec(),
            ),
        );
        table.insert(
            path("qa/synthetic", BASE_REV, "config.json"),
            Reply::Body(200, br#"{"max_position_embeddings":32768}"#.to_vec()),
        );
        let (base, seen) = hub(table).await;
        let pair = Some(("qa/synthetic", BASE_REV));
        let wants = plan("qa/synthetic-GGUF", REV, pair);
        assert_eq!(wants.len(), MAX_FILES);
        let deadline = Instant::now() + quick().total;
        let got = fetch_files(&client(), &base, wants, quick(), deadline).await;
        assert_eq!(state_of(&got, SourceKind::QuantReadme), FileState::Ok);
        assert_eq!(state_of(&got, SourceKind::Readme), FileState::Ok);
        assert_eq!(state_of(&got, SourceKind::GenerationConfig), FileState::Ok);
        assert_eq!(state_of(&got, SourceKind::Config), FileState::Ok);
        // 404 for one file leaves the others in place.
        assert_eq!(
            state_of(&got, SourceKind::TokenizerConfig),
            FileState::Missing
        );
        assert_eq!(state_of(&got, SourceKind::ChatTemplate), FileState::Missing);

        let rec = record_of(
            "qa/synthetic-GGUF:Q4_K_M",
            "qa/synthetic-GGUF",
            REV,
            pair,
            &got,
            7,
        );
        assert_eq!(rec["status"], "ok");
        assert_eq!(rec["revision"], REV);
        assert_eq!(rec["baseRevision"], BASE_REV);
        // The structured file wins over body text; top_k, min_p and the repeat penalty are named
        // by the engine's own request keys, since OpenAI-style clients drop them.
        let native = &rec["recommended"]["nativeRequestFields"];
        assert_eq!(native["temperature"], 0.6);
        assert_eq!(native["top_p"], 0.95);
        assert_eq!(native["top_k"], 20.0);
        assert_eq!(native["min_p"], 0.05);
        assert_eq!(native["repeat_penalty"], 1.05);
        let flags: Vec<&str> = rec["recommended"]["serverFlags"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for flag in ["--top-k", "--min-p", "--repeat-penalty"] {
            assert!(flags.contains(&flag), "{flag} in {flags:?}");
        }
        assert_eq!(rec["settings"]["native_context"]["value"], 32768);
        assert_eq!(rec["files"].as_array().unwrap().len(), MAX_FILES);
        assert_eq!(rec["files"][0]["sha256"].as_str().unwrap().len(), 64);
        assert_eq!(rec["files"][4]["state"], "missing");
        // The record carries no card text.
        let text = rec.to_string();
        assert!(
            !text.contains("Synthetic card") && !text.contains("Quant notes"),
            "{text}"
        );

        // Only the six pinned addresses were asked for, and no request carried a credential.
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), MAX_FILES);
        for (target, names) in seen.iter() {
            assert!(
                target.starts_with("/api/resolve-cache/models/qa/synthetic"),
                "{target}"
            );
            assert!(
                target.contains(REV) || target.contains(BASE_REV),
                "{target}"
            );
            for forbidden in ["authorization", "cookie", "proxy-authorization"] {
                assert!(
                    !names.iter().any(|n| n == forbidden),
                    "{forbidden} sent to {target}"
                );
            }
        }
    }

    #[tokio::test]
    async fn an_oversized_file_is_refused_by_its_declared_length_and_while_it_streams() {
        let big = vec![b'a'; SourceKind::GenerationConfig.cap() + 1];
        let mut table = HashMap::new();
        table.insert(
            path("qa/synthetic", REV, "generation_config.json"),
            Reply::Body(200, big.clone()),
        );
        table.insert(
            path("qa/synthetic", REV, "config.json"),
            Reply::Chunked(vec![b'a'; 4 * 1024 * 1024]),
        );
        table.insert(
            path("qa/synthetic", REV, "README.md"),
            Reply::Body(200, CARD.as_bytes().to_vec()),
        );
        let (base, _) = hub(table).await;
        let deadline = Instant::now() + quick().total;
        let got = fetch_files(
            &client(),
            &base,
            plan("qa/synthetic", REV, None),
            quick(),
            deadline,
        )
        .await;
        assert_eq!(
            state_of(&got, SourceKind::GenerationConfig),
            FileState::TooLarge
        );
        assert_eq!(state_of(&got, SourceKind::Config), FileState::TooLarge);
        assert!(got
            .iter()
            .filter(|g| g.state != FileState::Ok)
            .all(|g| g.bytes.is_empty()));
        // The card that fits is still used.
        let rec = record_of("m", "qa/synthetic", REV, None, &got, 1);
        assert_eq!(rec["status"], "ok");
        assert_eq!(rec["files"][1]["state"], "too-large");
        assert_eq!(rec["files"][1]["bytes"], Value::Null);
        assert_eq!(rec["recommended"]["nativeRequestFields"]["top_k"], 20.0);
    }

    #[tokio::test]
    async fn a_slow_body_ends_at_the_request_limit_and_the_fetch_at_its_deadline() {
        let mut table = HashMap::new();
        for file in [
            "README.md",
            "generation_config.json",
            "config.json",
            "tokenizer_config.json",
            "chat_template.jinja",
        ] {
            table.insert(path("qa/synthetic", REV, file), Reply::Stall);
        }
        let (base, seen) = hub(table).await;
        let limits = Limits {
            file: Duration::from_millis(200),
            total: Duration::from_millis(500),
        };
        let started = Instant::now();
        let got = fetch_files(
            &client(),
            &base,
            plan("qa/synthetic", REV, None),
            limits,
            started + limits.total,
        )
        .await;
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        assert!(got
            .iter()
            .all(|g| g.state == FileState::Timeout && g.bytes.is_empty()));
        // After the deadline nothing more is requested.
        assert!(
            seen.lock().unwrap().len() < 5,
            "{}",
            seen.lock().unwrap().len()
        );
        let rec = record_of("m", "qa/synthetic", REV, None, &got, 1);
        assert_eq!(rec["status"], "unavailable");
        assert_eq!(rec["reason"], "timeout");
        assert_eq!(rec["settings"], Value::Null);
    }

    #[tokio::test]
    async fn a_redirect_is_never_followed_on_or_off_the_host() {
        let (other, other_seen) = hub(HashMap::from([(
            "/elsewhere".to_string(),
            Reply::Body(200, br#"{"temperature":0.1}"#.to_vec()),
        )]))
        .await;
        let mut table = HashMap::new();
        table.insert(
            path("qa/synthetic", REV, "generation_config.json"),
            Reply::Redirect(format!("{other}/elsewhere")),
        );
        table.insert(
            path("qa/synthetic", REV, "config.json"),
            Reply::Redirect(path("qa/synthetic", REV, "README.md")),
        );
        let (base, seen) = hub(table).await;
        let deadline = Instant::now() + quick().total;
        let got = fetch_files(
            &client(),
            &base,
            plan("qa/synthetic", REV, None),
            quick(),
            deadline,
        )
        .await;
        assert_eq!(
            state_of(&got, SourceKind::GenerationConfig),
            FileState::Redirect
        );
        assert_eq!(state_of(&got, SourceKind::Config), FileState::Redirect);
        assert!(
            other_seen.lock().unwrap().is_empty(),
            "the other host was contacted"
        );
        // README.md was asked for once (the plan's own request), not a second time by the redirect.
        let readmes = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(t, _)| t.ends_with("/README.md"))
            .count();
        assert_eq!(readmes, 1);
        let rec = record_of("m", "qa/synthetic", REV, None, &got, 1);
        assert_eq!(rec["status"], "unavailable");
        assert_eq!(rec["reason"], "missing");
    }

    #[tokio::test]
    async fn an_unpinned_revision_or_odd_repository_is_never_requested() {
        let (base, seen) = hub(HashMap::new()).await;
        for (repo, rev) in [
            ("qa/synthetic", "main"),
            ("qa/synthetic", "0123456"),
            ("qa/synthetic", "0123456789abcdef0123456789abcdef0123456z"),
            (
                "qa/synthetic",
                "0123456789abcdef0123456789abcdef01234567/../x",
            ),
            ("qa/../synthetic", REV),
            ("qa/synthetic/extra", REV),
            ("qa/synthetic?x=1", REV),
            ("qa/synthetic:Q4", REV),
        ] {
            assert_eq!(
                file_url(&base, repo, rev, SourceKind::Readme),
                None,
                "{repo} {rev}"
            );
            let deadline = Instant::now() + quick().total;
            let got = fetch_files(&client(), &base, plan(repo, rev, None), quick(), deadline).await;
            assert!(got.iter().all(|g| g.state == FileState::Status));
        }
        assert!(seen.lock().unwrap().is_empty());
        // An unreachable source is its own state.
        let dead = "http://127.0.0.1:9";
        let deadline = Instant::now() + quick().total;
        let got = fetch_files(
            &client(),
            dead,
            plan("qa/synthetic", REV, None),
            quick(),
            deadline,
        )
        .await;
        assert!(got
            .iter()
            .all(|g| matches!(g.state, FileState::Unreachable | FileState::Timeout)));
    }

    #[test]
    fn only_https_or_the_qa_source_and_a_plain_other_base_model() {
        assert!(base_allowed("https://huggingface.co", false));
        assert!(!base_allowed("http://huggingface.co", false));
        assert!(base_allowed("http://127.0.0.1:1", true));
        assert!(!base_allowed("ftp://127.0.0.1:1", true));
        assert!(!base_allowed("file:///etc", true));
        let info =
            |v: &str| js_json::parse(&format!(r#"{{"cardData":{{"base_model":{v}}}}}"#)).unwrap();
        assert_eq!(
            base_repo("qa/q", &info(r#""qa/base""#)),
            Some("qa/base".into())
        );
        assert_eq!(
            base_repo("qa/q", &info(r#"["qa/base","qa/other"]"#)),
            Some("qa/base".into())
        );
        assert_eq!(base_repo("qa/q", &info(r#""qa/q""#)), None);
        assert_eq!(
            base_repo("qa/q", &info(r#""https://example.test/qa/base""#)),
            None
        );
        assert_eq!(base_repo("qa/q", &info(r#""../base""#)), None);
        assert_eq!(base_repo("qa/q", &info("7")), None);
        assert_eq!(base_repo("qa/q", &js_json::parse("{}").unwrap()), None);
        // The plan never grows past its fixed list.
        assert_eq!(plan("qa/q", REV, None).len(), 5);
        assert_eq!(
            plan("qa/q", REV, Some(("qa/base", BASE_REV))).len(),
            MAX_FILES
        );
    }

    #[test]
    fn the_store_is_atomic_revision_keyed_and_keeps_a_good_record() {
        let d = tempfile::tempdir().unwrap();
        let card = CardFetch::new(store_path(d.path(), "sfx"), true);
        assert!(card.read("m").is_none());
        assert!(!card.current("m", REV));
        let mut ok = unavailable("m", "qa/q", Some(REV), "x", 1);
        ok["status"] = json!("ok");
        ok["reason"] = Value::Null;
        card.write("m", &ok).unwrap();
        assert!(card.current("m", REV));
        assert!(!card.current("m", BASE_REV));
        assert!(!card.current("other", REV));
        // A later failure does not replace it.
        card.write("m", &unavailable("m", "qa/q", None, "hub-unreachable", 2))
            .unwrap();
        assert_eq!(card.read("m").unwrap()["status"], "ok");
        // A failure with nothing stored is recorded with its reason.
        card.write("n", &unavailable("n", "qa/q", None, "hub-unreachable", 2))
            .unwrap();
        assert_eq!(card.read("n").unwrap()["reason"], "hub-unreachable");
        // Private files, hashed names, no temporary file left.
        use std::os::unix::fs::PermissionsExt;
        let dir = store_path(d.path(), "sfx");
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 2);
        for n in &names {
            assert!(n.len() == 69 && n.ends_with(".json"), "{n}");
            assert_eq!(
                std::fs::metadata(dir.join(n)).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        // A credential-shaped record is not stored as it is.
        let mut leak = ok.clone();
        leak["repo"] = json!("Bearer abcdefgh12345678");
        card.write("leak", &leak).unwrap();
        let stored = card.read("leak").unwrap();
        assert_eq!(stored["status"], "unavailable");
        assert_eq!(stored["reason"], "refused-content");
        assert!(!stored.to_string().contains("Bearer"));
        // A link in place of a record is not followed; a record of another model's name is not read.
        let secret = d.path().join("secret.json");
        std::fs::write(&secret, ok.to_string()).unwrap();
        std::os::unix::fs::symlink(&secret, dir.join(format!("{}.json", ev::sha(b"linked"))))
            .unwrap();
        assert!(card.read("linked").is_none());
        std::fs::write(
            dir.join(format!("{}.json", ev::sha(b"swapped"))),
            ok.to_string(),
        )
        .unwrap();
        assert!(card.read("swapped").is_none());
    }
}
