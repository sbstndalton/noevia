//! noevia#1318 slice 10: the native download job table and the transfers (`downloader.py`'s
//! `DownloadManager`), behind `GET /api/v1/downloads`, `POST /api/v1/downloads`,
//! `POST /api/v1/downloads/{job_id}/cancel`, `POST /api/v1/downloads/clear` and
//! `POST /api/v1/sections/{name}/draft-heads/download`.
//!
//! The five routes move together because they share one in-memory job table. A start is still
//! planned by the Python child (its validation, Hugging Face lookups, URL `HEAD` and destination
//! names): the parent sends the request on with `x-noevia-download-plan: 1`, the child runs the
//! route without queueing and answers `{"status", "body", "jobs"}`, and this side queues `jobs`
//! exactly as `DownloadManager._make_job` would, then answers the route's own status and body.
//!
//! Every place `downloader.py` reads `time.time()`, this reads the injected clock.
pub(crate) mod engine;
pub mod pyfmt;
mod store;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};

/// `PARALLEL_CHUNKS`.
pub const PARALLEL_CHUNKS: i64 = 8;
/// `PARALLEL_MIN_SIZE`.
pub const PARALLEL_MIN_SIZE: i64 = 32 * 1024 * 1024;
/// `SPEED_SAMPLE_INTERVAL_S`.
const SPEED_SAMPLE_INTERVAL_S: f64 = 0.5;
/// `SPEED_SAMPLE_MAX`.
const SPEED_SAMPLE_MAX: usize = 120;
/// The planning request header the child recognises (never forwarded from a client).
pub const PLAN_HEADER: &str = "x-noevia-download-plan";
/// The largest planning answer read from the child.
pub const PLAN_CAP: usize = 8 * 1024 * 1024;
/// Most files one start may queue (a sharded repo lists a few dozen).
pub const PLAN_FILES_CAP: usize = 1024;
/// noevia#1960: a body with no declared size (no `Content-Length` on the HEAD or the GET) is
/// abandoned once it passes 64 GiB. Hugging Face refuses files over 50 GB, so no Hub file is
/// cut short; a URL download of an undeclared larger file fails instead of filling the disk.
pub const UNKNOWN_SIZE_CAP: i64 = 64 * 1024 * 1024 * 1024;
/// Most jobs held. Python keeps every job until it is cleared; past this a start answers 503.
pub const JOB_CAP: usize = 4096;

/// The one origin that may receive the Hugging Face token (`hf.is_token_origin`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenOrigin {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

impl TokenOrigin {
    /// `https://huggingface.co` (port 443).
    pub fn hub() -> Self {
        Self {
            scheme: "https".into(),
            host: "huggingface.co".into(),
            port: 443,
        }
    }

    /// `hf.is_token_origin(url)`.
    pub fn allows(&self, url: &str) -> bool {
        if url.chars().any(char::is_whitespace) {
            return false;
        }
        let Ok(parsed) = reqwest::Url::parse(url) else {
            return false;
        };
        parsed.scheme() == self.scheme
            && parsed.host_str() == Some(self.host.as_str())
            && parsed.port_or_known_default() == Some(self.port)
            && parsed.username().is_empty()
            && parsed.password().is_none()
    }
}

/// Where the native job table writes and what it may send.
pub struct Config {
    /// `settings.models_dir` as configured (`MODELS_DIR`).
    pub models_dir: String,
    /// `DATA_DIR/model_loader.db`, for `db.record_download` and the token.
    pub database: PathBuf,
    /// `settings.max_concurrent_downloads`.
    pub max_concurrent: usize,
    pub token_origin: TokenOrigin,
    /// `PARALLEL_MIN_SIZE` (tests lower it).
    pub parallel_min: i64,
    /// noevia#1960: the most a single-stream body without a declared size may write
    /// ([`UNKNOWN_SIZE_CAP`]; tests lower it).
    pub unknown_cap: i64,
    /// `time.time()`.
    pub clock: fn() -> f64,
}

fn wall() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

impl Config {
    pub fn production(models_dir: String, data_dir: &str, max_concurrent: usize) -> Self {
        Self {
            models_dir,
            database: PathBuf::from(data_dir).join("model_loader.db"),
            max_concurrent,
            token_origin: TokenOrigin::hub(),
            parallel_min: PARALLEL_MIN_SIZE,
            unknown_cap: UNKNOWN_SIZE_CAP,
            clock: wall,
        }
    }
}

/// `ChunkState`.
#[derive(Debug, Clone)]
struct Chunk {
    idx: i64,
    start: i64,
    end: i64,
    downloaded: i64,
    samples: Vec<(f64, i64)>,
}

impl Chunk {
    fn size(&self) -> i64 {
        self.end - self.start + 1
    }
    fn status(&self) -> &'static str {
        if self.downloaded >= self.size() {
            "done"
        } else if self.downloaded == 0 {
            "pending"
        } else {
            "downloading"
        }
    }
    #[allow(clippy::cast_precision_loss)]
    fn pct(&self) -> f64 {
        let s = self.size();
        if s != 0 {
            (self.downloaded as f64 / s as f64 * 100.0).min(100.0)
        } else {
            0.0
        }
    }
}

/// What a caller injects to read free bytes on the models folder (defaults to `statvfs`).
pub type FreeSpace = Arc<dyn Fn(&std::path::Path) -> Option<u128> + Send + Sync>;

/// Production `statvfs` free-space lookup (`f_bavail * f_frsize`).
pub fn statvfs_free_space() -> FreeSpace {
    Arc::new(|path: &std::path::Path| {
        let stats = rustix::fs::statvfs(path).ok()?;
        Some(u128::from(stats.f_bavail) * u128::from(stats.f_frsize))
    })
}

/// Split `total` bytes into `n` contiguous inclusive ranges (`i64`, safe well past 32 GiB).
pub fn plan_chunks(total: i64, n: i64) -> Vec<(i64, i64)> {
    if total <= 0 || n <= 0 {
        return Vec::new();
    }
    let count = n.min(total);
    let chunk = total.div_euclid(count);
    (0..count)
        .map(|i| {
            let start = i * chunk;
            let end = if i < count - 1 {
                start + chunk - 1
            } else {
                total - 1
            };
            (start, end)
        })
        .collect()
}

/// Control signal sent from the job table to a running transfer worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Control {
    Run,
    Pause,
    Cancel,
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseOutcome {
    Paused,
    NotFound,
    NotPausable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeOutcome {
    Resumed,
    NotFound,
    NotResumable,
    Deleting,
    FileChanged { saved_bytes: i64, new_bytes: i64 },
    NoSpace { needed: u128, free: u128 },
    Failed(String),
}

/// The mutable part of `DownloadJob`.
#[derive(Debug, Clone)]
struct State {
    status: &'static str,
    error: Option<String>,
    total: i64,
    downloaded: i64,
    started_at: Option<f64>,
    completed_at: Option<f64>,
    chunks: Vec<Chunk>,
    parallel: bool,
    samples: Vec<(f64, i64)>,
    validator: String,
    expected_sha256: Option<String>,
    changed: bool,
    resume_on_start: bool,
    was_resumed: bool,
    /// `Some(true)` once SHA-256 verified before install; `Some(false)` when installed without
    /// any publisher SHA-256; `None` for unfinished or legacy fixture jobs.
    checksum_checked: Option<bool>,
}

impl State {
    fn plain(status: &'static str, total: i64) -> Self {
        Self {
            status,
            error: None,
            total,
            downloaded: 0,
            started_at: None,
            completed_at: None,
            chunks: Vec::new(),
            parallel: false,
            samples: Vec::new(),
            validator: String::new(),
            expected_sha256: None,
            changed: false,
            resume_on_start: false,
            was_resumed: false,
            checksum_checked: None,
        }
    }
}

/// Setup record deferred until all shards of a queued model finish downloading.
#[cfg(feature = "native-download-plan")]
pub(super) struct PendingSetup {
    pub(super) setup: crate::setup::Setup,
    pub(super) state: Mutex<PendingSetupState>,
}

#[cfg(feature = "native-download-plan")]
pub(super) struct PendingSetupState {
    pub(super) remaining: usize,
    pub(super) aborted: bool,
}

/// `DownloadJob`.
pub struct Job {
    id: String,
    repo_id: String,
    filename: String,
    url: String,
    dest: String,
    temp: String,
    state: Mutex<State>,
    control: tokio::sync::watch::Sender<Control>,
    stopped: tokio::sync::watch::Sender<u64>,
    /// noevia#1959: the directory handle the transfer opened (set once it starts).
    place: std::sync::OnceLock<Arc<engine::Place>>,
    /// Deferred placement setup record saved only once all shards for the section finish.
    #[cfg(feature = "native-download-plan")]
    pending_setup: Mutex<Option<Arc<PendingSetup>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `(b1 - b0) / dt` over the samples within 5 s of `now`, else 0.0.
#[allow(clippy::cast_precision_loss)]
fn speed(samples: &[(f64, i64)], now: f64) -> f64 {
    let window: Vec<&(f64, i64)> = samples.iter().filter(|(t, _)| now - t <= 5.0).collect();
    let (Some((t0, b0)), Some((t1, b1))) = (window.first(), window.last()) else {
        return 0.0;
    };
    if window.len() < 2 {
        return 0.0;
    }
    let dt = t1 - t0;
    if dt > 0.0 {
        (b1 - b0) as f64 / dt
    } else {
        0.0
    }
}

fn speed_h(s: f64) -> String {
    if s > 0.0 {
        format!("{}/s", pyfmt::human_bytes(s.trunc()))
    } else {
        "—".into()
    }
}

fn opt_float(v: Option<f64>) -> String {
    v.map_or_else(|| "null".into(), pyfmt::float)
}

impl State {
    #[allow(clippy::cast_precision_loss)]
    fn pct(&self) -> f64 {
        if self.total <= 0 {
            return 0.0;
        }
        (100.0 * self.downloaded as f64 / self.total as f64).min(100.0)
    }

    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    fn eta(&self, s: f64) -> Option<i64> {
        if s <= 0.0 || self.total <= 0 {
            return None;
        }
        let remaining = (self.total - self.downloaded) as f64;
        Some(((remaining / s).trunc() as i64).max(0))
    }

    /// `speed_history_mbps[-60:]`.
    #[allow(clippy::cast_precision_loss)]
    fn history(&self) -> Vec<f64> {
        let mut out = Vec::new();
        for pair in self.samples.windows(2) {
            if let [(t0, b0), (t1, b1)] = pair {
                let dt = t1 - t0;
                if dt > 0.0 {
                    out.push((b1 - b0) as f64 / dt / (1024.0 * 1024.0));
                }
            }
        }
        let skip = out.len().saturating_sub(60);
        out.split_off(skip)
    }

    /// `_note_progress(job, delta)`.
    fn progress(&mut self, delta: i64, now: f64) {
        self.downloaded += delta;
        if self
            .samples
            .last()
            .is_none_or(|(t, _)| now - t >= SPEED_SAMPLE_INTERVAL_S)
        {
            self.samples.push((now, self.downloaded));
            if self.samples.len() > SPEED_SAMPLE_MAX {
                let cut = self.samples.len() - SPEED_SAMPLE_MAX;
                self.samples.drain(..cut);
            }
        }
    }

    /// `_restart(job)`.
    fn restart(&mut self, now: f64) {
        self.downloaded = 0;
        self.samples = vec![(now, 0)];
    }
}

impl Job {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn active(&self) -> bool {
        matches!(self.state().status, "queued" | "downloading")
    }

    /// `api._job(j)` as FastAPI writes it.
    fn render(&self, now: f64) -> String {
        let s = self.state().clone();
        let sp = speed(&s.samples, now);
        let eta = s.eta(sp);
        let history: Vec<String> = s.history().into_iter().map(pyfmt::float).collect();
        let chunks: Vec<String> = s
            .chunks
            .iter()
            .map(|c| {
                format!(
                    "{{\"index\":{},\"pct\":{},\"status\":{},\"speed\":{}}}",
                    c.idx,
                    pyfmt::float(pyfmt::round1(c.pct())),
                    pyfmt::string(c.status()),
                    pyfmt::float(speed(&c.samples, now))
                )
            })
            .collect();
        let extra_changed = if s.changed { ",\"changed\":true" } else { "" };
        let extra_checksum = if s.status == "done" && s.checksum_checked == Some(false) {
            ",\"checksumMissing\":true"
        } else {
            ""
        };
        format!(
            "{{\"id\":{},\"repo\":{},\"filename\":{},\"status\":{},\"error\":{},\"bytes\":{},\"downloaded\":{},\"pct\":{},\"speed\":{},\"speedH\":{},\"eta\":{},\"etaH\":{},\"startedAt\":{},\"completedAt\":{},\"parallel\":{},\"history\":[{}],\"chunks\":[{}]{extra_changed}{extra_checksum}}}",
            pyfmt::string(&self.id),
            pyfmt::string(&self.repo_id),
            pyfmt::string(&self.filename),
            pyfmt::string(s.status),
            s.error.as_deref().map_or_else(|| "null".into(), pyfmt::string),
            s.total,
            s.downloaded,
            pyfmt::float(pyfmt::round1(s.pct())),
            pyfmt::float(sp),
            pyfmt::string(&speed_h(sp)),
            eta.map_or_else(|| "null".into(), |e| e.to_string()),
            pyfmt::string(&pyfmt::eta_h(eta)),
            opt_float(s.started_at),
            opt_float(s.completed_at),
            s.parallel,
            history.join(","),
            chunks.join(",")
        )
    }

    fn notify_stopped(&self) {
        let cur = *self.stopped.borrow();
        let _ = self.stopped.send(cur.wrapping_add(1));
    }

    fn to_persisted(&self) -> Option<store::PersistedJob> {
        let s = self.state();
        let keep = matches!(s.status, "queued" | "downloading" | "paused")
            || (s.status == "error"
                && (s.downloaded > 0 || s.changed || s.parallel || !s.chunks.is_empty()));
        if !keep {
            return None;
        }
        Some(store::PersistedJob {
            id: self.id.clone(),
            repo_id: self.repo_id.clone(),
            filename: self.filename.clone(),
            url: self.url.clone(),
            dest: self.dest.clone(),
            temp: self.temp.clone(),
            status: s.status.to_owned(),
            error: s.error.clone(),
            total: s.total,
            downloaded: s.downloaded,
            started_at: s.started_at,
            completed_at: s.completed_at,
            parallel: s.parallel,
            chunks: s
                .chunks
                .iter()
                .map(|c| store::PersistedChunk {
                    idx: c.idx,
                    start: c.start,
                    end: c.end,
                    downloaded: c.downloaded,
                })
                .collect(),
            validator: s.validator.clone(),
            expected_sha256: s.expected_sha256.clone(),
            changed: s.changed,
            resume_on_start: s.resume_on_start || matches!(s.status, "queued" | "downloading"),
            was_resumed: s.was_resumed,
        })
    }
}

/// One file the child's plan would have queued (`_make_job`'s arguments).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub repo_id: String,
    pub filename: String,
    pub url: String,
    pub total_bytes: i64,
}

/// The child's planning answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub status: u16,
    pub body: String,
    pub jobs: Vec<Planned>,
}

/// Reads `{"status", "body", "jobs"}`; `None` for anything else.
pub fn parse_plan(bytes: &[u8]) -> Option<Plan> {
    if bytes.len() > PLAN_CAP {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let object = value.as_object()?;
    let status = u16::try_from(object.get("status")?.as_u64()?).ok()?;
    if !(100..=599).contains(&status) {
        return None;
    }
    let body = object.get("body")?.as_str()?.to_owned();
    let list = object.get("jobs")?.as_array()?;
    if list.len() > PLAN_FILES_CAP || (status != 200 && !list.is_empty()) {
        return None;
    }
    let mut jobs = Vec::with_capacity(list.len());
    for job in list {
        let job = job.as_object()?;
        let text = |key: &str| job.get(key)?.as_str().map(str::to_owned);
        jobs.push(Planned {
            repo_id: text("repo_id")?,
            filename: text("filename")?,
            url: text("url")?,
            total_bytes: job.get("total_bytes")?.as_i64()?,
        });
    }
    Some(Plan { status, body, jobs })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Queued {
    Done,
    /// `safe_dest` raised (Python's 500).
    Raised,
    /// More than [`JOB_CAP`] jobs would be held.
    Full,
    /// noevia#1972: a running delete may remove one of the destinations (409, nothing queued).
    Deleting,
    /// Existing paused/errored job for this destination has a changed file at the publisher (409).
    Changed,
    /// Not enough free space on the models folder before starting (507, nothing queued).
    NoSpace { needed: u128, free: u128 },
}

/// The 409 detail for [`Queued::Deleting`] (Python's `downloader.DELETE_IN_PROGRESS`).
pub const DELETE_IN_PROGRESS: &str = "A delete is removing that folder right now; nothing was queued. Try again when it has finished.";

/// noevia#1972: models-relative folders and files a running delete may remove; released on drop.
/// noevia#1984: or the whole models folder ([`Downloads::reserve_all`]).
pub struct Reservation {
    table: Arc<Downloads>,
    rels: Vec<String>,
    whole: bool,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let _jobs = lock(&self.table.jobs);
        let mut reserved = lock(&self.table.reserved);
        for rel in &self.rels {
            if let Some(i) = reserved.rels.iter().position(|r| r == rel) {
                reserved.rels.remove(i);
            }
        }
        if self.whole {
            reserved.whole = reserved.whole.saturating_sub(1);
        }
    }
}

/// What running deletes hold against new downloads.
#[derive(Default)]
struct Reserved {
    /// Normalised models-relative folders and files (one entry per holder).
    rels: Vec<String>,
    /// noevia#1984: holders of the whole table (forwarded Python deletes), matching every path.
    whole: usize,
}

/// `posixpath.normpath` of a models-relative path.
fn rel_norm(rel: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    }
}

/// Serialization state for `downloads-state.json`.
/// Strict lock order across the table: `persist_lock -> jobs -> reserved -> job.state`.
#[derive(Default)]
struct PersistState {
    last_write: Option<std::time::Instant>,
}

/// Validates that restored parallel chunk ranges are bounded, non-negative, contiguous,
/// non-overlapping, and backed by an exact-size `.download` file.
fn validate_restored_chunks(
    chunks: &[store::PersistedChunk],
    total: i64,
    disk_len: i64,
) -> Option<Vec<Chunk>> {
    if chunks.is_empty()
        || chunks.len() > usize::try_from(PARALLEL_CHUNKS).unwrap_or(8)
        || total <= 0
        || disk_len != total
    {
        return None;
    }
    let mut expected_start = 0i64;
    let mut out = Vec::with_capacity(chunks.len());
    for (i, c) in chunks.iter().enumerate() {
        if c.start != expected_start || c.end < c.start || c.end >= total || c.downloaded < 0 {
            return None;
        }
        let size = c.end.checked_sub(c.start)?.checked_add(1)?;
        if c.downloaded > size {
            return None;
        }
        out.push(Chunk {
            idx: i64::try_from(i).unwrap_or(0),
            start: c.start,
            end: c.end,
            downloaded: c.downloaded,
            samples: Vec::new(),
        });
        expected_start = c.end.checked_add(1)?;
    }
    if expected_start != total {
        return None;
    }
    Some(out)
}

/// The job table (`DownloadManager`).
pub struct Downloads {
    config: Config,
    /// Strict lock order: `persist_lock -> jobs -> reserved -> job.state`.
    persist_lock: Mutex<PersistState>,
    jobs: Mutex<Vec<Arc<Job>>>,
    /// noevia#1972: what running deletes hold. Always locked after `jobs`, so a start and a
    /// delete's reservation are ordered: either the delete sees the job, or the start sees the
    /// reservation.
    reserved: Mutex<Reserved>,
    permits: Arc<tokio::sync::Semaphore>,
    http: engine::Http,
    ids: std::collections::hash_map::RandomState,
    serial: std::sync::atomic::AtomicU64,
    free_space: Mutex<FreeSpace>,
    running_workers: std::sync::atomic::AtomicUsize,
    workers_idle: tokio::sync::Notify,
    state_corrupt: Mutex<Option<String>>,
    #[cfg(feature = "native-download-plan")]
    planner: std::sync::OnceLock<crate::download_plan::Planner>,
    #[cfg(feature = "native-download-plan")]
    cards: std::sync::OnceLock<Arc<crate::card::Cards>>,
}

impl Downloads {
    pub fn new(config: Config) -> Result<Arc<Self>, &'static str> {
        if config.max_concurrent == 0 {
            return Err("max concurrent downloads must be at least 1");
        }
        let (persisted, corrupt) = match store::load_jobs(&config.database) {
            store::LoadResult::Absent => (Vec::new(), None),
            store::LoadResult::Loaded(list) => (list, None),
            store::LoadResult::Corrupt(reason) => (Vec::new(), Some(reason)),
        };
        let mut restored: Vec<Arc<Job>> = Vec::with_capacity(persisted.len().min(JOB_CAP));
        for p in persisted {
            if restored.len() >= JOB_CAP {
                break;
            }
            if p.id.is_empty() || restored.iter().any(|j| j.id == p.id) {
                continue;
            }
            if !p.url.starts_with("http://") && !p.url.starts_with("https://") {
                continue;
            }
            let dest = match pyfmt::safe_dest(&config.models_dir, &p.filename) {
                pyfmt::Dest::Inside(d) if d == p.dest => d,
                _ => continue,
            };
            // Deduplicate: at most one non-terminal job per destination.
            if restored.iter().any(|j| j.dest == dest) {
                continue;
            }
            let status: &'static str = match p.status.as_str() {
                "paused" => "paused",
                "error" => "error",
                "queued" | "downloading" => "queued",
                _ => continue,
            };
            let disk_len = engine::Place::open(&config.models_dir, &dest)
                .ok()
                .flatten()
                .and_then(|place| place.temp_len().ok())
                .map(|n| i64::try_from(n).unwrap_or(i64::MAX))
                .unwrap_or(0);
            let mut restored_validator = p.validator;
            let (chunks, parallel, downloaded) = if p.parallel && !p.chunks.is_empty() {
                match validate_restored_chunks(&p.chunks, p.total, disk_len) {
                    Some(valid) => {
                        let sum: i64 = valid.iter().map(|c| c.downloaded).sum();
                        (valid, true, sum)
                    }
                    None => {
                        // R2-B1: never leave a preallocated sparse parallel part behind when
                        // downgrading to non-parallel, or single() could mistake zeros for data.
                        if let Ok(Some(place)) = engine::Place::open(&config.models_dir, &dest) {
                            place.remove(&place.temp);
                            place.drop_validator();
                        }
                        restored_validator.clear();
                        (Vec::new(), false, 0)
                    }
                }
            } else {
                (Vec::new(), false, p.downloaded.min(disk_len).max(0))
            };
            let temp = pyfmt::temp_path(&dest);
            let resume_on_start = status == "queued" && p.resume_on_start;
            restored.push(Arc::new(Job {
                id: p.id,
                repo_id: p.repo_id,
                filename: p.filename,
                url: p.url,
                dest,
                temp,
                state: Mutex::new(State {
                    status,
                    error: p.error,
                    total: p.total,
                    downloaded,
                    started_at: p.started_at,
                    completed_at: p.completed_at,
                    chunks,
                    parallel,
                    samples: Vec::new(),
                    validator: restored_validator,
                    expected_sha256: p.expected_sha256,
                    changed: p.changed,
                    resume_on_start,
                    was_resumed: p.was_resumed || downloaded > 0,
                    checksum_checked: None,
                }),
                control: tokio::sync::watch::channel(Control::Run).0,
                stopped: tokio::sync::watch::channel(0).0,
                place: std::sync::OnceLock::new(),
                #[cfg(feature = "native-download-plan")]
                pending_setup: Mutex::new(None),
            }));
        }
        Ok(Arc::new(Self {
            permits: Arc::new(tokio::sync::Semaphore::new(config.max_concurrent)),
            http: engine::Http::new()?,
            config,
            persist_lock: Mutex::new(PersistState::default()),
            jobs: Mutex::new(restored),
            reserved: Mutex::new(Reserved::default()),
            ids: std::collections::hash_map::RandomState::new(),
            serial: std::sync::atomic::AtomicU64::new(0),
            free_space: Mutex::new(statvfs_free_space()),
            running_workers: std::sync::atomic::AtomicUsize::new(0),
            workers_idle: tokio::sync::Notify::new(),
            state_corrupt: Mutex::new(corrupt),
            #[cfg(feature = "native-download-plan")]
            planner: std::sync::OnceLock::new(),
            #[cfg(feature = "native-download-plan")]
            cards: std::sync::OnceLock::new(),
        }))
    }

    /// Returns any corruption error detected when loading `downloads-state.json` at startup.
    pub fn state_corrupt(&self) -> Option<String> {
        lock(&self.state_corrupt).clone()
    }

    /// Override the free-space reader (used by tests without filling a real disk).
    pub fn set_free_space(&self, reader: FreeSpace) {
        *lock(&self.free_space) = reader;
    }

    pub(crate) fn free_bytes(&self) -> Option<u128> {
        let reader = lock(&self.free_space).clone();
        reader(std::path::Path::new(&self.config.models_dir))
    }

    /// Persist immediately under `persist_lock -> jobs` (strict single-writer ordering).
    pub(crate) fn persist(&self) {
        let mut guard = lock(&self.persist_lock);
        let snapshot: Vec<store::PersistedJob> = lock(&self.jobs)
            .iter()
            .filter_map(|j| j.to_persisted())
            .collect();
        if let Err(e) = store::save_jobs(&self.config.database, &snapshot) {
            crate::sqlite_read::log_once("downloads-state-save", &e);
        }
        guard.last_write = Some(std::time::Instant::now());
    }

    /// Persist at most about once per second during steady transfer (always after `sync_data`).
    pub(crate) fn persist_throttled(&self) {
        let mut guard = lock(&self.persist_lock);
        if guard
            .last_write
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(1))
        {
            return;
        }
        let snapshot: Vec<store::PersistedJob> = lock(&self.jobs)
            .iter()
            .filter_map(|j| j.to_persisted())
            .collect();
        if let Err(e) = store::save_jobs(&self.config.database, &snapshot) {
            crate::sqlite_read::log_once("downloads-state-save", &e);
        }
        guard.last_write = Some(std::time::Instant::now());
    }

    fn spawn_worker(self: &Arc<Self>, job: Arc<Job>, is_resume: bool) {
        self.running_workers
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let me = self.clone();
        crate::work::spawn(async move {
            struct Guard(Arc<Downloads>);
            impl Drop for Guard {
                fn drop(&mut self) {
                    if self
                        .0
                        .running_workers
                        .fetch_sub(1, std::sync::atomic::Ordering::SeqCst)
                        == 1
                    {
                        self.0.workers_idle.notify_waiters();
                    }
                }
            }
            let _guard = Guard(me.clone());
            me.run(job, is_resume).await;
        });
    }

    /// True only when the job actually has prior transfer metadata or partial bytes on disk.
    fn has_prior_state(&self, job: &Job) -> bool {
        let has_meta = {
            let s = job.state();
            !s.validator.is_empty() || s.expected_sha256.is_some() || s.downloaded > 0
        };
        if has_meta {
            return true;
        }
        engine::Place::open(&self.config.models_dir, &job.dest)
            .ok()
            .flatten()
            .and_then(|p| p.temp_len().ok())
            .is_some_and(|n| n > 0)
    }

    /// Resume jobs that were running when the manager last shut down cleanly.
    /// Paused jobs stay paused and errored jobs stay errored.
    /// R2-B2: 0-byte queued jobs with no validator/sum/part start fresh (`is_resume = false`).
    pub fn resume_saved(self: &Arc<Self>) {
        let to_resume: Vec<(Arc<Job>, bool)> = lock(&self.jobs)
            .iter()
            .filter(|j| {
                let s = j.state();
                s.status == "queued" && s.resume_on_start
            })
            .cloned()
            .map(|j| {
                let is_resume = self.has_prior_state(&j);
                (j, is_resume)
            })
            .collect();
        for (job, is_resume) in to_resume {
            self.spawn_worker(job, is_resume);
        }
    }

    #[cfg(feature = "native-download-plan")]
    pub fn set_planner(&self, planner: crate::download_plan::Planner) -> Result<(), &'static str> {
        self.planner
            .set(planner)
            .map_err(|_| "download planner already installed")
    }
    #[cfg(feature = "native-download-plan")]
    pub(crate) fn planner(&self) -> Option<&crate::download_plan::Planner> {
        self.planner.get()
    }
    /// The card fetcher the planning routes (and a finished download) use.
    #[cfg(feature = "native-download-plan")]
    pub fn set_cards(&self, cards: crate::card::Cards) -> Result<(), &'static str> {
        self.cards
            .set(Arc::new(cards))
            .map_err(|_| "card fetcher already installed")
    }
    #[cfg(feature = "native-download-plan")]
    pub fn cards(&self) -> Option<Arc<crate::card::Cards>> {
        self.cards.get().cloned()
    }
    #[cfg(feature = "native-download-plan")]
    pub fn models_dir(&self) -> &str {
        &self.config.models_dir
    }

    fn now(&self) -> f64 {
        (self.config.clock)()
    }

    /// `uuid.uuid4().hex[:12]`: 48 unpredictable bits per process, unique in the table.
    fn new_id(&self, jobs: &[Arc<Job>]) -> String {
        use std::hash::BuildHasher;
        loop {
            let n = self
                .serial
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let hash = self.ids.hash_one((n, std::process::id()));
            let id = format!("{:012x}", hash & 0xffff_ffff_ffff);
            if !jobs.iter().any(|j| j.id == id) {
                return id;
            }
        }
    }

    /// `manager.snapshot()`: active first, then the most recent.
    fn snapshot(&self) -> Vec<Arc<Job>> {
        let mut jobs: Vec<Arc<Job>> = lock(&self.jobs).clone();
        let key = |j: &Arc<Job>| {
            let s = j.state();
            let rank = match s.status {
                "downloading" => 0,
                "queued" => 1,
                "paused" => 2,
                _ => 3,
            };
            let when = s
                .completed_at
                .filter(|t| *t != 0.0)
                .or(s.started_at.filter(|t| *t != 0.0))
                .unwrap_or(0.0);
            (rank, -when)
        };
        jobs.sort_by(|a, b| {
            let (ra, wa) = key(a);
            let (rb, wb) = key(b);
            ra.cmp(&rb)
                .then(wa.partial_cmp(&wb).unwrap_or(std::cmp::Ordering::Equal))
        });
        jobs
    }

    /// `GET /api/v1/downloads`: `{"jobs": [...], "capabilities": {"pause": true}}`.
    /// Never silently hides a corrupt state file (`stateError` present only if load failed).
    pub fn list(&self) -> String {
        let now = self.now();
        let jobs: Vec<String> = self.snapshot().iter().map(|j| j.render(now)).collect();
        let state_err = lock(&self.state_corrupt)
            .as_deref()
            .map(|msg| format!(",\"stateError\":{}", pyfmt::string(msg)))
            .unwrap_or_default();
        format!(
            "{{\"jobs\":[{}],\"capabilities\":{{\"pause\":true}}{state_err}}}",
            jobs.join(",")
        )
    }

    /// The `activeDownloads` count `GET /api/v1/overview` reports.
    pub fn active(&self) -> usize {
        lock(&self.jobs).iter().filter(|j| j.active()).count()
    }

    /// noevia#1966: the destinations of queued, running, and paused jobs relative to the models
    /// folder, so a delete never removes a part that a running or paused download owns.
    pub fn active_destinations(&self) -> Vec<String> {
        let prefix = format!("{}/", self.config.models_dir.trim_end_matches('/'));
        lock(&self.jobs)
            .iter()
            .filter(|j| {
                matches!(j.state().status, "queued" | "downloading" | "paused")
            })
            .filter_map(|j| j.dest.strip_prefix(&prefix).map(str::to_owned))
            .collect()
    }

    /// Lock-free check against an already-locked job slice (strict lock order: `jobs -> job.state`).
    /// Includes queued, downloading, paused, and resumable error jobs with kept parts.
    fn other_job_uses_dest_locked(jobs: &[Arc<Job>], dest: &str, exclude_id: &str) -> bool {
        jobs.iter().any(|j| {
            if j.id == exclude_id || j.dest != dest {
                return false;
            }
            let s = j.state();
            matches!(s.status, "queued" | "downloading" | "paused")
                || Self::is_resumable_state(&s)
        })
    }

    /// True when any job other than `exclude_id` is currently queued, downloading, or paused
    /// for `dest` (never call while holding a `Job::state` or `jobs` mutex).
    pub(crate) fn other_job_uses_dest(&self, dest: &str, exclude_id: &str) -> bool {
        let jobs = lock(&self.jobs);
        Self::other_job_uses_dest_locked(&jobs, dest, exclude_id)
    }

    /// Remaining bytes already committed by other queued/downloading jobs.
    fn committed_remaining_locked(&self, jobs: &[Arc<Job>], exclude_ids: &[&str]) -> u128 {
        jobs.iter()
            .filter(|j| {
                !exclude_ids.contains(&j.id.as_str())
                    && matches!(j.state().status, "queued" | "downloading")
            })
            .map(|j| {
                let total = j.state().total;
                if total <= 0 {
                    0
                } else {
                    let have = self.disk_bytes(j);
                    u128::try_from((total - have).max(0)).unwrap_or(0)
                }
            })
            .fold(0u128, u128::saturating_add)
    }

    fn is_resumable_state(s: &State) -> bool {
        s.status == "paused"
            || (s.status == "error"
                && (s.downloaded > 0 || s.parallel || !s.chunks.is_empty() || s.changed))
    }

    /// noevia#1972: hold `rels` (models-relative) against new downloads until the guard drops.
    /// Take it before looking for blocking jobs.
    pub fn reserve(self: &Arc<Self>, rels: Vec<String>) -> Reservation {
        let rels: Vec<String> = rels
            .iter()
            .filter(|r| !r.is_empty())
            .map(|r| rel_norm(r))
            .filter(|r| r != ".")
            .collect();
        let _jobs = lock(&self.jobs);
        lock(&self.reserved).rels.extend(rels.iter().cloned());
        Reservation {
            table: self.clone(),
            rels,
            whole: false,
        }
    }

    /// noevia#1984: hold the whole models folder against new downloads until the guard drops.
    /// A Python delete (mixed mode) is forwarded under it: Python's own reservations are not
    /// visible here, and a planned start may be waiting on the child while the delete runs.
    /// Take it before looking for active jobs, like [`Downloads::reserve`].
    pub fn reserve_all(self: &Arc<Self>) -> Reservation {
        let _jobs = lock(&self.jobs);
        let mut reserved = lock(&self.reserved);
        reserved.whole = reserved.whole.saturating_add(1);
        drop(reserved);
        Reservation {
            table: self.clone(),
            rels: Vec::new(),
            whole: true,
        }
    }

    /// Whether a destination (as `safe_dest` joined it) lies on or inside a reservation. A
    /// whole-table reservation matches every destination.
    fn reserved_for(&self, reserved: &Reserved, dest: &str) -> bool {
        if reserved.whole > 0 {
            return true;
        }
        let prefix = format!("{}/", self.config.models_dir.trim_end_matches('/'));
        let Some(rel) = dest.strip_prefix(&prefix) else {
            return false;
        };
        let rel = rel_norm(rel);
        reserved.rels.iter().any(|r| {
            rel == *r
                || rel
                    .strip_prefix(r.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }

    /// The current reservations (tests).
    #[cfg(test)]
    #[cfg_attr(not(feature = "native-model-delete"), allow(dead_code))]
    pub(crate) fn reservations(&self) -> Vec<String> {
        lock(&self.reserved).rels.clone()
    }

    /// noevia#1984: how many whole-table reservations are held.
    pub fn whole_reservations(&self) -> usize {
        lock(&self.reserved).whole
    }

    /// Stop admission-independent transfer workers during cancellation (deletes parts).
    pub fn cancel_all(&self) {
        for job in lock(&self.jobs).iter() {
            job.control.send_replace(Control::Cancel);
        }
    }

    /// Signal active transfers to stop cleanly without deleting partial files or paused state.
    pub fn signal_shutdown_all(&self) {
        for job in lock(&self.jobs).iter() {
            if job.active() {
                job.control.send_replace(Control::Shutdown);
            }
        }
    }

    /// Wait until all running worker tasks have finished flushing and persisting (up to `timeout`).
    pub async fn wait_stopped(&self, timeout: std::time::Duration) {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.workers_idle.notified();
            tokio::pin!(notified);
            // R2-M2: register waiter before reading running_workers so notify_waiters cannot be lost.
            notified.as_mut().enable();
            if self
                .running_workers
                .load(std::sync::atomic::Ordering::SeqCst)
                == 0
            {
                break;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                break;
            }
        }
        self.persist();
    }

    /// Cleanly stop all running downloads, keeping parts and chunk state for the next restart.
    pub async fn shutdown_all(&self) {
        self.signal_shutdown_all();
        self.wait_stopped(std::time::Duration::from_secs(5)).await;
    }

    /// Pause an active download, wait until its worker has stopped and flushed to disk, and
    /// keep its partial file and chunk progress.
    pub async fn pause(&self, id: &str) -> PauseOutcome {
        let (job, mut stopped_rx) = {
            let job = lock(&self.jobs).iter().find(|j| j.id == id).cloned();
            let Some(job) = job else {
                return PauseOutcome::NotFound;
            };
            // R2-M2: subscribe before checking status so a finish right after the read cannot drop wakeup.
            let rx = job.stopped.subscribe();
            let status = job.state().status;
            if status == "paused" {
                return PauseOutcome::Paused;
            }
            if !matches!(status, "queued" | "downloading") {
                return PauseOutcome::NotPausable;
            }
            job.control.send_replace(Control::Pause);
            (job, rx)
        };
        let _ = tokio::time::timeout(std::time::Duration::from_secs(10), stopped_rx.changed()).await;
        if job.state().status == "paused" {
            PauseOutcome::Paused
        } else {
            PauseOutcome::NotPausable
        }
    }

    /// Continue a paused or errored download after verifying the publisher file is unchanged
    /// (unless `restart == true`) and that enough free space is available.
    pub async fn resume(self: &Arc<Self>, id: &str, restart: bool) -> ResumeOutcome {
        let Some(job) = lock(&self.jobs).iter().find(|j| j.id == id).cloned() else {
            return ResumeOutcome::NotFound;
        };
        let (status, saved_total, saved_val, saved_sha, have) = {
            let s = job.state();
            if !matches!(s.status, "paused" | "error") {
                return ResumeOutcome::NotResumable;
            }
            (
                s.status,
                s.total,
                s.validator.clone(),
                s.expected_sha256.clone(),
                s.downloaded,
            )
        };
        let _ = status;
        let has_prior = !restart && self.has_prior_state(&job);
        let head = self.preflight_head(&job).await;
        let mut cur_total = saved_total;
        match head {
            Ok(info) => {
                if !restart && has_prior {
                    if let Err(_reason) = engine::check_same_file(
                        saved_total,
                        &saved_val,
                        saved_sha.as_deref(),
                        info.total,
                        &info.validator,
                        info.sha256.as_deref(),
                    ) {
                        let changed = {
                            let _jobs = lock(&self.jobs);
                            let mut s = job.state();
                            if matches!(s.status, "paused" | "error") {
                                s.changed = true;
                                s.error = Some(
                                    "FileChanged: The file changed at the publisher. Start over to download the new file.".into(),
                                );
                                true
                            } else {
                                false
                            }
                        };
                        if changed {
                            self.persist();
                            return ResumeOutcome::FileChanged {
                                saved_bytes: saved_total,
                                new_bytes: info.total,
                            };
                        }
                        return ResumeOutcome::NotResumable;
                    }
                }
                if info.total > 0 {
                    cur_total = info.total;
                }
            }
            Err(msg) => {
                if !restart {
                    return ResumeOutcome::Failed(msg);
                }
            }
        }
        {
            let jobs = lock(&self.jobs);
            let reserved = lock(&self.reserved);
            if self.reserved_for(&reserved, &job.dest) {
                return ResumeOutcome::Deleting;
            }
            if Self::other_job_uses_dest_locked(&jobs, &job.dest, &job.id) {
                return ResumeOutcome::NotResumable;
            }
            let status_ok = matches!(job.state().status, "paused" | "error");
            if !status_ok {
                return ResumeOutcome::NotResumable;
            }
            let old_disk_len = engine::Place::open(&self.config.models_dir, &job.dest)
                .ok()
                .flatten()
                .and_then(|p| p.temp_len().ok())
                .map(u128::from)
                .unwrap_or(0);
            let disk_have = if restart {
                0
            } else {
                self.disk_bytes(&job).min(have.max(0))
            };
            let committed = self.committed_remaining_locked(&jobs, &[&job.id]);
            let needed = if cur_total > 0 {
                u128::try_from((cur_total - disk_have).max(0)).unwrap_or(0)
            } else {
                0
            };
            if let Some(free) = self.free_bytes() {
                // On restart, reclaiming our own old partial file frees its bytes before downloading.
                let reclaim = if restart { old_disk_len } else { 0 };
                let available = free.saturating_add(reclaim).saturating_sub(committed);
                if (needed > 0 && available < needed) || (cur_total <= 0 && available == 0) {
                    return ResumeOutcome::NoSpace {
                        needed,
                        free: available,
                    };
                }
            }
            let mut s = job.state();
            if restart {
                if let Ok(Some(place)) = engine::Place::open(&self.config.models_dir, &job.dest) {
                    place.remove(&place.temp);
                    place.drop_validator();
                }
                s.downloaded = 0;
                s.chunks.clear();
                s.parallel = false;
                s.validator.clear();
                s.expected_sha256 = None;
                s.was_resumed = false;
            } else if has_prior {
                s.was_resumed = true;
            }
            if cur_total > 0 && (restart || s.total <= 0) {
                s.total = cur_total;
            }
            s.status = "queued";
            s.error = None;
            s.changed = false;
            s.completed_at = None;
            s.resume_on_start = true;
            s.samples.clear();
            job.control.send_replace(Control::Run);
        }
        self.persist();
        self.spawn_worker(job, has_prior);
        ResumeOutcome::Resumed
    }

    /// Truthful bytes currently backed by the `.download` file on disk.
    fn disk_bytes(&self, job: &Job) -> i64 {
        let len = engine::Place::open(&self.config.models_dir, &job.dest)
            .ok()
            .flatten()
            .and_then(|place| place.temp_len().ok())
            .map(|n| i64::try_from(n).unwrap_or(i64::MAX))
            .unwrap_or(0);
        let s = job.state();
        if s.parallel && !s.chunks.is_empty() {
            if len <= 0 {
                0
            } else {
                s.chunks
                    .iter()
                    .map(|c| {
                        let size = (c.end - c.start + 1).max(0);
                        if c.start >= len {
                            0
                        } else {
                            c.downloaded.min(size).min(len - c.start).max(0)
                        }
                    })
                    .sum()
            }
        } else {
            s.downloaded.min(len).max(0)
        }
    }

    /// `manager.cancel(job_id)` also cancels paused and errored jobs and deletes their parts
    /// (never removing a part that another queued, downloading, paused, or resumable job uses).
    /// R2-M1: status transition, ownership check, and unlink all happen under `lock(&self.jobs)`.
    pub fn cancel(&self, id: &str) -> bool {
        let mut need_persist = false;
        let ok = {
            let jobs = lock(&self.jobs);
            let Some(job) = jobs.iter().find(|j| j.id == id).cloned() else {
                return false;
            };
            let shared_dest = Self::other_job_uses_dest_locked(&jobs, &job.dest, &job.id);
            if job.active() {
                job.control.send_replace(Control::Cancel);
                true
            } else if matches!(job.state().status, "paused" | "error") {
                {
                    let mut s = job.state();
                    s.status = "canceled";
                    s.completed_at = Some(self.now());
                    s.downloaded = 0;
                    s.chunks.clear();
                    s.validator.clear();
                    s.expected_sha256 = None;
                    s.changed = false;
                    s.resume_on_start = false;
                }
                if !shared_dest {
                    let place = match job.place.get() {
                        Some(place) => Some(place.clone()),
                        None => engine::Place::open(&self.config.models_dir, &job.dest)
                            .ok()
                            .flatten()
                            .map(Arc::new),
                    };
                    if let Some(place) = place {
                        place.remove(&place.temp);
                        place.drop_validator();
                    }
                }
                need_persist = true;
                true
            } else {
                false
            }
        };
        if need_persist {
            self.persist();
        }
        ok
    }

    /// `manager.clear_finished()` also removes kept partial files for cleared error jobs when no
    /// other active, paused, or resumable job uses the same destination.
    /// R2-M1: ownership check and unlink stay under `lock(&self.jobs)`.
    pub fn clear(&self) -> usize {
        let removed = {
            let mut jobs = lock(&self.jobs);
            let before = jobs.len();
            let mut kept = Vec::with_capacity(before);
            let mut dropped = Vec::new();
            for j in jobs.drain(..) {
                if matches!(j.state().status, "done" | "error" | "canceled") {
                    dropped.push(j);
                } else {
                    kept.push(j);
                }
            }
            for j in &dropped {
                if j.state().status == "error"
                    && !Self::other_job_uses_dest_locked(&kept, &j.dest, &j.id)
                {
                    if let Ok(Some(place)) = engine::Place::open(&self.config.models_dir, &j.dest) {
                        place.remove(&place.temp);
                        place.drop_validator();
                    }
                }
            }
            *jobs = kept;
            before - jobs.len()
        };
        if removed > 0 {
            self.persist();
        }
        removed
    }

    /// `_make_job` for every planned file, in order. A file whose destination already has a
    /// queued or running job is not queued again.
    ///
    /// noevia#1958: all-or-nothing. Every destination is resolved and the cap is checked for the
    /// whole plan before anything is inserted, so a start refused part-way (`Raised` for a later
    /// file, or `Full`) leaves the table exactly as it was instead of orphaning `queued` jobs
    /// that never get a worker.
    pub fn queue(self: &Arc<Self>, planned: Vec<Planned>) -> Queued {
        #[cfg(feature = "native-download-plan")]
        {
            self.queue_with_setups(planned, Vec::new())
        }
        #[cfg(not(feature = "native-download-plan"))]
        {
            let mut started = Vec::new();
            let mut resumed = Vec::new();
            {
                let mut jobs = lock(&self.jobs);
                let reserved = lock(&self.reserved);
                let mut fresh: Vec<(Planned, String)> = Vec::new();
                let mut to_resume: Vec<(Arc<Job>, i64)> = Vec::new();
                for p in planned {
                    let dest = match pyfmt::safe_dest(&self.config.models_dir, &p.filename) {
                        pyfmt::Dest::Inside(dest) => dest,
                        pyfmt::Dest::Outside | pyfmt::Dest::Raised => return Queued::Raised,
                    };
                    if self.reserved_for(&reserved, &dest) {
                        return Queued::Deleting;
                    }
                    if jobs.iter().any(|j| j.dest == dest && j.active())
                        || fresh.iter().any(|(_, d)| *d == dest)
                        || to_resume.iter().any(|(j, _)| j.dest == dest)
                    {
                        continue;
                    }
                    if let Some(existing) = jobs
                        .iter()
                        .find(|j| j.dest == dest && Self::is_resumable_state(&j.state()))
                        .cloned()
                    {
                        // Never silently wipe a job whose publisher file changed; return conflict
                        // until the user explicitly chooses Start over.
                        if existing.state().changed {
                            return Queued::Changed;
                        }
                        to_resume.push((existing, p.total_bytes));
                        continue;
                    }
                    fresh.push((p, dest));
                }
                if jobs.len().saturating_add(fresh.len()) > JOB_CAP {
                    return Queued::Full;
                }
                let fresh_need: u128 = fresh
                    .iter()
                    .map(|(p, _)| u128::try_from(p.total_bytes.max(0)).unwrap_or(0))
                    .sum();
                let resume_need: u128 = to_resume
                    .iter()
                    .map(|(j, planned_total)| {
                        let have = self.disk_bytes(j);
                        let tot = (*planned_total).max(j.state().total);
                        u128::try_from((tot - have).max(0)).unwrap_or(0)
                    })
                    .sum();
                let needed = fresh_need.saturating_add(resume_need);
                let has_unknown_size = fresh.iter().any(|(p, _)| p.total_bytes <= 0)
                    || to_resume
                        .iter()
                        .any(|(j, t)| (*t).max(j.state().total) <= 0);
                let resume_ids: Vec<&str> = to_resume.iter().map(|(j, _)| j.id.as_str()).collect();
                let committed = self.committed_remaining_locked(&jobs, &resume_ids);
                if let Some(free) = self.free_bytes() {
                    let available = free.saturating_sub(committed);
                    if (needed > 0 && available < needed) || (has_unknown_size && available == 0) {
                        return Queued::NoSpace {
                            needed,
                            free: available,
                        };
                    }
                }
                for (existing, planned_total) in to_resume {
                    let is_resume = self.has_prior_state(&existing);
                    let mut s = existing.state();
                    if planned_total > 0 && s.total <= 0 {
                        s.total = planned_total;
                    }
                    s.status = "queued";
                    s.error = None;
                    s.changed = false;
                    s.completed_at = None;
                    s.resume_on_start = true;
                    if is_resume {
                        s.was_resumed = true;
                    }
                    s.samples.clear();
                    existing.control.send_replace(Control::Run);
                    drop(s);
                    resumed.push((existing, is_resume));
                }
                for (p, dest) in fresh {
                    let mut st = State::plain("queued", p.total_bytes);
                    st.resume_on_start = true;
                    let job = Arc::new(Job {
                        id: self.new_id(&jobs),
                        repo_id: p.repo_id,
                        filename: p.filename,
                        url: p.url,
                        temp: pyfmt::temp_path(&dest),
                        dest,
                        state: Mutex::new(st),
                        control: tokio::sync::watch::channel(Control::Run).0,
                        stopped: tokio::sync::watch::channel(0).0,
                        place: std::sync::OnceLock::new(),
                    });
                    jobs.push(job.clone());
                    started.push(job);
                }
                drop(reserved);
            }
            self.persist();
            for (job, is_resume) in resumed {
                self.spawn_worker(job, is_resume);
            }
            for job in started {
                self.spawn_worker(job, false);
            }
            Queued::Done
        }
    }

    /// Like [`Downloads::queue`], attaching deferred placement setup records that are only written
    /// to `DATA_DIR/model-setup/` once every queued shard for that section completes cleanly.
    #[cfg(feature = "native-download-plan")]
    pub fn queue_with_setups(
        self: &Arc<Self>,
        planned: Vec<Planned>,
        setups: Vec<crate::setup::Setup>,
    ) -> Queued {
        use std::collections::HashMap;
        let mut started = Vec::new();
        let mut resumed = Vec::new();
        {
            let mut jobs = lock(&self.jobs);
            let reserved = lock(&self.reserved);
            let mut fresh: Vec<(Planned, String)> = Vec::new();
            let mut to_resume: Vec<(Arc<Job>, i64)> = Vec::new();
            for p in planned {
                let dest = match pyfmt::safe_dest(&self.config.models_dir, &p.filename) {
                    pyfmt::Dest::Inside(dest) => dest,
                    pyfmt::Dest::Outside | pyfmt::Dest::Raised => return Queued::Raised,
                };
                if self.reserved_for(&reserved, &dest) {
                    return Queued::Deleting;
                }
                if jobs.iter().any(|j| j.dest == dest && j.active())
                    || fresh.iter().any(|(_, d)| *d == dest)
                    || to_resume.iter().any(|(j, _)| j.dest == dest)
                {
                    continue;
                }
                if let Some(existing) = jobs
                    .iter()
                    .find(|j| j.dest == dest && Self::is_resumable_state(&j.state()))
                    .cloned()
                {
                    if existing.state().changed {
                        return Queued::Changed;
                    }
                    to_resume.push((existing, p.total_bytes));
                    continue;
                }
                fresh.push((p, dest));
            }
            if jobs.len().saturating_add(fresh.len()) > JOB_CAP {
                return Queued::Full;
            }
            let fresh_need: u128 = fresh
                .iter()
                .map(|(p, _)| u128::try_from(p.total_bytes.max(0)).unwrap_or(0))
                .sum();
            let resume_need: u128 = to_resume
                .iter()
                .map(|(j, planned_total)| {
                    let have = self.disk_bytes(j);
                    let tot = (*planned_total).max(j.state().total);
                    u128::try_from((tot - have).max(0)).unwrap_or(0)
                })
                .sum();
            let needed = fresh_need.saturating_add(resume_need);
            let has_unknown_size = fresh.iter().any(|(p, _)| p.total_bytes <= 0)
                || to_resume
                    .iter()
                    .any(|(j, t)| (*t).max(j.state().total) <= 0);
            let resume_ids: Vec<&str> = to_resume.iter().map(|(j, _)| j.id.as_str()).collect();
            let committed = self.committed_remaining_locked(&jobs, &resume_ids);
            if let Some(free) = self.free_bytes() {
                let available = free.saturating_sub(committed);
                if (needed > 0 && available < needed) || (has_unknown_size && available == 0) {
                    return Queued::NoSpace {
                        needed,
                        free: available,
                    };
                }
            }
            let mut pending_by_section: HashMap<String, Arc<PendingSetup>> = HashMap::new();
            for setup in setups {
                if pending_by_section.contains_key(&setup.section) {
                    continue;
                }
                let already_active = jobs.iter().any(|j| {
                    j.active()
                        && crate::setup::section_group_for(&j.filename).as_deref()
                            == Some(setup.section.as_str())
                });
                if already_active {
                    continue;
                }
                let count = fresh
                    .iter()
                    .filter(|(p, _)| {
                        crate::setup::section_group_for(&p.filename).as_deref()
                            == Some(setup.section.as_str())
                    })
                    .count()
                    + to_resume
                        .iter()
                        .filter(|(j, _)| {
                            crate::setup::section_group_for(&j.filename).as_deref()
                                == Some(setup.section.as_str())
                        })
                        .count();
                if count > 0 {
                    pending_by_section.insert(
                        setup.section.clone(),
                        Arc::new(PendingSetup {
                            setup,
                            state: Mutex::new(PendingSetupState {
                                remaining: count,
                                aborted: false,
                            }),
                        }),
                    );
                }
            }
            for (existing, planned_total) in to_resume {
                if let Some(sec) = crate::setup::section_group_for(&existing.filename) {
                    if let Some(ps) = pending_by_section.get(&sec) {
                        // R2-M3: replace any prior aborted PendingSetup when retrying a shard.
                        *lock(&existing.pending_setup) = Some(ps.clone());
                    }
                }
                let is_resume = self.has_prior_state(&existing);
                let mut s = existing.state();
                if planned_total > 0 && s.total <= 0 {
                    s.total = planned_total;
                }
                s.status = "queued";
                s.error = None;
                s.changed = false;
                s.completed_at = None;
                s.resume_on_start = true;
                if is_resume {
                    s.was_resumed = true;
                }
                s.samples.clear();
                existing.control.send_replace(Control::Run);
                drop(s);
                resumed.push((existing, is_resume));
            }
            for (p, dest) in fresh {
                let pending_setup = crate::setup::section_group_for(&p.filename)
                    .and_then(|sec| pending_by_section.get(&sec).cloned());
                let mut st = State::plain("queued", p.total_bytes);
                st.resume_on_start = true;
                let job = Arc::new(Job {
                    id: self.new_id(&jobs),
                    repo_id: p.repo_id,
                    filename: p.filename,
                    url: p.url,
                    temp: pyfmt::temp_path(&dest),
                    dest,
                    state: Mutex::new(st),
                    control: tokio::sync::watch::channel(Control::Run).0,
                    stopped: tokio::sync::watch::channel(0).0,
                    place: std::sync::OnceLock::new(),
                    pending_setup: Mutex::new(pending_setup),
                });
                jobs.push(job.clone());
                started.push(job);
            }
            drop(reserved);
        }
        self.persist();
        for (job, is_resume) in resumed {
            self.spawn_worker(job, is_resume);
        }
        for job in started {
            self.spawn_worker(job, false);
        }
        Queued::Done
    }
}

/// `GET /api/v1/overview` comes from the child, whose own job table is empty while this side
/// owns downloads: put this side's `activeDownloads` into its answer. The key is replaced in the
/// bytes (the rest of the body is left exactly as Python wrote it), and only when it occurs once,
/// as a top-level integer.
pub fn patch_overview(body: &[u8], active: usize) -> Option<Vec<u8>> {
    const KEY: &[u8] = b"\"activeDownloads\":";
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    value.as_object()?.get("activeDownloads")?.as_u64()?;
    let mut found = body
        .windows(KEY.len())
        .enumerate()
        .filter(|(_, w)| *w == KEY);
    let (at, _) = found.next()?;
    if found.next().is_some() {
        return None;
    }
    let start = at + KEY.len();
    let digits = body
        .get(start..)?
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digits == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(body.get(..start)?);
    out.extend_from_slice(active.to_string().as_bytes());
    out.extend_from_slice(body.get(start + digits..)?);
    Some(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
    use super::*;

    fn fixture() -> serde_json::Value {
        serde_json::from_str(include_str!("../tests/fixtures/downloads-python.v1.json")).unwrap()
    }

    fn samples(v: &serde_json::Value) -> Vec<(f64, i64)> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|p| (p[0].as_f64().unwrap(), p[1].as_i64().unwrap()))
            .collect()
    }

    /// `api._job(j)` for crafted jobs with `time.time()` pinned, byte for byte.
    #[test]
    #[allow(clippy::indexing_slicing)]
    fn rendering_matches_python() {
        let fixture = fixture();
        let now = fixture["render"]["now"].as_f64().unwrap();
        for (i, case) in fixture["render"]["cases"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let spec = &case["spec"];
            let status: &'static str = match spec["status"].as_str().unwrap() {
                "queued" => "queued",
                "downloading" => "downloading",
                "done" => "done",
                "error" => "error",
                other => panic!("{other}"),
            };
            let chunks = spec
                .get("chunks")
                .and_then(|c| c.as_array())
                .map(|list| {
                    list.iter()
                        .map(|c| Chunk {
                            idx: c["idx"].as_i64().unwrap(),
                            start: c["start"].as_i64().unwrap(),
                            end: c["end"].as_i64().unwrap(),
                            downloaded: c["downloaded"].as_i64().unwrap(),
                            samples: samples(&c["samples"]),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let job = Job {
                id: format!("render{i:06}"),
                repo_id: "synthetic-owner/r".into(),
                filename: format!("f{i}.gguf"),
                url: "http://x/f".into(),
                dest: "/m/f".into(),
                temp: "/m/f.download".into(),
                state: Mutex::new(State {
                    status,
                    error: spec["error"].as_str().map(str::to_owned),
                    total: spec["total"].as_i64().unwrap(),
                    downloaded: spec["downloaded"].as_i64().unwrap(),
                    started_at: spec["started"].as_f64(),
                    completed_at: spec["completed"].as_f64(),
                    chunks,
                    parallel: spec["parallel"].as_bool().unwrap_or(false),
                    samples: samples(&spec["samples"]),
                    validator: String::new(),
                    expected_sha256: None,
                    changed: false,
                    resume_on_start: false,
                    was_resumed: false,
                    checksum_checked: None,
                }),
                control: tokio::sync::watch::channel(Control::Run).0,
                stopped: tokio::sync::watch::channel(0).0,
                place: std::sync::OnceLock::new(),
                #[cfg(feature = "native-download-plan")]
                pending_setup: Mutex::new(None),
            };
            assert_eq!(
                job.render(now),
                case["json"].as_str().unwrap(),
                "render case {i}"
            );
        }
    }

    /// `_validator(headers)` and `_http_date(value)` against Python.
    #[test]
    fn validators_and_dates_match_python() {
        let fixture = fixture();
        let v = &fixture["validator"];
        let now = v["now"].as_f64().unwrap();
        for case in v["validators"].as_array().unwrap() {
            let headers = case["headers"].as_object().unwrap().clone();
            let get = |name: &str| {
                headers
                    .get(name)
                    .and_then(|x| x.as_str())
                    .map(str::to_owned)
            };
            assert_eq!(
                pyfmt::validator(&get, now),
                case["validator"].as_str().unwrap(),
                "{headers:?}"
            );
        }
        for case in v["dates"].as_array().unwrap() {
            let value = case["value"].as_str().unwrap();
            assert_eq!(
                pyfmt::http_date(Some(value)),
                case["time"].as_f64(),
                "{value:?}"
            );
        }
    }

    #[test]
    fn the_overview_count_is_replaced_in_place() {
        let body = br#"{"models":3,"activeDownloads":0,"disk":{"free":1.5}}"#;
        assert_eq!(
            patch_overview(body, 2).unwrap(),
            br#"{"models":3,"activeDownloads":2,"disk":{"free":1.5}}"#.to_vec()
        );
        // A key inside a string is not the key, and a nested or doubled key is left alone.
        assert!(patch_overview(br#"{"x":"\"activeDownloads\":1"}"#, 2).is_none());
        assert!(patch_overview(br#"{"a":{"activeDownloads":1}}"#, 2).is_none());
        assert!(patch_overview(br#"{"activeDownloads":null}"#, 2).is_none());
    }

    #[test]
    fn plans_are_read_strictly() {
        let ok = br#"{"status":200,"body":"{\"queued\":[\"a\"]}","jobs":[{"repo_id":"o/r","filename":"a/a.gguf","url":"https://example.test/a","total_bytes":5}]}"#;
        assert_eq!(parse_plan(ok).unwrap().jobs.len(), 1);
        for bad in [
            &br#"{"status":400,"body":"x","jobs":[{"repo_id":"o/r","filename":"a","url":"u","total_bytes":5}]}"#[..],
            br#"{"status":200,"body":"x","jobs":[{"repo_id":"o/r","filename":"a","url":"u","total_bytes":"5"}]}"#,
            br#"{"status":99,"body":"x","jobs":[]}"#,
            br#"{"status":200,"jobs":[]}"#,
            b"[]",
        ] {
            assert!(parse_plan(bad).is_none(), "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn token_origin_is_exact() {
        let hub = TokenOrigin::hub();
        assert!(hub.allows("https://huggingface.co/o/r/resolve/main/x.gguf"));
        assert!(hub.allows("https://HuggingFace.co:443/x"));
        for url in [
            "http://huggingface.co/x",
            "https://huggingface.co:8443/x",
            "https://cdn.huggingface.co/x",
            "https://user@huggingface.co/x",
            "https://huggingface.co/a b",
            "https://huggingface.co.example.test/x",
        ] {
            assert!(!hub.allows(url), "{url}");
        }
    }

    // ------------------------------------------------ review of slice 10 (#1958 #1959 #1960)

    fn table(models: &std::path::Path, unknown_cap: i64, max_concurrent: usize) -> Arc<Downloads> {
        let db_dir = models.parent().unwrap_or(models);
        Downloads::new(Config {
            models_dir: models.to_str().unwrap().to_owned(),
            database: db_dir.join("absent.db"),
            max_concurrent,
            token_origin: TokenOrigin::hub(),
            parallel_min: PARALLEL_MIN_SIZE,
            unknown_cap,
            clock: wall,
        })
        .unwrap()
    }

    fn planned(filename: &str, url: &str, total_bytes: i64) -> Planned {
        Planned {
            repo_id: "example.test".into(),
            filename: filename.into(),
            url: url.into(),
            total_bytes,
        }
    }

    fn filler(n: usize) -> Arc<Job> {
        Arc::new(Job {
            id: format!("{n:012x}"),
            repo_id: "example.test".into(),
            filename: format!("filler-{n}.gguf"),
            url: "http://127.0.0.1:9/x".into(),
            dest: format!("/synthetic/filler-{n}.gguf"),
            temp: format!("/synthetic/filler-{n}.gguf.download"),
            state: Mutex::new(State {
                status: "done",
                error: None,
                total: 1,
                downloaded: 1,
                started_at: None,
                completed_at: None,
                chunks: Vec::new(),
                parallel: false,
                samples: Vec::new(),
                validator: String::new(),
                expected_sha256: None,
                changed: false,
                resume_on_start: false,
                was_resumed: false,
                checksum_checked: None,
            }),
            control: tokio::sync::watch::channel(Control::Run).0,
            stopped: tokio::sync::watch::channel(0).0,
            place: std::sync::OnceLock::new(),
            #[cfg(feature = "native-download-plan")]
            pending_setup: Mutex::new(None),
        })
    }

    fn ids(t: &Downloads) -> Vec<String> {
        lock(&t.jobs).iter().map(|j| j.id.clone()).collect()
    }

    /// noevia#1958: a start refused part-way leaves the table as it was.
    #[test]
    fn a_refused_start_queues_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().canonicalize().unwrap().join("models");
        std::fs::create_dir(&models).unwrap();
        let t = table(&models, UNKNOWN_SIZE_CAP, 1);
        // Room for one more job, a plan of two.
        lock(&t.jobs).extend((0..JOB_CAP - 1).map(filler));
        let before = ids(&t);
        let plan = vec![
            planned("a.gguf", "http://127.0.0.1:9/a", 1),
            planned("b.gguf", "http://127.0.0.1:9/b", 1),
        ];
        assert_eq!(t.queue(plan), Queued::Full);
        assert_eq!(ids(&t), before);
        // A later file that escapes the models folder.
        lock(&t.jobs).clear();
        let plan = vec![
            planned("a.gguf", "http://127.0.0.1:9/a", 1),
            planned("../x", "http://127.0.0.1:9/x", 1),
        ];
        assert_eq!(t.queue(plan), Queued::Raised);
        assert!(ids(&t).is_empty());
        assert_eq!(t.active(), 0);
        // The same file twice in one plan is one job (as before), and fits exactly.
        lock(&t.jobs).extend((0..JOB_CAP - 1).map(filler));
        let plan = vec![
            planned("dup.gguf", "http://127.0.0.1:9/a", 1),
            planned("dup.gguf", "http://127.0.0.1:9/a", 1),
        ];
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async { assert_eq!(t.queue(plan), Queued::Done) });
        assert_eq!(lock(&t.jobs).len(), JOB_CAP);
    }

    /// A local server: every request's head goes to `answer`, whose bytes are written.
    async fn server(answer: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let answer = Arc::new(answer);
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let answer = answer.clone();
                tokio::spawn(async move {
                    let mut data = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
                        match sock.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => data.extend_from_slice(&buf[..n]),
                        }
                    }
                    let head = String::from_utf8_lossy(&data).into_owned();
                    let _ = sock.write_all(&answer(&head)).await;
                });
            }
        });
        port
    }

    async fn settle(t: &Downloads) -> Vec<serde_json::Value> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let list: serde_json::Value = serde_json::from_str(&t.list()).unwrap();
            let jobs = list["jobs"].as_array().unwrap().clone();
            if jobs
                .iter()
                .all(|j| !matches!(j["status"].as_str(), Some("queued" | "downloading")))
            {
                return jobs;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "jobs never settled: {jobs:?}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    fn small(head: &str) -> Vec<u8> {
        let body = if head.starts_with("HEAD ") {
            ""
        } else {
            "0123456789"
        };
        format!("HTTP/1.1 200 OK\r\ncontent-length: 10\r\nconnection: close\r\n\r\n{body}")
            .into_bytes()
    }

    /// noevia#1959: a `.download` (or validator) symlink planted inside the models folder is
    /// never written through; the file it points at is untouched.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn planted_temp_symlinks_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let models = root.join("models");
        std::fs::create_dir(&models).unwrap();
        let outside = root.join("outside.bin");
        std::fs::write(&outside, b"keep").unwrap();
        std::os::unix::fs::symlink(&outside, models.join("a.gguf.download")).unwrap();
        std::os::unix::fs::symlink(&outside, models.join("b.gguf.download.validator")).unwrap();
        let port = server(small).await;
        let t = table(&models, UNKNOWN_SIZE_CAP, 2);
        let url = format!("http://127.0.0.1:{port}/f");
        assert_eq!(
            t.queue(vec![
                planned("a.gguf", &url, 10),
                planned("b.gguf", &url, 10)
            ]),
            Queued::Done
        );
        let jobs = settle(&t).await;
        assert_eq!(std::fs::read(&outside).unwrap(), b"keep");
        let a = jobs.iter().find(|j| j["filename"] == "a.gguf").unwrap();
        assert_eq!(a["status"], "error", "{a}");
        assert!(!models.join("a.gguf").exists());
        // The validator link is replaced only by unlinking it, never written through.
        let b = jobs.iter().find(|j| j["filename"] == "b.gguf").unwrap();
        assert_eq!(b["status"], "done", "{b}");
        assert_eq!(std::fs::read(models.join("b.gguf")).unwrap(), b"0123456789");
        assert!(std::fs::symlink_metadata(models.join("b.gguf.download.validator")).is_err());
    }

    /// noevia#1959: a folder swapped for a symlink while the job waited for a slot is caught
    /// when the transfer starts; nothing is created outside.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_folder_swapped_while_queued_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let models = root.join("models");
        let away = root.join("away");
        std::fs::create_dir_all(models.join("sub")).unwrap();
        std::fs::create_dir(&away).unwrap();
        // One slot, held by a job whose server never answers.
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hang = silent.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((sock, _)) = silent.accept().await {
                held.push(sock);
            }
        });
        let port = server(small).await;
        let t = table(&models, UNKNOWN_SIZE_CAP, 1);
        assert_eq!(
            t.queue(vec![planned(
                "hold.gguf",
                &format!("http://127.0.0.1:{hang}/h"),
                1
            )]),
            Queued::Done
        );
        assert_eq!(
            t.queue(vec![planned(
                "sub/x.gguf",
                &format!("http://127.0.0.1:{port}/x"),
                10
            )]),
            Queued::Done
        );
        std::fs::remove_dir(models.join("sub")).unwrap();
        std::os::unix::fs::symlink(&away, models.join("sub")).unwrap();
        let first = lock(&t.jobs)[0].id.clone();
        assert!(t.cancel(&first));
        let jobs = settle(&t).await;
        let x = jobs.iter().find(|j| j["filename"] == "sub/x.gguf").unwrap();
        assert_eq!(x["status"], "error");
        assert_eq!(
            x["error"],
            "ValueError: download destination is outside the models folder"
        );
        assert_eq!(std::fs::read_dir(&away).unwrap().count(), 0);
    }

    /// noevia#1967: the same with two levels below the swapped folder (`safe_dest` refuses it
    /// first here; `make_parents_never_creates_through_an_outside_link` covers a swap that comes
    /// after that check).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_swapped_folder_gets_no_new_levels_through_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let models = root.join("models");
        let away = root.join("away");
        std::fs::create_dir_all(models.join("sub")).unwrap();
        std::fs::create_dir(&away).unwrap();
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hang = silent.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((sock, _)) = silent.accept().await {
                held.push(sock);
            }
        });
        let port = server(small).await;
        let t = table(&models, UNKNOWN_SIZE_CAP, 1);
        assert_eq!(
            t.queue(vec![planned(
                "hold.gguf",
                &format!("http://127.0.0.1:{hang}/h"),
                1
            )]),
            Queued::Done
        );
        assert_eq!(
            t.queue(vec![planned(
                "sub/deeper/x.gguf",
                &format!("http://127.0.0.1:{port}/x"),
                10
            )]),
            Queued::Done
        );
        std::fs::remove_dir(models.join("sub")).unwrap();
        std::os::unix::fs::symlink(&away, models.join("sub")).unwrap();
        let first = lock(&t.jobs)[0].id.clone();
        assert!(t.cancel(&first));
        let jobs = settle(&t).await;
        let x = jobs
            .iter()
            .find(|j| j["filename"] == "sub/deeper/x.gguf")
            .unwrap();
        assert_eq!(x["status"], "error");
        assert_eq!(
            x["error"],
            "ValueError: download destination is outside the models folder"
        );
        assert_eq!(
            std::fs::read_dir(&away).unwrap().count(),
            0,
            "away/ stays empty"
        );
    }

    /// noevia#1967: the folder swapped for a link between `safe_dest` and the creation of the
    /// parents. `create_dir_all` made `away/deeper` there; the handle walk creates nothing.
    #[test]
    fn make_parents_never_creates_through_an_outside_link() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let models = root.join("models");
        let away = root.join("away");
        std::fs::create_dir(&models).unwrap();
        std::fs::create_dir(&away).unwrap();
        std::os::unix::fs::symlink(&away, models.join("sub")).unwrap();
        let m = models.to_str().unwrap();
        let dest = format!("{m}/sub/deeper/x.gguf");
        assert!(!engine::make_parents(m, &dest).unwrap());
        assert_eq!(
            std::fs::read_dir(&away).unwrap().count(),
            0,
            "away/ stays empty"
        );
        // A link at the second level, and a `..` that would climb above the models folder.
        std::fs::create_dir(models.join("real")).unwrap();
        std::os::unix::fs::symlink(&away, models.join("real/link")).unwrap();
        assert!(!engine::make_parents(m, &format!("{m}/real/link/deeper/x.gguf")).unwrap());
        assert!(!engine::make_parents(m, &format!("{m}/real/../../escape/x.gguf")).unwrap());
        assert_eq!(std::fs::read_dir(&away).unwrap().count(), 0);
        assert!(!root.join("escape").exists());
        // What the old full-path creation did with the same link.
        std::fs::create_dir_all(models.join("sub/deeper")).unwrap();
        assert!(away.join("deeper").is_dir());
    }

    #[test]
    fn make_parents_creates_levels_and_reports_errors() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().canonicalize().unwrap().join("models");
        std::fs::create_dir(&models).unwrap();
        let m = models.to_str().unwrap();
        assert!(engine::make_parents(m, &format!("{m}/flat.gguf")).unwrap());
        assert!(engine::make_parents(m, &format!("{m}/a/./b/../c/x.gguf")).unwrap());
        assert!(models.join("a/b").is_dir() && models.join("a/c").is_dir());
        assert!(engine::make_parents(m, &format!("{m}/a/c/x.gguf")).unwrap()); // exist_ok
        std::fs::write(models.join("file"), b"").unwrap();
        let e = engine::make_parents(m, &format!("{m}/file/x/y.gguf")).unwrap_err();
        assert!(
            matches!(e.raw_os_error(), Some(n) if n == libc_enotdir()),
            "{e}"
        );
    }

    fn libc_enotdir() -> i32 {
        rustix::io::Errno::NOTDIR.raw_os_error()
    }

    /// noevia#1967: new levels are created one at a time, and a link that stays inside the
    /// models folder is still followed (as `mkdir(parents=True)` would).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn nested_levels_are_created_and_inside_links_followed() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().canonicalize().unwrap().join("models");
        std::fs::create_dir_all(models.join("real")).unwrap();
        std::os::unix::fs::symlink(models.join("real"), models.join("alias")).unwrap();
        let port = server(small).await;
        let t = table(&models, UNKNOWN_SIZE_CAP, 2);
        assert_eq!(
            t.queue(vec![
                planned("a/b/c/x.gguf", &format!("http://127.0.0.1:{port}/x"), 10),
                planned("alias/d/y.gguf", &format!("http://127.0.0.1:{port}/x"), 10),
            ]),
            Queued::Done
        );
        let jobs = settle(&t).await;
        assert!(jobs.iter().all(|j| j["status"] == "done"), "{jobs:?}");
        assert!(models.join("a/b/c/x.gguf").is_file());
        assert!(models.join("real/d/y.gguf").is_file());
    }

    /// noevia#1960: a single-stream body past its declared size stops (it is not written to
    /// the end), and one with no declared size stops at the cap.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn single_stream_bodies_are_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().canonicalize().unwrap().join("models");
        std::fs::create_dir(&models).unwrap();
        let endless = server_endless().await;
        let t = table(&models, 3 * 1024 * 1024, 2);
        assert_eq!(
            t.queue(vec![
                planned(
                    "declared.gguf",
                    &format!("http://127.0.0.1:{endless}/declared"),
                    100
                ),
                planned("open.gguf", &format!("http://127.0.0.1:{endless}/open"), 0),
            ]),
            Queued::Done
        );
        let jobs = settle(&t).await;
        let declared = jobs
            .iter()
            .find(|j| j["filename"] == "declared.gguf")
            .unwrap();
        assert_eq!(declared["status"], "error");
        let error = declared["error"].as_str().unwrap();
        assert!(
            error.starts_with("RuntimeError: downloaded file is over ")
                && error.ends_with(" bytes, expected 100; discarded it, nothing was installed"),
            "{error}"
        );
        let open = jobs.iter().find(|j| j["filename"] == "open.gguf").unwrap();
        assert_eq!(
            open["error"],
            "RuntimeError: download passed 3145728 bytes without a declared size; discarded it, nothing was installed"
        );
        assert_eq!(std::fs::read_dir(&models).unwrap().count(), 0);
    }

    /// HEAD: 100 bytes for `/declared`, 404 otherwise; GET: a close-delimited endless body.
    async fn server_endless() -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut data = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
                        match sock.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => data.extend_from_slice(&buf[..n]),
                        }
                    }
                    let head = String::from_utf8_lossy(&data).into_owned();
                    if head.starts_with("HEAD ") {
                        let reply: &[u8] = if head.contains(" /declared ") {
                            b"HTTP/1.1 200 OK\r\ncontent-length: 100\r\nconnection: close\r\n\r\n"
                        } else {
                            b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                        };
                        let _ = sock.write_all(reply).await;
                        return;
                    }
                    if sock
                        .write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n")
                        .await
                        .is_err()
                    {
                        return;
                    }
                    let zeros = vec![0u8; 64 * 1024];
                    while sock.write_all(&zeros).await.is_ok() {}
                });
            }
        });
        port
    }

    /// noevia#1984: a whole-table reservation refuses every start (nothing is queued), alongside
    /// folder reservations, and holds until its last holder drops.
    #[test]
    fn whole_table_reservations_refuse_every_start_until_the_last_drops() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        std::fs::create_dir(&models).unwrap();
        let table = table(&models, UNKNOWN_SIZE_CAP, 1);
        let first = table.reserve_all();
        let second = table.reserve_all();
        let folder = table.reserve(vec!["sub".into()]);
        assert_eq!(table.whole_reservations(), 2);
        for name in ["a.gguf", "sub/b.gguf", "deep/er/c.gguf"] {
            let start = vec![planned(name, "http://127.0.0.1:9/x", 1)];
            assert_eq!(table.queue(start), Queued::Deleting, "{name}");
        }
        drop(first);
        assert_eq!(table.whole_reservations(), 1);
        let start = vec![planned("a.gguf", "http://127.0.0.1:9/x", 1)];
        assert_eq!(table.queue(start), Queued::Deleting);
        drop(second);
        assert_eq!(table.whole_reservations(), 0);
        assert_eq!(table.reservations(), vec!["sub".to_owned()]);
        let start = vec![planned("sub/b.gguf", "http://127.0.0.1:9/x", 1)];
        assert_eq!(
            table.queue(start),
            Queued::Deleting,
            "the folder hold remains"
        );
        drop(folder);
        assert!(table.reservations().is_empty());
        assert_eq!(table.active(), 0);
    }

    #[test]
    fn cancelling_duplicate_job_never_deletes_active_part() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().canonicalize().unwrap().join("models");
        std::fs::create_dir(&models).unwrap();
        let dest = models.join("shared.gguf");
        let temp = models.join("shared.gguf.download");
        std::fs::write(&temp, b"keep-me").unwrap();
        let t = table(&models, UNKNOWN_SIZE_CAP, 1);
        let mk = |id: &str, status: &'static str| {
            let mut s = State::plain(status, 100);
            s.downloaded = 7;
            Arc::new(Job {
                id: id.into(),
                repo_id: "synth/r".into(),
                filename: "shared.gguf".into(),
                url: "http://127.0.0.1:9/x".into(),
                dest: dest.to_str().unwrap().to_owned(),
                temp: temp.to_str().unwrap().to_owned(),
                state: Mutex::new(s),
                control: tokio::sync::watch::channel(Control::Run).0,
                stopped: tokio::sync::watch::channel(0).0,
                place: std::sync::OnceLock::new(),
                #[cfg(feature = "native-download-plan")]
                pending_setup: Mutex::new(None),
            })
        };
        let paused = mk("paused000001", "paused");
        let running = mk("running00002", "downloading");
        lock(&t.jobs).extend([paused, running]);
        assert!(t.cancel("paused000001"));
        assert_eq!(
            std::fs::read(&temp).unwrap(),
            b"keep-me",
            "cancelling paused duplicate must not delete running job's part"
        );
    }
}
