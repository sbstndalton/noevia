//! The store touches of a download: the token for each request (`hf.get_token()`, via the
//! update check's reader), `db.record_download(...)` when a job ends, and the persisted job
//! state file (`downloads-state.json`) so paused, broken, and running downloads survive restarts
//! and keep per-stream progress on disk.
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

/// sqlite3's default `timeout=5.0`.
const BUSY_WAIT: Duration = Duration::from_millis(5000);
const STATE_FILE: &str = "downloads-state.json";

pub(super) use crate::check_updates::{hub_auth, HubAuth};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PersistedChunk {
    pub(super) idx: i64,
    pub(super) start: i64,
    pub(super) end: i64,
    pub(super) downloaded: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PersistedJob {
    pub(super) id: String,
    pub(super) repo_id: String,
    pub(super) filename: String,
    pub(super) url: String,
    pub(super) dest: String,
    pub(super) temp: String,
    pub(super) status: String,
    pub(super) error: Option<String>,
    pub(super) total: i64,
    pub(super) downloaded: i64,
    pub(super) started_at: Option<f64>,
    pub(super) completed_at: Option<f64>,
    pub(super) parallel: bool,
    pub(super) chunks: Vec<PersistedChunk>,
    #[serde(default)]
    pub(super) validator: String,
    #[serde(default)]
    pub(super) expected_sha256: Option<String>,
    #[serde(default)]
    pub(super) changed: bool,
    #[serde(default)]
    pub(super) resume_on_start: bool,
    #[serde(default)]
    pub(super) was_resumed: bool,
}

fn state_path(database: &Path) -> Option<PathBuf> {
    let parent = database.parent()?;
    if parent.as_os_str().is_empty() {
        return None;
    }
    Some(parent.join(STATE_FILE))
}

pub(super) fn load_jobs(database: &Path) -> Vec<PersistedJob> {
    let Some(path) = state_path(database) else {
        return Vec::new();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub(super) fn save_jobs(database: &Path, jobs: &[PersistedJob]) {
    let Some(path) = state_path(database) else {
        return;
    };
    if jobs.is_empty() {
        let _ = std::fs::remove_file(&path);
        return;
    }
    let Some(parent) = path.parent() else {
        return;
    };
    if !parent.exists() {
        return;
    }
    let Ok(bytes) = serde_json::to_vec(jobs) else {
        return;
    };
    let tmp = parent.join(format!("{STATE_FILE}.{}.tmp", std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &path)?;
        Ok(())
    };
    if write().is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// `db.record_download(...)`. A failure is logged and otherwise ignored: Python's write runs in
/// the task's `finally`, after the job's state is final.
#[allow(clippy::too_many_arguments)]
pub(super) fn record(
    database: &Path,
    repo_id: &str,
    filename: &str,
    dest_path: &str,
    total_bytes: i64,
    status: &str,
    error: Option<&str>,
    started_at: f64,
    completed_at: Option<f64>,
) {
    let write = || -> rusqlite::Result<()> {
        let db = Connection::open_with_flags(
            database,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.busy_timeout(BUSY_WAIT)?;
        db.execute(
            "INSERT INTO download_history(repo_id, filename, dest_path, total_bytes, status, error, started_at, completed_at) \
             VALUES(?, ?, ?, ?, ?, ?, ?, ?)",
            rusqlite::params![repo_id, filename, dest_path, total_bytes, status, error, started_at, completed_at],
        )?;
        Ok(())
    };
    if let Err(e) = write() {
        crate::sqlite_read::log_once("downloads", &e);
    }
}
