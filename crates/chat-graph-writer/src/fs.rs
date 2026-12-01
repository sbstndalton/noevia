//! Tenant-rooted file access: every path is resolved under the canonical graph root, symlinks
//! are refused at every step, and writes are atomic (temp file in the same directory, fsync,
//! rename, directory fsync).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::names;
use crate::GraphError;

/// The largest existing page the writer will read (and so update). A bigger file is left alone.
pub const MAX_EXISTING_BYTES: u64 = 4 * 1024 * 1024;

pub(crate) const TEMP_MARK: &str = ".noevia-tmp-";

/// The two graph sub-folders the writer touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    Pages,
    Journals,
}

impl Folder {
    pub fn as_str(self) -> &'static str {
        match self {
            Folder::Pages => "pages",
            Folder::Journals => "journals",
        }
    }
}

/// Points in an atomic write where a test can inject a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    TempWritten,
    BeforeRename,
}

fn io_err(e: &io::Error) -> GraphError {
    GraphError::Io(e.kind())
}

/// A relative path the writer may produce: `pages/<stem>.md` or `journals/<stem>.md`.
pub fn parse_rel(rel: &str) -> Result<(Folder, &str), GraphError> {
    let (dir, file) = rel.split_once('/').ok_or(GraphError::PathEscape)?;
    let folder = match dir {
        "pages" => Folder::Pages,
        "journals" => Folder::Journals,
        _ => return Err(GraphError::PathEscape),
    };
    let stem = file.strip_suffix(".md").ok_or(GraphError::PathEscape)?;
    if !names::valid_stem(stem) {
        return Err(GraphError::PathEscape);
    }
    Ok((folder, stem))
}

#[derive(Debug, Clone)]
pub(crate) struct Root {
    root: PathBuf,
}

impl Root {
    pub fn open(user_root: &Path) -> Result<Root, GraphError> {
        let meta = fs::symlink_metadata(user_root).map_err(|_| GraphError::RootInvalid)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(GraphError::RootInvalid);
        }
        let root = fs::canonicalize(user_root).map_err(|_| GraphError::RootInvalid)?;
        Ok(Root { root })
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// The sub-folder, created when missing; refused when it is a symlink, not a directory, or
    /// resolves outside the root.
    pub fn folder(&self, f: Folder) -> Result<PathBuf, GraphError> {
        let p = self.root.join(f.as_str());
        match fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_symlink() => return Err(GraphError::PathEscape),
            Ok(m) if !m.is_dir() => return Err(GraphError::NotADirectory),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(&p) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(io_err(&e)),
            },
            Err(e) => return Err(io_err(&e)),
        }
        self.check_inside(&p)?;
        Ok(p)
    }

    fn check_inside(&self, dir: &Path) -> Result<(), GraphError> {
        let real = fs::canonicalize(dir).map_err(|e| io_err(&e))?;
        if real.parent() != Some(self.root.as_path()) {
            return Err(GraphError::PathEscape);
        }
        Ok(())
    }

    /// Absolute path of `rel` (see [`parse_rel`]) after every check.
    pub fn resolve(&self, rel: &str) -> Result<PathBuf, GraphError> {
        let (folder, stem) = parse_rel(rel)?;
        let dir = self.folder(folder)?;
        let p = dir.join(format!("{stem}.md"));
        match fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_symlink() => Err(GraphError::PathEscape),
            Ok(m) if !m.is_file() => Err(GraphError::NotAFile),
            Ok(m) if hard_linked(&m) => Err(GraphError::PathEscape),
            Ok(_) => Ok(p),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(p),
            Err(e) => Err(io_err(&e)),
        }
    }

    /// The file's text, `None` when absent. Refuses files over [`MAX_EXISTING_BYTES`] and
    /// non-UTF-8 files (both are left untouched).
    pub fn read(&self, rel: &str) -> Result<Option<String>, GraphError> {
        let p = self.resolve(rel)?;
        let f = match File::open(&p) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_err(&e)),
        };
        let mut buf = Vec::new();
        f.take(MAX_EXISTING_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| io_err(&e))?;
        if buf.len() as u64 > MAX_EXISTING_BYTES {
            return Err(GraphError::PageTooLarge);
        }
        String::from_utf8(buf)
            .map(Some)
            .map_err(|_| GraphError::NotUtf8)
    }

    pub fn write(&self, rel: &str, bytes: &[u8]) -> Result<(), GraphError> {
        self.write_with(rel, bytes, &|_| Ok(()))
    }

    /// Atomic write. `fault` is called at each [`Stage`]; an error from it aborts the write as a
    /// real I/O failure would.
    pub(crate) fn write_with(
        &self,
        rel: &str,
        bytes: &[u8],
        fault: &dyn Fn(Stage) -> io::Result<()>,
    ) -> Result<(), GraphError> {
        let target = self.resolve(rel)?;
        let dir = target.parent().ok_or(GraphError::PathEscape)?.to_path_buf();
        let tmp = dir.join(temp_name());
        let result = (|| -> Result<(), GraphError> {
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
                .map_err(|e| io_err(&e))?;
            f.write_all(bytes).map_err(|e| io_err(&e))?;
            fault(Stage::TempWritten).map_err(|e| io_err(&e))?;
            f.sync_all().map_err(|e| io_err(&e))?;
            drop(f);
            // Re-check right before the rename: the folder and the target must still be ours.
            self.check_inside(&dir)?;
            self.resolve(rel)?;
            fault(Stage::BeforeRename).map_err(|e| io_err(&e))?;
            fs::rename(&tmp, &target).map_err(|e| io_err(&e))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
            return result;
        }
        sync_dir(&dir);
        Ok(())
    }

    /// Move `from` to `to` (both relative, same rules), refusing to replace an existing `to`.
    pub fn rename_new(&self, from: &str, to: &str) -> Result<(), GraphError> {
        let src = self.resolve(from)?;
        let dst = self.resolve(to)?;
        if fs::symlink_metadata(&dst).is_ok() {
            return Err(GraphError::NameTaken);
        }
        fs::rename(&src, &dst).map_err(|e| io_err(&e))?;
        if let Some(d) = dst.parent() {
            sync_dir(d);
        }
        Ok(())
    }
}

#[cfg(unix)]
fn hard_linked(m: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    m.nlink() > 1
}

#[cfg(not(unix))]
fn hard_linked(_: &fs::Metadata) -> bool {
    false
}

fn temp_name() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!(
        "{TEMP_MARK}{}-{nanos:08x}-{}.md.part",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

/// Best effort: persist the rename itself (not supported on every platform).
fn sync_dir(dir: &Path) {
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
    use super::*;

    fn entries(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn failed_write_keeps_the_old_file_and_leaves_no_temp_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = Root::open(tmp.path()).unwrap();
        root.write("pages/A.md", b"old\n").unwrap();
        let pages = tmp.path().join("pages");
        for stage in [Stage::TempWritten, Stage::BeforeRename] {
            let fault = move |s: Stage| {
                if s == stage {
                    Err(io::Error::other("injected"))
                } else {
                    Ok(())
                }
            };
            let big = vec![b'x'; 1 << 20];
            let r = root.write_with("pages/A.md", &big, &fault);
            assert_eq!(r, Err(GraphError::Io(io::ErrorKind::Other)));
            assert_eq!(fs::read(pages.join("A.md")).unwrap(), b"old\n");
            assert_eq!(entries(&pages), vec!["A.md".to_string()], "{stage:?}");
        }
        // A failed first write leaves no file at all.
        let fail = |_: Stage| -> io::Result<()> { Err(io::Error::other("injected")) };
        assert!(root.write_with("pages/B.md", b"new\n", &fail).is_err());
        assert_eq!(entries(&pages), vec!["A.md".to_string()]);
    }

    #[test]
    fn successful_write_replaces_whole_file_and_leaves_no_temp_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = Root::open(tmp.path()).unwrap();
        root.write("journals/2026_11_30.md", b"one\n").unwrap();
        root.write("journals/2026_11_30.md", b"two\n").unwrap();
        let j = tmp.path().join("journals");
        assert_eq!(fs::read(j.join("2026_11_30.md")).unwrap(), b"two\n");
        assert_eq!(entries(&j), vec!["2026_11_30.md".to_string()]);
    }

    #[test]
    fn hard_linked_file_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let root = Root::open(tmp.path()).unwrap();
        root.write("pages/A.md", b"x\n").unwrap();
        let outside = tempfile::tempdir().unwrap();
        let other = outside.path().join("secret.md");
        fs::write(&other, b"secret\n").unwrap();
        if fs::hard_link(&other, tmp.path().join("pages/H.md")).is_ok() && cfg!(unix) {
            assert_eq!(
                root.write("pages/H.md", b"y\n"),
                Err(GraphError::PathEscape)
            );
            assert_eq!(fs::read(&other).unwrap(), b"secret\n");
        }
    }
}
