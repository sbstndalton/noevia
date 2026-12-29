//! The store touches of a download: the token for each request (`hf.get_token()`, via the
//! update check's reader), `db.record_download(...)` when a job ends, and the persisted job
//! state file (`downloads-state.json`) so paused, broken, and running downloads survive restarts
//! and keep per-stream progress on disk.
use rusqlite::{Connection, OpenFlags};
use rustix::fs::{AtFlags, Mode, OFlags};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

/// sqlite3's default `timeout=5.0`.
const BUSY_WAIT: Duration = Duration::from_millis(5000);
const STATE_FILE: &str = "downloads-state.json";
/// Hard cap on `downloads-state.json` size read at startup (16 MiB).
const STATE_READ_CAP: u64 = 16 * 1024 * 1024;
static TMP_SERIAL: AtomicU64 = AtomicU64::new(0);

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

pub(super) enum LoadResult {
    Absent,
    Loaded(Vec<PersistedJob>),
    Corrupt(String),
}

fn state_dir(database: &Path) -> Option<PathBuf> {
    let parent = database.parent()?;
    if parent.as_os_str().is_empty() {
        return None;
    }
    Some(parent.to_path_buf())
}

fn io_err(e: rustix::io::Errno) -> std::io::Error {
    std::io::Error::from_raw_os_error(e.raw_os_error())
}

/// Load `downloads-state.json` safely with `O_NOFOLLOW` and a bounded read cap.
/// Never silently discards a corrupt file: preserves it and returns `LoadResult::Corrupt`.
pub(super) fn load_jobs(database: &Path) -> LoadResult {
    let Some(parent) = state_dir(database) else {
        return LoadResult::Absent;
    };
    let dir_fd = match rustix::fs::open(
        &parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return LoadResult::Absent,
        Err(e) => {
            return LoadResult::Corrupt(format!("cannot open state directory: {}", io_err(e)));
        }
    };
    let fd = match rustix::fs::openat(
        &dir_fd,
        STATE_FILE,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return LoadResult::Absent,
        Err(e) => {
            return LoadResult::Corrupt(format!("cannot open state file: {}", io_err(e)));
        }
    };
    let file = std::fs::File::from(fd);
    let meta = match file.metadata() {
        Ok(m) => m,
        Err(e) => return LoadResult::Corrupt(format!("cannot stat state file: {e}")),
    };
    if !meta.is_file() {
        return LoadResult::Corrupt("state path is not a regular file".into());
    }
    if meta.len() > STATE_READ_CAP {
        return LoadResult::Corrupt(format!(
            "state file exceeds {STATE_READ_CAP} bytes ({})",
            meta.len()
        ));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    if let Err(e) = file.take(STATE_READ_CAP + 1).read_to_end(&mut bytes) {
        return LoadResult::Corrupt(format!("cannot read state file: {e}"));
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > STATE_READ_CAP {
        return LoadResult::Corrupt("state file grew past size cap while reading".into());
    }
    match serde_json::from_slice::<Vec<PersistedJob>>(&bytes) {
        Ok(jobs) => LoadResult::Loaded(jobs),
        Err(e) => {
            let backup = format!("{STATE_FILE}.corrupt.{}", std::process::id());
            let _ = rustix::fs::renameat(&dir_fd, STATE_FILE, &dir_fd, backup.as_str());
            let _ = rustix::fs::fsync(&dir_fd);
            crate::sqlite_read::log_once("downloads-state", &format!("corrupt state file: {e}"));
            LoadResult::Corrupt(format!("corrupt downloads state file: {e}"))
        }
    }
}

/// Atomically persist `jobs` using a unique `O_CREAT | O_EXCL | O_NOFOLLOW` temp file (`0o600`),
/// `sync_all()` on the file, `renameat`, and `fsync` on the parent directory.
/// Callers MUST hold `Downloads::persist_lock` so there is strictly one writer at a time.
pub(super) fn save_jobs(database: &Path, jobs: &[PersistedJob]) -> std::io::Result<()> {
    let Some(parent) = state_dir(database) else {
        return Ok(());
    };
    let dir_fd = match rustix::fs::open(
        &parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(io_err(e)),
    };
    if jobs.is_empty() {
        match rustix::fs::unlinkat(&dir_fd, STATE_FILE, AtFlags::empty()) {
            Ok(()) | Err(rustix::io::Errno::NOENT) => {
                let _ = rustix::fs::fsync(&dir_fd);
                return Ok(());
            }
            Err(e) => return Err(io_err(e)),
        }
    }
    let bytes = serde_json::to_vec(jobs)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let seq = TMP_SERIAL.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!("{STATE_FILE}.{}.{seq}.tmp", std::process::id());
    let fd = rustix::fs::openat(
        &dir_fd,
        tmp_name.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(io_err)?;
    let write_res = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::from(fd);
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        rustix::fs::renameat(&dir_fd, tmp_name.as_str(), &dir_fd, STATE_FILE).map_err(io_err)?;
        rustix::fs::fsync(&dir_fd).map_err(io_err)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = rustix::fs::unlinkat(&dir_fd, tmp_name.as_str(), AtFlags::empty());
    }
    write_res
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
