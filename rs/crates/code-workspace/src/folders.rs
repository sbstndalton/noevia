//! A person's own Code folders: `<account>/code-folders/<id>/` with a bare repository, `repo.git`, and what is known about
//! it, `folder.json`. Made whole or not at all, and only from bytes the caller chose (server-projects `code_import`).
//!
//! - Never in the sandbox's volume. A task gets a copy that needs nothing outside itself (`Workspaces::claim`).
//! - Bare, so that `merge_verified` can move `main` forward: nothing is checked out here.
//! - Every file is made new through directory descriptors, never through a link, not executable. git gets no template, hook,
//!   filter or attribute, and what it stored is compared with what was asked for before the folder can be seen.
use crate::git::{Git, RunOptions};
use crate::{remove_all, HOSTILE_OFF};
use js_json::{wtf16, JValue};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Beside `code-workspaces`, in the account's directory.
pub const DIR: &str = "code-folders";
/// The branch tasks start from.
pub const MAIN: &str = "main";
const REPO: &str = "repo.git";
const FACTS: &str = "folder.json";
const NEW: &str = ".new-";
const OUT: &str = ".out-";
/// A half-made folder older than this was left by a process that is gone.
const STALE: Duration = Duration::from_secs(60 * 60);
/// How long a folder that was taken out is kept before it goes for good.
const KEPT_OUT: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const LISTING: usize = 16 * 1024 * 1024;

/// A file of a new folder: its path (plain, relative, checked by the caller) and its bytes.
pub struct File<'a> {
    pub path: &'a str,
    pub bytes: &'a [u8],
}

pub struct Folders {
    root: PathBuf,
    git: Git,
}

/// Neither the server's nor the machine's own git settings have a say.
fn alone() -> Vec<(String, String)> {
    vec![
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_LITERAL_PATHSPECS".into(), "1".into()),
    ]
}

/// `f_` and 32 hex digits.
pub fn valid_id(id: &str) -> bool {
    id.strip_prefix("f_")
        .is_some_and(|h| h.len() == 32 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

fn other(why: &str) -> io::Error {
    io::Error::other(why.to_owned())
}

impl Folders {
    /// `account`: the account's own directory.
    pub fn new(account: &Path, git: Git) -> Folders {
        Folders {
            root: account.join(DIR),
            git,
        }
    }

    fn at(&self, id: &str) -> io::Result<PathBuf> {
        if valid_id(id) {
            Ok(self.root.join(id))
        } else {
            Err(io::ErrorKind::NotFound.into())
        }
    }

    /// The repository a task starts from.
    pub fn repo(&self, id: &str) -> io::Result<PathBuf> {
        let repo = self.at(id)?.join(REPO);
        // A link in its place is no folder of ours.
        if fs::symlink_metadata(&repo)?.is_dir() {
            Ok(repo)
        } else {
            Err(io::ErrorKind::NotFound.into())
        }
    }

    /// The folder's repository, for reading what it holds.
    pub fn objects(&self, id: &str) -> io::Result<crate::results::Objects> {
        let repo = self.repo(id)?;
        Ok(crate::results::Objects::new(self.git.clone(), alone(), repo))
    }

    pub fn facts(&self, id: &str) -> io::Result<JValue> {
        let file = self.at(id)?.join(FACTS);
        if !fs::symlink_metadata(&file)?.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let facts = wtf16::parse(&fs::read_to_string(file)?).map_err(|_| other("folder.json"))?;
        if facts.is_object() {
            Ok(facts)
        } else {
            Err(other("folder.json"))
        }
    }

    pub fn set_facts(&self, id: &str, facts: &JValue) -> io::Result<()> {
        write_facts(&self.at(id)?, facts)
    }

    /// The ids that are there, by name.
    pub fn ids(&self) -> io::Result<Vec<String>> {
        let entries = match fs::read_dir(&self.root) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries?,
        };
        let mut ids = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if valid_id(&name) && entry.file_type()?.is_dir() {
                ids.push(name);
            }
        }
        ids.sort();
        Ok(ids)
    }

    /// Makes folder `id` with these files as its one commit; without files, a commit that holds nothing.
    pub fn create(&self, id: &str, files: &[File<'_>], facts: &JValue) -> io::Result<()> {
        let there = self.at(id)?;
        private_dir(&self.root)?;
        if fs::symlink_metadata(&there).is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let new = self.root.join(format!("{NEW}{id}"));
        fs::create_dir(&new)?;
        let made = self.build(&new, files, facts).and_then(|()| {
            fs::rename(&new, &there)?;
            fs::File::open(&self.root)?.sync_all()
        });
        if made.is_err() {
            let _ = remove_all(&new.to_string_lossy());
        }
        made
    }

    fn build(&self, new: &Path, files: &[File<'_>], facts: &JValue) -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(new, fs::Permissions::from_mode(0o700))?;
        let tree = new.join("tree");
        fs::create_dir(&tree)?;
        let top = open_dir(&tree)?;
        for file in files {
            put(&top, file)?;
        }
        let repo = new.join(REPO);
        let (repo_at, tree_at) = (repo.to_string_lossy(), tree.to_string_lossy());
        self.git(
            new,
            &[
                "init",
                "--quiet",
                "--bare",
                "--template=",
                "--initial-branch",
                MAIN,
                &repo_at,
            ],
        )?;
        let git_dir = format!("--git-dir={repo_at}");
        let work_tree = format!("--work-tree={tree_at}");
        let here = [
            git_dir.as_str(),
            work_tree.as_str(),
            "-c",
            "core.bare=false",
        ];
        let run = |more: &[&str]| self.git(new, &[&here[..], more].concat());
        // `--force`: an ignore list of the server's own must not leave a file out.
        run(&["add", "--all", "--force", "--", "."])?;
        run(&[
            "-c",
            "user.name=noevia",
            "-c",
            "user.email=noevia@localhost",
            "commit",
            "--quiet",
            "--no-verify",
            "--allow-empty",
            "-m",
            "Brought in",
        ])?;
        let _ = fs::remove_file(repo.join("index"));
        let listing = run(&[
            "ls-tree", "-r", "-z",
            // Not `--format`: that quotes every name that isn't plain ASCII, also with `-z`.
            "--long", MAIN,
        ])?;
        same(&listing, files)?;
        remove_all(&tree_at)?;
        write_facts(new, facts)
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> io::Result<String> {
        const PLAIN: [&str; 12] = [
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.safecrlf=false",
            "-c",
            "core.excludesFile=/dev/null",
            "-c",
            "core.fileMode=false",
            "-c",
            "gc.auto=0",
            // The folder's own files and its name are synced: what git wrote must be there as well after a power cut.
            "-c",
            "core.fsync=all",
        ];
        let line: Vec<String> = HOSTILE_OFF
            .iter()
            .chain(&PLAIN)
            .chain(args)
            .map(|a| (*a).to_owned())
            .collect();
        let options = RunOptions {
            env: alone(),
            max_buffer: Some(LISTING),
            raw: true,
            input: None,
        };
        // git's words can hold names: only that it failed goes on.
        self.git
            .run(&line, Some(cwd), &options)
            .map_err(|e| {
                if e.stderr.contains("No space left on device") {
                    rustix::io::Errno::NOSPC.into()
                } else {
                    other("git")
                }
            })
    }

    /// Takes a folder out: gone from the list at once, from the disk after [`KEPT_OUT`].
    pub fn take_out(&self, id: &str) -> io::Result<()> {
        let there = self.at(id)?;
        let out = self.root.join(format!("{OUT}{id}"));
        fs::rename(&there, &out)?;
        // Its age counts from now.
        fs::File::open(&out)?.set_modified(SystemTime::now())
    }

    /// Removes what a process that is gone left half made, and what was taken out long enough ago.
    pub fn sweep(&self, now: SystemTime) {
        self.sweep_older(now, STALE);
    }

    /// The same as the server starts: whoever was making a folder is gone, however short ago.
    pub fn sweep_at_start(&self) {
        self.sweep_older(SystemTime::now(), Duration::ZERO);
    }

    fn sweep_older(&self, now: SystemTime, half_made: Duration) {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let keep = if name.starts_with(NEW) {
                half_made
            } else if name.starts_with(OUT) {
                KEPT_OUT
            } else {
                continue;
            };
            let age = fs::symlink_metadata(entry.path())
                .and_then(|m| m.modified())
                .ok()
                .and_then(|at| now.duration_since(at).ok());
            if age.is_some_and(|a| a > keep) {
                let _ = remove_all(&entry.path().to_string_lossy());
            }
        }
    }
}

fn private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    if fs::symlink_metadata(dir)?.is_dir() {
        Ok(())
    } else {
        Err(io::ErrorKind::NotADirectory.into())
    }
}

fn write_facts(folder: &Path, facts: &JValue) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let text = wtf16::stringify(facts).ok_or_else(|| other("folder.json"))?;
    let new = folder.join(".folder.json.new");
    let _ = fs::remove_file(&new);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(new, folder.join(FACTS))
}

fn open_dir(path: &Path) -> io::Result<rustix::fd::OwnedFd> {
    use rustix::fs::{open, Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    Ok(open(path, flags, Mode::empty())?)
}

/// Makes one file below `top`, its directories with it. No step follows a link or takes what is already there.
fn put(top: &rustix::fd::OwnedFd, file: &File<'_>) -> io::Result<()> {
    use rustix::fs::{mkdirat, openat, Mode, OFlags};
    use rustix::io::Errno;
    let parts: Vec<&str> = file.path.split('/').collect();
    if parts
        .iter()
        .any(|p| matches!(*p, "" | "." | "..") || p.contains('\0'))
    {
        return Err(other("path"));
    }
    let Some((name, dirs)) = parts.split_last() else {
        return Err(other("path"));
    };
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut at = top.try_clone()?;
    for dir in dirs {
        match mkdirat(&at, *dir, Mode::from_raw_mode(0o755)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(e) => return Err(e.into()),
        }
        at = openat(&at, *dir, flags, Mode::empty())?;
    }
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let made = openat(&at, *name, flags, Mode::from_raw_mode(0o644))?;
    fs::File::from(made).write_all(file.bytes)
}

/// Whether git stored exactly these files, all of them plain.
fn same(listing: &str, files: &[File<'_>]) -> io::Result<()> {
    // `<mode> <type> <id> <size, padded>\t<path>`
    let entry = |line: &str| {
        let (facts, path) = line.split_once('\t')?;
        let facts: Vec<&str> = facts.split_whitespace().collect();
        let [mode, kind, _, size] = facts.as_slice() else {
            return None;
        };
        Some(format!("{mode} {kind} {size} {path}"))
    };
    let lines = listing.split('\0').filter(|l| !l.is_empty());
    let Some(mut stored) = lines.map(entry).collect::<Option<Vec<String>>>() else {
        return Err(other("git's list"));
    };
    let mut asked: Vec<String> = files
        .iter()
        .map(|f| format!("100644 blob {} {}", f.bytes.len(), f.path))
        .collect();
    stored.sort_unstable();
    asked.sort_unstable();
    if stored == asked {
        Ok(())
    } else {
        Err(other("git stored something else"))
    }
}
