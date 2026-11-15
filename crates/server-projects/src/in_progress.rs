//! noevia#2798: one rule for every cleanup (prune) of a project's stored originals, in the front and in
//! core. A cleanup removes the files of `project-uploads/<sha256 id>`, `project-documents/<sha256 id>`
//! and `project-assets/<id>` that the project's list does not name. An operation that writes such a
//! file before it records it (an upload while the document processor runs, a sync, a text write, a
//! research report, a re-extraction, an image) would lose it to a cleanup that ran in between, and
//! the front's source lock is not seen by core (another process), nor held by every front cleanup.
//!
//! So an operation that may write originals holds a marker from before its first write until its
//! record is saved: an empty file `<user dir>/project-operations/<sha256 id>/<by>-<boot>-<n>`
//! ([`hold`]; core writes `core-…` ones, core server/project-operations.cjs). A cleanup:
//! 1. lists the files it may remove,
//! 2. skips the whole cleanup while [`busy`]: a marker of ANOTHER operation of the project exists,
//! 3. only then takes the list it keeps against: under the projects.json lock it held since before
//!    step 1 (`store::update`), or read after step 2 (`store::read`),
//! 4. removes what that list does not name through [`remove_unless_busy`]: the files are moved aside
//!    first, the markers are checked again, and only then are the files deleted (else put back).
//!
//! A file listed in step 1 was written after its operation's marker; at step 2 that marker is either
//! still there (skip) or gone, which happens only after the record is on disk, and so in the list of
//! step 3. Originals are content-addressed, so an operation may also take up a file that was there
//! before it (an orphan of the same bytes) without writing it: its marker came before it looked, so
//! step 4's second check sees it, or it looked after the file was moved aside and wrote its own.
//! A skipped cleanup is run by the holder at its end (uploads, syncs, text writes, research reports,
//! document uploads and re-extraction prune fully at their end); one skipped for an image upload or
//! a new project's files waits for the project's next operation (disk only).
//!
//! Markers held by this thread are the thread's own operation (its end cleanup runs while it still
//! holds the lock and the marker). A `front-` marker of another start of this process kind was left by
//! a front that is gone and is removed; a `core-` marker counts for [`STALE_MS`] after it was written
//! (core removes its own from an earlier start the same way). A marker that cannot be written is
//! logged and the operation goes on: its originals sit in the same user folder, which then cannot be
//! written either.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

/// The folder below the user folder (core project-operations.cjs `DIR`).
pub const DIR: &str = "project-operations";
/// How long a core marker counts after it was written: longer than any core source operation
/// (a text write waits at most 330 s for the front).
pub const STALE_MS: u64 = 6 * 60 * 60 * 1000;

thread_local! {
    static HELD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}
static SEQ: AtomicU64 = AtomicU64::new(0);

/// This process's start: hex, unique per start of the front.
fn boot() -> &'static str {
    static BOOT: OnceLock<String> = OnceLock::new();
    BOOT.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        format!("{:x}{:x}", std::process::id(), nanos)
    })
}

/// The marker folder of `project` in the user folder `dir`.
pub fn folder(dir: &Path, project: &str) -> PathBuf {
    crate::lifecycle::operations_dir(dir, project)
}

/// A marker held by this thread's operation; dropping it removes the marker.
#[must_use = "the marker is removed when this is dropped"]
pub struct Hold {
    path: Option<PathBuf>,
}

impl Hold {
    /// Whether the marker file was written.
    pub fn written(&self) -> bool {
        self.path.is_some()
    }
}

/// Writes this operation's marker for `project` (the user folder `dir` must exist: it is never made
/// here). Call it before the operation's first write of an original, and keep it until the record
/// is saved.
pub fn hold(dir: &Path, project: &str) -> Hold {
    let name = format!("front-{}-{}", boot(), SEQ.fetch_add(1, Ordering::Relaxed));
    let at = folder(dir, project);
    let path = at.join(&name);
    let made = write_marker(dir, &at, &path);
    match made {
        Ok(()) => {
            HELD.with(|h| h.borrow_mut().push(name));
            Hold { path: Some(path) }
        }
        Err(e) => {
            eprintln!(
                "noevia-server: a project operation's marker could not be written: {}",
                e.kind()
            );
            Hold { path: None }
        }
    }
}

fn write_marker(dir: &Path, at: &Path, path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    if !dir.is_dir() {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    crate::store::create_dirs_below(dir, at)?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    Ok(())
}

impl Drop for Hold {
    fn drop(&mut self) {
        let Some(path) = self.path.take() else {
            return;
        };
        if let Err(e) = std::fs::remove_file(&path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!(
                    "noevia-server: a project operation's marker could not be removed: {}",
                    e.kind()
                );
            }
        }
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            HELD.with(|h| h.borrow_mut().retain(|n| n != name));
        }
    }
}

/// Step 4 of the module rule: removes `victims` (files of `project`'s original folders a cleanup listed
/// and found unnamed) unless an operation of the project began meanwhile. Each is moved into a folder of
/// this cleanup's own below the marker folder, the markers are checked again, and the moved files are
/// then deleted, or linked back where nothing took their place (a file written there meanwhile is never
/// overwritten). A file that cannot be moved aside is left as it is.
pub fn remove_unless_busy(dir: &Path, project: &str, victims: Vec<PathBuf>) {
    if victims.is_empty() {
        return;
    }
    let aside = folder(dir, project).join(format!(
        ".pruning-{}-{}",
        boot(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    if !dir.is_dir() || crate::store::create_dirs_below(dir, &aside).is_err() {
        return;
    }
    let mut moved = Vec::new();
    for (n, from) in victims.into_iter().enumerate() {
        let to = aside.join(n.to_string());
        match std::fs::rename(&from, &to) {
            Ok(()) => moved.push((from, to)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => eprintln!("[documents] cleanup failed: {}", e.kind()),
        }
    }
    let keep = busy(dir, project);
    for (from, to) in moved {
        if keep {
            // Back where it was, unless an operation wrote that name meanwhile.
            if let Err(e) = std::fs::hard_link(&to, &from) {
                if e.kind() != std::io::ErrorKind::AlreadyExists {
                    eprintln!(
                        "[documents] a file of a cleanup could not be put back: {}",
                        e.kind()
                    );
                    continue;
                }
            }
        }
        if let Err(e) = std::fs::remove_file(&to) {
            eprintln!("[documents] cleanup failed: {}", e.kind());
        }
    }
    let _ = std::fs::remove_dir(&aside);
}

/// Whether another operation of `project` may hold originals it has not recorded yet: a cleanup of
/// the project then removes nothing (step 2 of the module rule). Unreadable means busy.
pub fn busy(dir: &Path, project: &str) -> bool {
    busy_at(dir, project, now_ms())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn busy_at(dir: &Path, project: &str, now: u64) -> bool {
    let at = folder(dir, project);
    let read = match std::fs::read_dir(&at) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    for entry in read {
        let Ok(entry) = entry else {
            return true;
        };
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if name.starts_with('.') || HELD.with(|h| h.borrow().iter().any(|n| n == name)) {
            continue;
        }
        let mut parts = name.splitn(3, '-');
        let (by, from) = (parts.next(), parts.next());
        match (by, from) {
            (Some("front"), Some(b)) if b == boot() => return true,
            (Some("front"), Some(_)) => {
                // Left by an earlier start of the front: that operation is gone.
                let _ = std::fs::remove_file(entry.path());
            }
            (Some("core"), Some(_)) => {
                let written = entry
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
                match written {
                    Some(w) if now.saturating_sub(w) >= STALE_MS => {}
                    _ => return true,
                }
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn a_marker_of_another_thread_or_of_core_makes_the_project_busy_until_it_goes() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        assert!(!busy(dir, "p"), "no marker folder: not busy");
        let own = hold(dir, "p");
        assert!(own.written());
        assert!(!busy(dir, "p"), "this thread's own marker does not count");
        let other = std::thread::spawn({
            let dir = dir.to_path_buf();
            move || busy(&dir, "p")
        })
        .join()
        .unwrap();
        assert!(other, "another thread sees this thread's marker");
        assert!(!busy(dir, "q"), "markers are per project");
        drop(own);
        assert!(!busy(dir, "p"));
        assert_eq!(std::fs::read_dir(folder(dir, "p")).unwrap().count(), 0);

        std::fs::write(folder(dir, "p").join("core-abc-0"), "").unwrap();
        assert!(busy(dir, "p"), "a fresh core marker counts");
        assert!(
            !busy_at(dir, "p", now_ms() + STALE_MS + 1000),
            "a core marker counts for STALE_MS only"
        );
        std::fs::remove_file(folder(dir, "p").join("core-abc-0")).unwrap();

        let earlier = folder(dir, "p").join("front-0-7");
        std::fs::write(&earlier, "").unwrap();
        assert!(
            !busy(dir, "p"),
            "a marker of an earlier start of the front is stale"
        );
        assert!(!earlier.exists(), "and it is removed");
        std::fs::write(folder(dir, "p").join("notes.txt"), "").unwrap();
        assert!(!busy(dir, "p"), "other names are not markers");
    }

    #[test]
    fn a_cleanup_puts_its_files_back_when_an_operation_began_and_never_overwrites() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let docs = dir.join("project-documents").join("x");
        std::fs::create_dir_all(&docs).unwrap();
        let (a, b) = (docs.join("a.pdf"), docs.join("b.json"));
        std::fs::write(&a, "QA a").unwrap();
        std::fs::write(&b, "QA b").unwrap();
        remove_unless_busy(dir, "p", vec![a.clone(), docs.join("gone.pdf")]);
        assert!(!a.exists(), "nothing in progress: removed");
        assert!(b.exists(), "only what was listed");
        std::fs::write(&a, "QA a").unwrap();
        // Another thread's operation holds a marker: put back.
        let other = std::thread::spawn({
            let (dir, a) = (dir.to_path_buf(), a.clone());
            move || {
                let _op = hold(&dir, "p");
                std::thread::spawn(move || remove_unless_busy(&dir, "p", vec![a]))
                    .join()
                    .unwrap();
            }
        });
        other.join().unwrap();
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "QA a", "put back");
        assert_eq!(
            std::fs::read_dir(folder(dir, "p")).unwrap().count(),
            0,
            "no cleanup folder or marker is left"
        );
    }

    #[test]
    fn a_marker_is_never_written_into_a_missing_user_folder() {
        let root = tempfile::tempdir().unwrap();
        let gone = root.path().join("users").join("gone");
        let h = hold(&gone, "p");
        assert!(!h.written());
        drop(h);
        assert!(!gone.exists(), "the account folder is not re-created");
    }
}
