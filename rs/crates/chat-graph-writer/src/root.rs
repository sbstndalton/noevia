//! Where a memory scope lives on disk (Brain v2, PR 2b): one pinned root per scope under the account's
//! brain folder, so a scope can only ever see its own files.
//!
//! ```text
//! <brain>/                       the folder the server names (the v1 graph is still here)
//! <brain>/global/                the account's global scope
//! <brain>/projects/<slug>--<h>/  one project: <slug> is the project name reduced to [a-z0-9-] (at most 40),
//!                                <h> the first 32 hex digits of the SHA-256 of the project id
//! <brain>/projects/<slug>--<h>/.noevia-project-id   the project id, written when the folder is made
//! ```
//!
//! A project is found by its id, never by its name: renaming the project keeps its folder, and a name can
//! never put a path component in the way (it is reduced to `[a-z0-9-]`; a name of dots or slashes becomes
//! `project`). The folder suffix is only an index: the marker file holds the real id and is compared on every
//! open, so a folder that merely ends in the right suffix (a planted one, or a collision) is never taken for
//! the project's. A project's folder with a different (or missing) marker is skipped when one is searched
//! for, and refused ([`GraphError::ScopeMismatch`]) when a writer would have to claim it. An empty id (or one
//! over [`MAX_ID`] bytes) names no project.
//!
//! Every folder is made one component at a time, mode 0700, and a component that is a symlink or not a
//! directory is refused, so `projects/` or a project folder swapped for a link to another scope's (or any)
//! folder is never followed; the brain folder itself must be a real directory. Finding or making a project's
//! folder happens under an exclusive lock on `projects/`, so two first writes of one project (even with
//! different names) end in one folder. The files below a root are then opened by the existing
//! `GraphReader` / `GraphWriter`, which pin that root (a path, canonicalised when opened) and refuse
//! symlinks, hard links and traversal below it.
//!
//! Not closed: a process of the same account that swaps `projects/` for a link between a check here and the
//! open of the root could redirect that one open. That needs write access to the account's own brain
//! folder, which the server's own user already has, so it is outside this layer's threat model.
//!
//! [`Brain`] is the one constructor the server uses: it never names the raw `open` functions (a test
//! scans the server's sources for them).

use crate::fs::Root;
use crate::{GraphError, GraphReader, GraphWriter, DEFAULT_LOCK_WAIT};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The most project folders looked at when one is searched for.
const MAX_PROJECT_DIRS: usize = 10_000;
/// The longest readable part of a project folder's name.
const MAX_SLUG: usize = 40;
/// The longest project id a folder is made for.
pub const MAX_ID: usize = 1024;
/// The marker file holding a project folder's id.
const MARKER: &str = ".noevia-project-id";
/// The prefix of the temporary file a marker is written to first.
const MARKER_TMP: &str = ".noevia-project-id.tmp-";

/// Which scope's root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place<'a> {
    /// The v1 flat graph: the brain folder itself (what runs today).
    Legacy,
    /// The account's global scope.
    Global,
    /// One project (`name` only makes the folder readable; the folder is found by `id`).
    Project { id: &'a str, name: &'a str },
}

/// The brain folder of one account.
#[derive(Debug, Clone)]
pub struct Brain {
    dir: PathBuf,
}

/// `name` reduced to `[a-z0-9-]`, runs of other characters becoming one `-`, at most [`MAX_SLUG`]
/// characters, never empty and never starting or ending with `-`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = true;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let mut out: String = out.chars().take(MAX_SLUG).collect();
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "project".to_owned()
    } else {
        out
    }
}

/// The first 32 hex digits of the SHA-256 of `id`: the folder suffix.
pub fn id_suffix(id: &str) -> String {
    let digest = Sha256::digest(id.as_bytes());
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// The folder name of a project: `<slug>--<suffix of the id>`.
pub fn project_folder(id: &str, name: &str) -> String {
    format!("{}--{}", slug(name), id_suffix(id))
}

fn valid_id(id: &str) -> Result<(), GraphError> {
    if id.is_empty() || id.len() > MAX_ID {
        return Err(GraphError::RootInvalid);
    }
    Ok(())
}

/// A real directory (not a symlink, not a file) or nothing.
fn real_dir(p: &Path) -> Result<bool, GraphError> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => Ok(true),
        Ok(_) => Err(GraphError::PathEscape),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(GraphError::Io(e.kind())),
    }
}

/// Makes `parent/name` (0700) when it is missing; refuses a link or a file in its place.
fn ensure_dir(parent: &Path, name: &str) -> Result<PathBuf, GraphError> {
    use std::os::unix::fs::DirBuilderExt;
    let at = parent.join(name);
    if !real_dir(&at)? {
        let mut b = fs::DirBuilder::new();
        b.mode(0o700);
        match b.create(&at) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(GraphError::Io(e.kind())),
        }
        if !real_dir(&at)? {
            return Err(GraphError::RootInvalid);
        }
    }
    Ok(at)
}

/// The id a project folder's marker holds: `Ok(None)` when there is no marker, an error for a marker that is
/// not a small regular file (never followed through a link).
fn read_marker(dir: &Path) -> Result<Option<String>, GraphError> {
    use std::os::unix::fs::OpenOptionsExt;
    let p = dir.join(MARKER);
    let f = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&p)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(GraphError::ScopeMismatch),
    };
    let m = f.metadata().map_err(|e| GraphError::Io(e.kind()))?;
    if !m.is_file() || m.len() > MAX_ID as u64 {
        return Err(GraphError::ScopeMismatch);
    }
    // Never more than the cap, even if the file grew after the size check.
    let mut s = String::new();
    f.take(MAX_ID as u64 + 1)
        .read_to_string(&mut s)
        .map_err(|_| GraphError::ScopeMismatch)?;
    if s.len() > MAX_ID {
        return Err(GraphError::ScopeMismatch);
    }
    Ok(Some(s))
}

/// Writes the marker whole under a temporary name, then links it into place: a stopped write leaves a temp
/// file (swept on the next claim), never a partial marker; an existing marker is never replaced.
fn publish_marker(dir: &Path, id: &str) -> Result<(), GraphError> {
    let tmp = dir.join(format!("{MARKER_TMP}{}", std::process::id()));
    let io = |e: std::io::Error| GraphError::Io(e.kind());
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(io)?;
    f.write_all(id.as_bytes()).map_err(io)?;
    f.sync_all().map_err(io)?;
    let linked = fs::hard_link(&tmp, dir.join(MARKER)).map_err(io);
    let _ = fs::remove_file(&tmp);
    linked
}

impl Brain {
    /// The account's brain folder (the caller has made it; this never makes it).
    pub fn new(dir: impl Into<PathBuf>) -> Brain {
        Brain { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The brain folder must be a real directory, as a legacy root's is.
    fn check_dir(&self) -> Result<(), GraphError> {
        // `Path::components` drops a trailing `/` and `.`, so `brain-link/` and `brain-link/.` are checked as
        // the link `brain-link` itself, not as the directory it points at.
        let clean: PathBuf = self.dir.components().collect();
        if real_dir(&clean).map_err(|_| GraphError::RootInvalid)? {
            Ok(())
        } else {
            Err(GraphError::RootInvalid)
        }
    }

    /// The existing folder of project `id`: a real directory ending in the id's suffix whose marker holds
    /// the id (the lexically first when, against the rules, there are several). Links, files and folders of
    /// another id are skipped. A search that cannot finish (over [`MAX_PROJECT_DIRS`] entries, an unreadable
    /// listing) is an error, never "none".
    fn find_project(&self, id: &str) -> Result<Option<PathBuf>, GraphError> {
        valid_id(id)?;
        let projects = self.dir.join("projects");
        if !real_dir(&projects)? {
            return Ok(None);
        }
        let suffix = format!("--{}", id_suffix(id));
        let mut names: Vec<String> = Vec::new();
        let entries = fs::read_dir(&projects).map_err(|e| GraphError::Io(e.kind()))?;
        for (n, entry) in entries.enumerate() {
            if n >= MAX_PROJECT_DIRS {
                return Err(GraphError::RootInvalid);
            }
            let entry = entry.map_err(|e| GraphError::Io(e.kind()))?;
            if let Some(name) = entry.file_name().to_str() {
                if name.ends_with(&suffix) {
                    names.push(name.to_owned());
                }
            }
        }
        names.sort();
        for name in names {
            let at = projects.join(&name);
            // A planted link or file, a folder that vanished, and one holding another id (or a marker that
            // is not usable) are skipped; a failure to look (an I/O error) is an error, never "none".
            match real_dir(&at) {
                Ok(true) => {}
                Ok(false) | Err(GraphError::PathEscape) => continue,
                Err(e) => return Err(e),
            }
            match read_marker(&at) {
                Ok(Some(m)) if m == id => return Ok(Some(at)),
                Ok(_) | Err(GraphError::ScopeMismatch) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(None)
    }

    /// Finds project `id`'s folder or makes it, under an exclusive lock on `projects/` so two first writes
    /// end in one folder.
    fn find_or_make_project(&self, id: &str, name: &str) -> Result<PathBuf, GraphError> {
        if let Some(at) = self.find_project(id)? {
            return Ok(at);
        }
        let projects = ensure_dir(&self.dir, "projects")?;
        let _lock = Root::open(&projects)?.lock(DEFAULT_LOCK_WAIT)?;
        if let Some(at) = self.find_project(id)? {
            return Ok(at);
        }
        let at = ensure_dir(&projects, &project_folder(id, name))?;
        match read_marker(&at)? {
            Some(m) if m == id => {}
            // Another id's folder under exactly this name: never claimed.
            Some(_) => return Err(GraphError::ScopeMismatch),
            None => {
                // Made by a write that stopped before its marker: claimed only while empty (stale marker
                // temp files of such a write do not count).
                let mut stale = Vec::new();
                for e in fs::read_dir(&at).map_err(|e| GraphError::Io(e.kind()))? {
                    let e = e.map_err(|e| GraphError::Io(e.kind()))?;
                    match e.file_name().to_str() {
                        Some(n) if n.starts_with(MARKER_TMP) => stale.push(e.path()),
                        _ => return Err(GraphError::ScopeMismatch),
                    }
                }
                for p in stale {
                    let _ = fs::remove_file(p);
                }
                publish_marker(&at, id)?;
            }
        }
        Ok(at)
    }

    /// A reader for the scope. It makes nothing: a scope with no folder yet is [`GraphError::RootInvalid`].
    pub fn reader(&self, place: &Place<'_>) -> Result<GraphReader, GraphError> {
        let root = match place {
            Place::Legacy => self.dir.clone(),
            Place::Global => {
                self.check_dir()?;
                self.dir.join("global")
            }
            Place::Project { id, .. } => {
                self.check_dir()?;
                self.find_project(id)?.ok_or(GraphError::RootInvalid)?
            }
        };
        GraphReader::open(&root)
    }

    /// A writer for the scope; its folders are made when missing.
    pub fn writer(&self, place: &Place<'_>) -> Result<GraphWriter, GraphError> {
        let root = match place {
            Place::Legacy => self.dir.clone(),
            Place::Global => {
                self.check_dir()?;
                ensure_dir(&self.dir, "global")?
            }
            Place::Project { id, name } => {
                self.check_dir()?;
                valid_id(id)?;
                self.find_or_make_project(id, name)?
            }
        };
        GraphWriter::open(&root)
    }
}
