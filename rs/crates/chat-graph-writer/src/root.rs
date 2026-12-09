//! Where a memory scope lives on disk (Brain v2, PR 2b): one pinned root per scope under the account's
//! brain folder, so a scope can only ever see its own files.
//!
//! ```text
//! <brain>/                       the folder the server names (the v1 graph is still here)
//! <brain>/global/                the account's global scope
//! <brain>/projects/<slug>--<h>/  one project: <slug> is the project name reduced to [a-z0-9-] (at most 40),
//!                                <h> the 16-digit hash of the project id
//! ```
//!
//! A project is found by its hash, never by its name: renaming the project keeps its folder, and a name
//! can never put a path component in the way (it is reduced to `[a-z0-9-]`; a name of dots or slashes
//! becomes `project`). Every folder is made one component at a time, mode 0700, and a component that is
//! a symlink or not a directory is refused, so `projects/` or a project folder swapped for a link
//! to another scope's (or any) folder is never followed. The files below a root are then opened by the
//! existing [`GraphReader`] / [`GraphWriter`], which pin that root and refuse symlinks, hard links and
//! traversal.
//!
//! Not closed: a process of the same account that swaps `projects/` for a link between the check and the
//! open could redirect one open (the pinned root below it is then still the final folder it names). That
//! needs write access to the account's own brain folder, which the server's own user already has.
//!
//! [`Brain`] is the one constructor the server uses: it never names the raw `open` functions (a test in
//! the server crate scans its sources for them).

use crate::names::hash_hex;
use crate::{GraphError, GraphReader, GraphWriter};
use std::fs;
use std::path::{Path, PathBuf};

/// The most project folders looked at when one is searched for by its hash.
const MAX_PROJECT_DIRS: usize = 10_000;
/// The longest readable part of a project folder's name.
const MAX_SLUG: usize = 40;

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

/// The folder name of a project: `<slug>--<hash of the id>`.
pub fn project_folder(id: &str, name: &str) -> String {
    format!("{}--{}", slug(name), hash_hex(id))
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

impl Brain {
    /// The account's brain folder (the caller has made it; this never makes it).
    pub fn new(dir: impl Into<PathBuf>) -> Brain {
        Brain { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The existing folder of project `id`, found by its hash (the lexically first when, against the
    /// rules, there are several).
    fn find_project(&self, id: &str) -> Result<Option<PathBuf>, GraphError> {
        let projects = self.dir.join("projects");
        if !real_dir(&projects)? {
            return Ok(None);
        }
        let suffix = format!("--{}", hash_hex(id));
        let mut found: Option<String> = None;
        let entries = fs::read_dir(&projects).map_err(|e| GraphError::Io(e.kind()))?;
        for (n, entry) in entries.enumerate() {
            // A search that cannot finish is an error, never "no such project" (a writer would then make
            // a second folder for a project that has one).
            if n >= MAX_PROJECT_DIRS {
                return Err(GraphError::RootInvalid);
            }
            let entry = entry.map_err(|e| GraphError::Io(e.kind()))?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.ends_with(&suffix) && found.as_deref().is_none_or(|f| name < f) {
                found = Some(name.to_owned());
            }
        }
        match found {
            Some(name) => {
                let at = projects.join(name);
                real_dir(&at)?;
                Ok(Some(at))
            }
            None => Ok(None),
        }
    }

    /// A reader for the scope. It makes nothing: a scope with no folder yet is [`GraphError::RootInvalid`].
    pub fn reader(&self, place: &Place<'_>) -> Result<GraphReader, GraphError> {
        let root = match place {
            Place::Legacy => self.dir.clone(),
            Place::Global => self.dir.join("global"),
            Place::Project { id, .. } => self.find_project(id)?.ok_or(GraphError::RootInvalid)?,
        };
        GraphReader::open(&root)
    }

    /// A writer for the scope; its folders are made when missing.
    pub fn writer(&self, place: &Place<'_>) -> Result<GraphWriter, GraphError> {
        let root = match place {
            Place::Legacy => self.dir.clone(),
            Place::Global => ensure_dir(&self.dir, "global")?,
            Place::Project { id, name } => match self.find_project(id)? {
                Some(at) => at,
                None => {
                    let projects = ensure_dir(&self.dir, "projects")?;
                    ensure_dir(&projects, &project_folder(id, name))?;
                    // Two first writes of one project with different names may both have made a folder:
                    // both then open the lexically first, so the project is never split.
                    self.find_project(id)?.ok_or(GraphError::RootInvalid)?
                }
            },
        };
        GraphWriter::open(&root)
    }
}
