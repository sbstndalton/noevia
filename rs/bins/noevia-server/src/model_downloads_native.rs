//! Native model download tracker (`NOEVIA_RUST_DOWNLOAD_TRACKER=1`, default OFF;
//! sbstndalton/noevia#3247 Models slice C).
//!
//! Replaces Node's `llamacpp-downloads.cjs` + `/internal/model-downloads-read/facts` +
//! `/internal/models/downloads/{requested,rejected}` bridges with an in-process tracker that shares
//! the exact on-disk state file format (`native-downloads-<suffix>.json`), atomic `0600` temp+rename
//! persistence, restart recovery, bounded `/models/sse` stream (60 s lifetime, 1 MiB buffer cap),
//! and best-effort `on_completed` evidence import hook.
//!
//! When unset, empty or `0` (default), `GET /api/models/downloads` and `POST /api/models/pull`
//! continue calling Node's `/internal/*` bridges byte-identically.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{body::Body, http::StatusCode, response::Response};
use js_json::{wtf16, JValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model_maint::Maint;
use crate::{identity, reply, App};

/// Strict opt-in switch: `1` enables the native Rust download tracker; unset, empty or `0` keeps
/// Node's `/internal/model-downloads-read/facts` and `/internal/models/downloads/{requested,rejected}`
/// bridges; any other value refuses startup without echoing the raw value.
pub const SWITCH: &str = "NOEVIA_RUST_DOWNLOAD_TRACKER";

/// Startup line printed once when `NOEVIA_RUST_DOWNLOAD_TRACKER=1` (no secrets).
pub const STARTUP_LOG: &str =
    "noevia-server: Rust owns model download tracker (NOEVIA_RUST_DOWNLOAD_TRACKER=1)";

/// Maximum number of tracked download jobs kept in LRU insertion order (`llamacpp-downloads.cjs`).
const MAX_JOBS: usize = 100;
/// Maximum lifetime of one `/models/sse` stream attachment (`llamacpp-downloads.cjs` 60 s).
const SSE_TIMEOUT: Duration = Duration::from_secs(60);
/// Maximum buffered bytes from one `/models/sse` stream (`llamacpp-downloads.cjs` 1 MiB).
const SSE_MAX_BUFFER: usize = 1024 * 1024;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Strict opt-in parser for [`SWITCH`]: unset, empty or `0` is off; `1` is on; any other value
/// refuses startup without echoing the invalid value.
pub fn parse_switch(raw: Option<&str>) -> Result<bool, String> {
    match raw {
        None | Some("") | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(format!("{SWITCH} must be unset, 0 or 1")),
    }
}

fn is_terminal(status: &str) -> bool {
    matches!(status, "completed" | "failed" | "rejected")
}

/// On-disk and in-memory tracked job record, two-way compatible with `llamacpp-downloads.cjs`
/// (`native-downloads-<suffix>.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedJob {
    pub id: String,
    pub model: String,
    pub status: String,
    pub progress: Option<f64>,
    #[serde(default)]
    pub updated_at: u64,
}

/// Public HTTP view entry emitted by `GET /api/models/downloads`.
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadView {
    pub id: String,
    pub model: String,
    pub progress: Option<f64>,
    pub status: String,
}

impl DownloadView {
    fn to_jvalue(&self) -> JValue {
        // Exact field order and JS number formatting (e.g. `1` rather than `1.0`) matching
        // `model_downloads_read.rs`.
        JValue::obj([
            ("id", JValue::Str(self.id.clone())),
            ("model", JValue::Str(self.model.clone())),
            (
                "progress",
                self.progress.map_or(JValue::Null, |n| {
                    if n.is_finite() {
                        JValue::Num(n)
                    } else {
                        JValue::Null
                    }
                }),
            ),
            ("status", JValue::Str(self.status.clone())),
        ])
    }
}

/// Load and recover persisted jobs from disk (`llamacpp-downloads.cjs` restart recovery):
/// terminal statuses (`completed`, `failed`, `rejected`) survive with `progress: null`;
/// interrupted non-terminal statuses (`requested`, `downloading`, etc.) become `unknown` with
/// `progress: null`. Unreadable or corrupt files yield an empty list.
pub fn load_jobs_from_file(path: &Path) -> Vec<TrackedJob> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let mut jobs: Vec<TrackedJob> = Vec::new();
    for item in items {
        let Some(model) = item.get("model").and_then(Value::as_str) else {
            continue;
        };
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or(model)
            .to_owned();
        let raw_status = item.get("status").and_then(Value::as_str).unwrap_or("");
        let status = if is_terminal(raw_status) {
            raw_status.to_owned()
        } else {
            "unknown".to_owned()
        };
        let updated_at = item
            .get("updatedAt")
            .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|n| n.max(0.0) as u64)))
            .unwrap_or(0);
        // Deduplicate preserving latest insertion position (matching JS Map.set).
        jobs.retain(|j| j.model != model);
        jobs.push(TrackedJob {
            id,
            model: model.to_owned(),
            status,
            progress: None,
            updated_at,
        });
    }
    if jobs.len() > MAX_JOBS {
        let drop_n = jobs.len() - MAX_JOBS;
        jobs.drain(..drop_n);
    }
    jobs
}

/// Atomically persist `jobs` to `path` via a sibling temporary file (`0600` mode on Unix),
/// `sync_all`, and `rename`. On any error, the temporary file is removed and `path` is untouched.
pub fn persist_jobs_atomic(path: &Path, jobs: &[TrackedJob]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let bytes = serde_json::to_vec(jobs)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("native-downloads.json");
    let temp = parent.join(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));

    let write_res = (|| -> std::io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&temp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&temp, path)?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    write_res
}

/// Incremental byte-buffered SSE frame parser (`\n\n`-delimited blocks, `\r` stripped).
///
/// Buffers raw bytes until a complete `\n\n` boundary before UTF-8 decoding so multi-byte UTF-8
/// characters split across HTTP read chunks are never corrupted (sbstndalton/noevia#3303).
struct SseBuffer {
    bytes: Vec<u8>,
}

impl SseBuffer {
    fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    /// Append `chunk` (stripping `\r` bytes; `0x0D` and `0x0A` never occur inside multi-byte UTF-8
    /// sequences), enforce [`SSE_MAX_BUFFER`], and drain all complete JSON `data:` events.
    fn push_chunk(&mut self, chunk: &[u8]) -> Result<Vec<Value>, ()> {
        for &b in chunk {
            if b != b'\r' {
                self.bytes.push(b);
            }
        }
        if self.bytes.len() > SSE_MAX_BUFFER {
            return Err(());
        }
        let mut events = Vec::new();
        while let Some(end) = self.bytes.windows(2).position(|w| w == b"\n\n") {
            let Some(head) = self.bytes.get(..end) else {
                break;
            };
            let block = String::from_utf8_lossy(head).into_owned();
            self.bytes.drain(..end + 2);
            let data: String = block
                .split('\n')
                .filter_map(|line| line.strip_prefix("data:").map(str::trim))
                .collect::<Vec<_>>()
                .join("\n");
            if !data.is_empty() {
                if let Ok(val) = serde_json::from_str::<Value>(&data) {
                    events.push(val);
                }
            }
        }
        Ok(events)
    }
}

/// In-process download tracker shared by `GET /api/models/downloads` and `POST /api/models/pull`
/// when `NOEVIA_RUST_DOWNLOAD_TRACKER=1`.
pub struct DownloadTracker {
    state_file: Option<PathBuf>,
    maint: Arc<Maint>,
    jobs: Arc<Mutex<Vec<TrackedJob>>>,
    /// Serializes disk writes on blocking threads only; never acquired on an async worker thread
    /// and always ordered before `jobs` so `jobs` is never held across `fsync` (#3302).
    persist_lock: Arc<Mutex<()>>,
    sse_active: Arc<AtomicBool>,
    sse_timeout: Duration,
}

impl std::fmt::Debug for DownloadTracker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloadTracker")
            .field("state_file", &self.state_file)
            .finish_non_exhaustive()
    }
}

struct SseGuard(Arc<AtomicBool>);
impl Drop for SseGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl DownloadTracker {
    /// Build the tracker. When `enabled` is `false`, does no disk I/O (OFF stays byte-identical).
    pub fn new(enabled: bool, data_dir: Option<&Path>, maint: Arc<Maint>) -> Self {
        let state_file =
            data_dir.map(|d| d.join(format!("native-downloads-{}.json", maint.suffix)));
        let initial = if enabled {
            state_file
                .as_deref()
                .map(load_jobs_from_file)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Self {
            state_file,
            maint,
            jobs: Arc::new(Mutex::new(initial)),
            persist_lock: Arc::new(Mutex::new(())),
            sse_active: Arc::new(AtomicBool::new(false)),
            sse_timeout: SSE_TIMEOUT,
        }
    }

    #[cfg(test)]
    fn with_timeout(mut self, timeout: Duration) -> Self {
        self.sse_timeout = timeout;
        self
    }

    fn apply_update(
        jobs: &mut Vec<TrackedJob>,
        model: &str,
        status: &str,
        progress: Option<f64>,
        now_ms: u64,
    ) -> bool {
        let was_completed = jobs
            .iter()
            .find(|j| j.model == model)
            .is_some_and(|j| j.status == "completed");
        jobs.retain(|j| j.model != model);
        jobs.push(TrackedJob {
            id: model.to_owned(),
            model: model.to_owned(),
            status: status.to_owned(),
            progress,
            updated_at: now_ms,
        });
        while jobs.len() > MAX_JOBS {
            jobs.remove(0);
        }
        status == "completed" && !was_completed
    }

    fn fire_completed(&self, model: String) {
        let maint = Arc::clone(&self.maint);
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let _ = maint.import_evidence(&model, None).await;
            });
        }
    }

    /// Persist the latest `jobs` snapshot on a blocking thread, serializing disk writes with
    /// `persist_lock` while keeping `jobs` unlocked throughout `persist_jobs_atomic` (`fsync`).
    fn persist_latest_blocking(
        state_file: &Path,
        persist_lock: &Mutex<()>,
        jobs: &Mutex<Vec<TrackedJob>>,
    ) {
        let _persist_guard = persist_lock.lock().unwrap_or_else(|e| e.into_inner());
        let snapshot = jobs.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Err(err) = persist_jobs_atomic(state_file, &snapshot) {
            eprintln!("download tracker persist failed: {err}");
        }
    }

    /// Offload blocking disk write + `fsync` onto Tokio's blocking pool without holding any lock
    /// across `.await` (sbstndalton/noevia#3302).
    async fn persist_latest_async(&self) {
        let Some(path) = self.state_file.clone() else {
            return;
        };
        let persist_lock = Arc::clone(&self.persist_lock);
        let jobs = Arc::clone(&self.jobs);
        let _ = tokio::task::spawn_blocking(move || {
            Self::persist_latest_blocking(&path, &persist_lock, &jobs);
        })
        .await;
    }

    /// Pure in-memory update under a short `jobs` critical section (never performs disk I/O).
    fn update_memory(&self, model: &str, status: &str, progress: Option<f64>) -> bool {
        let now_ms = u64::try_from(identity::now_ms()).unwrap_or(0);
        let mut guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        Self::apply_update(&mut guard, model, status, progress, now_ms)
    }

    /// Record a requested pull (`POST /api/models/pull` before calling the router; runs on a
    /// blocking thread).
    ///
    /// Returns `false` (fail-closed) if no llama.cpp router is configured or if atomic persistence
    /// to disk fails — leaving BOTH disk and in-memory state untouched (no half-written state).
    /// Releases `jobs` before performing disk I/O + `fsync` (#3302).
    pub fn requested(self: &Arc<Self>, model: &str) -> bool {
        if self.maint.kind != server_stats::Kind::LlamaCpp || self.maint.router.is_none() {
            return false;
        }
        let now_ms = u64::try_from(identity::now_ms()).unwrap_or(0);
        {
            let _persist_guard = self.persist_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut candidate = self.jobs.lock().unwrap_or_else(|e| e.into_inner()).clone();
            Self::apply_update(&mut candidate, model, "requested", None, now_ms);
            if let Some(path) = &self.state_file {
                if let Err(err) = persist_jobs_atomic(path, &candidate) {
                    eprintln!("download tracker persist failed: {err}");
                    return false;
                }
            }
            let diverged = {
                let mut guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
                Self::apply_update(&mut guard, model, "requested", None, now_ms);
                if *guard != candidate {
                    Some(guard.clone())
                } else {
                    None
                }
            };
            if let (Some(path), Some(latest)) = (&self.state_file, diverged) {
                if let Err(err) = persist_jobs_atomic(path, &latest) {
                    eprintln!("download tracker persist failed: {err}");
                }
            }
        }
        self.connect();
        true
    }

    /// Record a rejected pull (`POST /api/models/pull` after a router refusal; runs on a blocking
    /// thread).
    pub fn rejected(&self, model: &str) {
        self.update_best_effort(model, "rejected", None);
    }

    /// Update state and persist best-effort on a blocking thread (used by `rejected`, sync
    /// `handle_event`, and sync `snapshot`). Never holds `jobs` during `fsync`.
    fn update_best_effort(&self, model: &str, status: &str, progress: Option<f64>) {
        let newly_completed = self.update_memory(model, status, progress);
        if let Some(path) = &self.state_file {
            Self::persist_latest_blocking(path, &self.persist_lock, &self.jobs);
        }
        if newly_completed {
            self.fire_completed(model.to_owned());
        }
    }

    /// Async counterpart to [`Self::update_best_effort`]: updates memory under a brief lock, drops
    /// the lock, and offloads disk I/O + `fsync` via `spawn_blocking` (#3302).
    async fn update_best_effort_async(&self, model: &str, status: &str, progress: Option<f64>) {
        let newly_completed = self.update_memory(model, status, progress);
        self.persist_latest_async().await;
        if newly_completed {
            self.fire_completed(model.to_owned());
        }
    }

    /// Handle one parsed JSON event from the router's `/models/sse` stream (blocking context).
    pub fn handle_event(&self, value: &Value) {
        let Some(model) = value.get("model").and_then(Value::as_str) else {
            return;
        };
        match value.get("event").and_then(Value::as_str) {
            Some("download_finished") => self.update_best_effort(model, "completed", Some(1.0)),
            Some("download_failed") => self.update_best_effort(model, "failed", None),
            _ => {}
        }
    }

    /// Handle one parsed JSON event from the router's `/models/sse` stream without blocking the
    /// Tokio async worker thread (#3302).
    pub async fn handle_event_async(&self, value: &Value) {
        let Some(model) = value.get("model").and_then(Value::as_str) else {
            return;
        };
        match value.get("event").and_then(Value::as_str) {
            Some("download_finished") => {
                self.update_best_effort_async(model, "completed", Some(1.0))
                    .await
            }
            Some("download_failed") => self.update_best_effort_async(model, "failed", None).await,
            _ => {}
        }
    }

    /// Attach a bounded background SSE stream (`GET ${router}/models/sse`) if not already active.
    pub fn connect(self: &Arc<Self>) {
        let Some(router) = self.maint.router.clone() else {
            return;
        };
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if self
            .sse_active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let me = Arc::clone(self);
        let timeout = self.sse_timeout;
        rt.spawn(async move {
            let _guard = SseGuard(Arc::clone(&me.sse_active));
            let _ = tokio::time::timeout(timeout, async {
                let Ok(mut resp) = router.sse_request().send().await else {
                    return;
                };
                if !resp.status().is_success() {
                    return;
                }
                let mut buffer = SseBuffer::new();
                while let Ok(Some(chunk)) = resp.chunk().await {
                    let Ok(events) = buffer.push_chunk(&chunk) else {
                        return;
                    };
                    for val in events {
                        me.handle_event_async(&val).await;
                    }
                }
            })
            .await;
        });
    }

    /// Reconcile live router `/models` rows with in-memory tracked jobs without performing disk I/O.
    /// Returns `(views_newest_first, newly_completed_models, dirty)`.
    fn reconcile_snapshot(&self, models: &[Value]) -> (Vec<DownloadView>, Vec<String>, bool) {
        let mut active: Vec<DownloadView> = Vec::new();
        for model in models {
            let status_val = model
                .get("status")
                .and_then(|s| s.get("value"))
                .and_then(Value::as_str);
            if status_val != Some("downloading") {
                continue;
            }
            let Some(id) = model.get("id").and_then(Value::as_str) else {
                continue;
            };
            let progress_map = model
                .get("status")
                .and_then(|s| s.get("progress"))
                .and_then(Value::as_object)
                .or_else(|| model.get("progress").and_then(Value::as_object));
            let mut total = 0.0_f64;
            let mut done = 0.0_f64;
            if let Some(map) = progress_map {
                for file in map.values() {
                    if let Some(t) = file
                        .get("total")
                        .and_then(Value::as_f64)
                        .filter(|n| n.is_finite() && *n > 0.0)
                    {
                        total += t;
                    }
                    if let Some(d) = file
                        .get("done")
                        .and_then(Value::as_f64)
                        .filter(|n| n.is_finite() && *n >= 0.0)
                    {
                        done += d;
                    }
                }
            }
            let progress = if total > 0.0 {
                Some((done / total).min(1.0))
            } else {
                None
            };
            let entry = DownloadView {
                id: id.to_owned(),
                model: id.to_owned(),
                progress,
                status: "downloading".to_owned(),
            };
            if let Some(existing) = active.iter_mut().find(|e| e.model == id) {
                *existing = entry;
            } else {
                active.push(entry);
            }
        }

        // Snapshot current tracked jobs in insertion order, then reconcile non-terminal jobs.
        let tracked_snapshot: Vec<TrackedJob> =
            self.jobs.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut newly_completed: Vec<String> = Vec::new();
        let mut dirty = false;

        for job in tracked_snapshot {
            if active.iter().any(|e| e.model == job.model) {
                continue;
            }
            let final_job = if !is_terminal(&job.status) {
                let installed = models.iter().any(|m| {
                    m.get("id").and_then(Value::as_str) == Some(job.model.as_str())
                        && m.get("source").and_then(Value::as_str) == Some("cache")
                        && matches!(
                            m.get("status")
                                .and_then(|s| s.get("value"))
                                .and_then(Value::as_str),
                            Some("unloaded" | "loaded" | "sleeping")
                        )
                });
                let new_status = if installed { "completed" } else { "unknown" };
                let new_progress = if installed { Some(1.0) } else { None };
                if new_status != job.status {
                    if self.update_memory(&job.model, new_status, new_progress) {
                        newly_completed.push(job.model.clone());
                    }
                    dirty = true;
                    TrackedJob {
                        status: new_status.to_owned(),
                        progress: new_progress,
                        ..job
                    }
                } else {
                    job
                }
            } else {
                job
            };
            active.push(DownloadView {
                id: final_job.id,
                model: final_job.model,
                progress: final_job.progress,
                status: final_job.status,
            });
        }

        active.reverse();
        (active, newly_completed, dirty)
    }

    /// Merge live router `/models` rows with tracked jobs, reconciling non-terminal jobs that are
    /// no longer actively downloading, and return newest-first view entries matching
    /// `llamacpp-downloads.cjs` `snapshot(models)` (blocking context).
    pub fn snapshot(&self, models: &[Value]) -> Vec<DownloadView> {
        let (rows, newly_completed, dirty) = self.reconcile_snapshot(models);
        if dirty {
            if let Some(path) = &self.state_file {
                Self::persist_latest_blocking(path, &self.persist_lock, &self.jobs);
            }
        }
        for model in newly_completed {
            self.fire_completed(model);
        }
        rows
    }

    /// Async counterpart to [`Self::snapshot`]: reconciles in memory and offloads any disk
    /// persistence + `fsync` to `spawn_blocking` without holding any lock across `.await` (#3302).
    pub async fn snapshot_async(&self, models: &[Value]) -> Vec<DownloadView> {
        let (rows, newly_completed, dirty) = self.reconcile_snapshot(models);
        if dirty {
            self.persist_latest_async().await;
        }
        for model in newly_completed {
            self.fire_completed(model);
        }
        rows
    }

    #[cfg(test)]
    fn jobs_snapshot(&self) -> Vec<TrackedJob> {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// Native `GET /api/models/downloads` handler when `NOEVIA_RUST_DOWNLOAD_TRACKER=1`.
pub async fn serve(app: &App) -> Response<Body> {
    if app.config.maint.kind == server_stats::Kind::None {
        return reply::json_text(StatusCode::OK, String::from("[]"), true);
    }
    let Some(router) = app.config.maint.router.as_ref() else {
        return reply::error(StatusCode::BAD_GATEWAY, "Download status unavailable", true);
    };
    app.download_tracker.connect();
    let Ok(res) = router.models(None).await else {
        return reply::error(StatusCode::BAD_GATEWAY, "Download status unavailable", true);
    };
    if !res.ok {
        return reply::error(StatusCode::BAD_GATEWAY, "Download status unavailable", true);
    }
    let Some(models) = res
        .body
        .as_ref()
        .and_then(|b| b.get("data"))
        .and_then(Value::as_array)
    else {
        return reply::error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error", true);
    };
    let rows = app.download_tracker.snapshot_async(models).await;
    let arr = JValue::Arr(rows.iter().map(DownloadView::to_jvalue).collect());
    let Some(text) = wtf16::stringify(&arr) else {
        return reply::error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error", true);
    };
    reply::json_text(StatusCode::OK, text, true)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn test_maint(router_base: &str, data_dir: &Path) -> Arc<Maint> {
        let env: HashMap<String, String> = [
            ("MODEL_MANAGER_KIND", "llamacpp"),
            ("MODEL_MANAGER_BASE_URL", router_base),
            ("UI_DATA_DIR", data_dir.to_str().unwrap()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let get = |k: &str| env.get(k).cloned();
        let engine = Arc::new(server_stats::Engine::from_lookup(&get).unwrap());
        let sizing = Arc::new(crate::model_sizing::Sizing::from_lookup(
            engine.kind(),
            Arc::clone(&engine),
            &get,
        ));
        Arc::new(Maint::from_lookup(engine.kind(), &engine, sizing, &get).unwrap())
    }

    #[test]
    fn parse_switch_is_strict_and_never_echoes_bad_values() {
        assert_eq!(parse_switch(None), Ok(false));
        assert_eq!(parse_switch(Some("")), Ok(false));
        assert_eq!(parse_switch(Some("0")), Ok(false));
        assert_eq!(parse_switch(Some("1")), Ok(true));
        for bad in ["true", "yes", "on", "2", "secret-val-99"] {
            let err = parse_switch(Some(bad)).unwrap_err();
            assert!(!err.contains(bad), "error must not echo bad value: {err}");
            assert!(err.contains(SWITCH));
        }
    }

    #[test]
    fn atomic_persist_and_restart_recovery_match_node_format() {
        let dir = tempfile::tempdir().unwrap();
        let maint = test_maint("http://127.0.0.1:9/v1", dir.path());
        let tracker = Arc::new(DownloadTracker::new(
            true,
            Some(dir.path()),
            Arc::clone(&maint),
        ));

        assert!(tracker.requested("org/in-progress:Q4"));
        assert!(tracker.requested("org/done:Q4"));
        tracker.handle_event(&serde_json::json!({
            "event": "download_finished",
            "model": "org/done:Q4"
        }));
        assert!(tracker.requested("org/denied:Q4"));
        tracker.rejected("org/denied:Q4");

        // Verify file exists, mode 0600, no stray .tmp files, valid JSON array matching Node schema.
        let file = dir
            .path()
            .join(format!("native-downloads-{}.json", maint.suffix));
        assert!(file.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let entries: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            !entries.iter().any(|n| n.ends_with(".tmp")),
            "no temp files left behind: {entries:?}"
        );

        // Restart recovery: in-progress `requested` -> `unknown` with progress: null;
        // terminal `completed`/`rejected` keep status with progress: null.
        let recovered = DownloadTracker::new(true, Some(dir.path()), maint);
        let jobs = recovered.jobs_snapshot();
        assert_eq!(jobs.len(), 3);
        assert_eq!(jobs[0].model, "org/in-progress:Q4");
        assert_eq!(jobs[0].status, "unknown");
        assert_eq!(jobs[0].progress, None);
        assert_eq!(jobs[1].model, "org/done:Q4");
        assert_eq!(jobs[1].status, "completed");
        assert_eq!(jobs[1].progress, None);
        assert_eq!(jobs[2].model, "org/denied:Q4");
        assert_eq!(jobs[2].status, "rejected");
        assert_eq!(jobs[2].progress, None);
    }

    #[test]
    fn failed_persist_leaves_no_half_written_memory_or_disk_state() {
        let dir = tempfile::tempdir().unwrap();
        // Create a regular file where the data dir would be so writing inside it fails.
        let blocker = dir.path().join("not-a-dir");
        std::fs::write(&blocker, b"blocker").unwrap();
        let maint = test_maint("http://127.0.0.1:9/v1", dir.path());
        let tracker = Arc::new(DownloadTracker::new(true, Some(&blocker), maint));
        assert!(!tracker.requested("org/model:Q4"));
        assert!(tracker.jobs_snapshot().is_empty());
    }

    #[test]
    fn snapshot_merges_active_downloads_cache_completion_and_lru_cap() {
        let dir = tempfile::tempdir().unwrap();
        let maint = test_maint("http://127.0.0.1:9/v1", dir.path());
        let tracker = Arc::new(DownloadTracker::new(true, Some(dir.path()), maint));

        // Fill 102 jobs to verify 100-job LRU cap.
        for i in 0..102 {
            assert!(tracker.requested(&format!("org/m-{i}:Q4")));
        }
        assert_eq!(tracker.jobs_snapshot().len(), MAX_JOBS);
        assert_eq!(tracker.jobs_snapshot()[0].model, "org/m-2:Q4");

        // Reconcile against router listing: m-100 downloading, m-101 cached unloaded -> completed, m-99 missing -> unknown.
        let router_models = vec![
            serde_json::json!({
                "id": "org/m-100:Q4",
                "source": "cache",
                "status": { "value": "downloading", "progress": { "a": { "total": 200, "done": 50 }, "b": { "total": 200, "done": 150 } } }
            }),
            serde_json::json!({
                "id": "org/m-101:Q4",
                "source": "cache",
                "status": { "value": "unloaded" }
            }),
        ];
        let snap = tracker.snapshot(&router_models);
        // Reversed: newest non-active (m-101) first, active (m-100) last!
        assert_eq!(snap[0].model, "org/m-101:Q4");
        assert_eq!(snap[0].status, "completed");
        assert_eq!(snap[0].progress, Some(1.0));
        let active_row = snap.iter().find(|r| r.model == "org/m-100:Q4").unwrap();
        assert_eq!(active_row.status, "downloading");
        assert_eq!(active_row.progress, Some(0.5));
        let unknown_row = snap.iter().find(|r| r.model == "org/m-99:Q4").unwrap();
        assert_eq!(unknown_row.status, "unknown");
        assert_eq!(unknown_row.progress, None);
    }

    #[tokio::test]
    async fn sse_stream_updates_completed_and_failed_jobs() {
        use axum::{routing::get, Router};
        let app = Router::new().route(
            "/models/sse",
            get(|| async {
                let body = concat!(
                    "data: {\"event\":\"download_finished\",\"model\":\"org/sse-ok:Q4\"}\n\n",
                    "data: {\"event\":\"download_failed\",\"model\":\"org/sse-err:Q4\"}\n\n"
                );
                (
                    [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                    body,
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let dir = tempfile::tempdir().unwrap();
        let maint = test_maint(&format!("http://{addr}/v1"), dir.path());
        let tracker = Arc::new(
            DownloadTracker::new(true, Some(dir.path()), maint)
                .with_timeout(Duration::from_secs(5)),
        );
        assert!(tracker.requested("org/sse-ok:Q4"));
        assert!(tracker.requested("org/sse-err:Q4"));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let jobs = tracker.jobs_snapshot();
            let ok_done = jobs
                .iter()
                .any(|j| j.model == "org/sse-ok:Q4" && j.status == "completed");
            let err_done = jobs
                .iter()
                .any(|j| j.model == "org/sse-err:Q4" && j.status == "failed");
            if ok_done && err_done {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for SSE updates: {jobs:?}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// sbstndalton/noevia#3303: multi-byte UTF-8 characters split mid-sequence across read chunks
    /// must be buffered and decoded cleanly without U+FFFD corruption.
    #[test]
    fn sse_buffer_preserves_multibyte_utf8_split_across_chunks() {
        let model = "org/café-語-🚀:Q4";
        let frame = format!(
            "data: {}\r\n\r\n",
            serde_json::json!({ "event": "download_finished", "model": model })
        );
        let raw = frame.as_bytes();
        // Feed 1 byte at a time so every 2-, 3-, and 4-byte UTF-8 sequence is split across chunks.
        let mut buf = SseBuffer::new();
        let mut parsed = Vec::new();
        for b in raw {
            parsed.extend(buf.push_chunk(std::slice::from_ref(b)).unwrap());
        }
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0]["event"], "download_finished");
        assert_eq!(parsed[0]["model"], model);
        assert!(!parsed[0]["model"].as_str().unwrap().contains('\u{FFFD}'));
    }

    /// sbstndalton/noevia#3303: live `/models/sse` stream splitting multi-byte UTF-8 across HTTP
    /// chunks updates the exact uncorrupted model name.
    #[tokio::test]
    async fn sse_stream_preserves_multibyte_utf8_model_name_split_across_http_chunks() {
        use tokio::io::AsyncWriteExt;

        let model = "org/café-語-🚀:Q4";
        let payload = format!(
            "data: {}\n\n",
            serde_json::json!({ "event": "download_finished", "model": model })
        );
        let raw = payload.into_bytes();
        // Split right inside the 4-byte rocket emoji (after its first 2 bytes).
        let rocket_pos = raw.windows(4).position(|w| w == "🚀".as_bytes()).unwrap();
        let split_at = rocket_pos + 2;
        let part1 = raw[..split_at].to_vec();
        let part2 = raw[split_at..].to_vec();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = tokio::io::AsyncReadExt::read(&mut sock, &mut req_buf).await;
                let head = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                let _ = sock.write_all(head).await;
                let c1 = format!("{:x}\r\n", part1.len());
                let _ = sock.write_all(c1.as_bytes()).await;
                let _ = sock.write_all(&part1).await;
                let _ = sock.write_all(b"\r\n").await;
                let _ = sock.flush().await;
                tokio::time::sleep(Duration::from_millis(30)).await;
                let c2 = format!("{:x}\r\n", part2.len());
                let _ = sock.write_all(c2.as_bytes()).await;
                let _ = sock.write_all(&part2).await;
                let _ = sock.write_all(b"\r\n0\r\n\r\n").await;
                let _ = sock.flush().await;
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let maint = test_maint(&format!("http://{addr}/v1"), dir.path());
        let tracker = Arc::new(
            DownloadTracker::new(true, Some(dir.path()), maint)
                .with_timeout(Duration::from_secs(5)),
        );
        assert!(tracker.requested(model));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let jobs = tracker.jobs_snapshot();
            if jobs
                .iter()
                .any(|j| j.model == model && j.status == "completed")
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for split UTF-8 SSE update: {jobs:?}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// sbstndalton/noevia#3302: holding `persist_lock` (simulating a slow `fsync`) never blocks
    /// readers/writers on `jobs`, and async `handle_event_async` / `snapshot_async` persist via
    /// `spawn_blocking` without holding locks across `.await`.
    #[tokio::test(flavor = "current_thread")]
    async fn async_persist_offloads_fsync_and_does_not_hold_jobs_lock() {
        let dir = tempfile::tempdir().unwrap();
        let maint = test_maint("http://127.0.0.1:9/v1", dir.path());
        let tracker = Arc::new(DownloadTracker::new(
            true,
            Some(dir.path()),
            Arc::clone(&maint),
        ));

        // Simulate an in-flight blocking persist by holding `persist_lock`.
        let held = tracker.persist_lock.lock().unwrap();
        // In-memory `jobs` access must still succeed immediately (lock is never held across fsync).
        assert!(tracker.jobs.try_lock().is_ok());
        drop(held);

        let t2 = Arc::clone(&tracker);
        let ok = tokio::task::spawn_blocking(move || t2.requested("org/async-3302:Q4"))
            .await
            .unwrap();
        assert!(ok);

        // Async SSE event path persists via `spawn_blocking`.
        tracker
            .handle_event_async(&serde_json::json!({
                "event": "download_finished",
                "model": "org/async-3302:Q4"
            }))
            .await;

        let t3 = Arc::clone(&tracker);
        assert!(
            tokio::task::spawn_blocking(move || t3.requested("org/reconcile-3302:Q4"))
                .await
                .unwrap()
        );
        // Async snapshot path reconciles and persists via `spawn_blocking`.
        let rows = tracker
            .snapshot_async(&[serde_json::json!({
                "id": "org/reconcile-3302:Q4",
                "source": "cache",
                "status": { "value": "unloaded" }
            })])
            .await;
        assert_eq!(rows[0].model, "org/reconcile-3302:Q4");
        assert_eq!(rows[0].status, "completed");

        // Verify disk state matches recovered jobs.
        let recovered = DownloadTracker::new(true, Some(dir.path()), maint);
        let jobs = recovered.jobs_snapshot();
        assert!(jobs
            .iter()
            .any(|j| j.model == "org/async-3302:Q4" && j.status == "completed"));
        assert!(jobs
            .iter()
            .any(|j| j.model == "org/reconcile-3302:Q4" && j.status == "completed"));
    }
}
