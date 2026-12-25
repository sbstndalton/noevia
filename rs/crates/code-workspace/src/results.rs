//! What a finished task or a folder holds, for its person to take: read from git's own objects of one commit, never from a
//! working copy, so there is nothing on the disk to follow. Names are given as git has them; what may be handed out is
//! the caller's question (server-projects `code_import::handed_out`).
use crate::git::{Git, RunOptions};
use crate::{branch_name_ok, hostile, Workspaces};
use std::io;
use std::path::PathBuf;

/// git's list of a commit's files, or of a change's.
const LISTING: usize = 32 * 1024 * 1024;
/// A link's target is a path.
const LINK: u64 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Link,
    /// Another repository's commit, or what git may think of next.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    pub path: String,
    pub id: String,
    pub kind: Kind,
    pub size: u64,
}

/// What a task changed: the files as they are at its head, and the names that are gone there.
#[derive(Debug, Default)]
pub struct Changed {
    pub files: Vec<Object>,
    pub gone: Vec<String>,
    /// Those of `files` that have no lines to show.
    pub binary: std::collections::BTreeSet<String>,
}

fn other(why: &str) -> io::Error {
    io::Error::other(why.to_owned())
}

fn commit_ok(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// One repository, for reading only.
pub struct Objects {
    git: Git,
    env: Vec<(String, String)>,
    repo: PathBuf,
}

impl Objects {
    pub(crate) fn new(git: Git, env: Vec<(String, String)>, repo: PathBuf) -> Objects {
        Objects { git, env, repo }
    }

    fn run(&self, list: &[&str], input: Option<Vec<u8>>, most: usize) -> io::Result<Vec<u8>> {
        let options = RunOptions {
            env: self.env.clone(),
            max_buffer: Some(most),
            raw: true,
            input,
        };
        // git's words can hold names: only that it failed goes on.
        self.git
            .run_bytes(&hostile(list), Some(&self.repo), &options)
            .map_err(|_| other("git"))
    }

    /// The commit a branch is at.
    pub fn tip(&self, branch: &str) -> io::Result<String> {
        if !branch_name_ok(branch) {
            return Err(other("branch"));
        }
        let rev = format!("refs/heads/{branch}^{{commit}}");
        let out = self.run(&["rev-parse", "--verify", "--quiet", &rev], None, 1024)?;
        let id = String::from_utf8_lossy(&out).trim().to_owned();
        commit_ok(&id).then_some(id).ok_or_else(|| other("commit"))
    }

    /// Every file of a commit.
    pub fn list(&self, commit: &str) -> io::Result<Vec<Object>> {
        if !commit_ok(commit) {
            return Err(other("commit"));
        }
        // `<mode> <type> <id> <size, padded>\t<path>`
        let out = self.run(&["ls-tree", "-r", "-z", "--long", commit], None, LISTING)?;
        let line = |line: &[u8]| -> Option<Object> {
            let line = String::from_utf8_lossy(line);
            let (facts, path) = line.split_once('\t')?;
            let facts: Vec<&str> = facts.split_whitespace().collect();
            let [mode, _, id, size] = facts.as_slice() else {
                return None;
            };
            let kind = match *mode {
                "100644" | "100755" | "100664" => Kind::File,
                "120000" => Kind::Link,
                _ => Kind::Other,
            };
            Some(Object {
                path: path.to_owned(),
                id: (*id).to_owned(),
                kind,
                size: if kind == Kind::Other { 0 } else { size.parse().ok()? },
            })
        };
        out.split(|b| *b == 0)
            .filter(|l| !l.is_empty())
            .map(|l| line(l).ok_or_else(|| other("git's list")))
            .collect()
    }

    /// What lies between two commits.
    pub fn changed(&self, base: &str, head: &str) -> io::Result<Changed> {
        if !commit_ok(base) || !commit_ok(head) {
            return Err(other("commit"));
        }
        let names = ["diff", "--no-ext-diff", "--no-renames", "--name-status", "-z", base, head, "--"];
        let out = self.run(&names, None, LISTING)?;
        let mut fields = out.split(|b| *b == 0);
        let mut there = std::collections::BTreeSet::new();
        let mut changed = Changed::default();
        while let (Some(state), Some(path)) = (fields.next().filter(|f| !f.is_empty()), fields.next()) {
            let path = String::from_utf8_lossy(path).into_owned();
            if state == b"D" {
                changed.gone.push(path);
            } else {
                there.insert(path);
            }
        }
        // `<added>\t<deleted>\t<path>`, both `-` for what isn't text.
        let count = ["diff", "--no-ext-diff", "--no-textconv", "--no-renames", "--numstat", "-z", base, head, "--"];
        for line in self.run(&count, None, LISTING)?.split(|b| *b == 0) {
            if let Some(path) = line.strip_prefix(b"-\t-\t") {
                changed.binary.insert(String::from_utf8_lossy(path).into_owned());
            }
        }
        changed.files = self.list(head)?;
        changed.files.retain(|f| there.contains(&f.path));
        if changed.files.len() == there.len() {
            Ok(changed)
        } else {
            Err(other("git's list"))
        }
    }

    /// The bytes of these objects, in their order. The caller has added up their sizes.
    pub fn read(&self, wanted: &[&Object]) -> io::Result<Vec<Vec<u8>>> {
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        if !wanted.iter().all(|o| commit_ok(&o.id)) {
            return Err(other("object"));
        }
        let ask: String = wanted.iter().map(|o| format!("{}\n", o.id)).collect();
        let most = wanted.iter().map(|o| o.size + 128).sum::<u64>();
        let most = usize::try_from(most).map_err(|_| other("size"))?;
        let out = self.run(&["cat-file", "--batch"], Some(ask.into_bytes()), most)?;
        let mut rest = out.as_slice();
        let mut all = Vec::with_capacity(wanted.len());
        for object in wanted {
            // `<id> blob <size>\n<bytes>\n`
            let head = format!("{} blob {}\n", object.id, object.size);
            let size = usize::try_from(object.size).map_err(|_| other("size"))?;
            let body = rest
                .strip_prefix(head.as_bytes())
                .ok_or_else(|| other("git's answer"))?;
            let bytes = body.get(..size).ok_or_else(|| other("git's answer"))?;
            rest = body
                .get(size..)
                .and_then(|r| r.strip_prefix(b"\n"))
                .ok_or_else(|| other("git's answer"))?;
            all.push(bytes.to_vec());
        }
        Ok(all)
    }

    /// Whether something in the commit would lead out of a copy of it: another repository, or a link that is absolute or
    /// climbs above the top.
    pub fn leads_out(&self, all: &[Object]) -> io::Result<bool> {
        if all.iter().any(|o| o.kind == Kind::Other || o.kind == Kind::Link && o.size > LINK) {
            return Ok(true);
        }
        let links: Vec<&Object> = all.iter().filter(|o| o.kind == Kind::Link).collect();
        let targets = self.read(&links)?;
        Ok(links
            .iter()
            .zip(targets)
            .any(|(link, target)| !stays_in(&link.path, &target)))
    }
}

/// Whether a link at `path` can only point into the same tree, read as text: a link on the way may lead elsewhere, but
/// that one is asked the same.
fn stays_in(path: &str, target: &[u8]) -> bool {
    let Ok(target) = std::str::from_utf8(target) else {
        return false;
    };
    if target.is_empty() || target.starts_with('/') || target.contains(['\\', ':', '\0']) {
        return false;
    }
    let mut deep = path.matches('/').count();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            // Nothing below a name that may itself be a link is counted as a way back up.
            ".." if deep > 0 => deep -= 1,
            ".." => return false,
            ".git" => return false,
            _ => deep += 1,
        }
    }
    // `a/../../x` passes the count when `a` is a link to a deeper place: only ways up at the start are plain.
    let mut down = false;
    target.split('/').all(|part| {
        let up = part == "..";
        down |= !matches!(part, "" | "." | "..");
        !(up && down)
    })
}

impl Workspaces {
    /// The repository a cleanly released task's branch lies in, with the commits it began and ended at.
    pub fn outcome(&self, task_id: &str) -> io::Result<Option<(Objects, String, String)>> {
        let _held = self.guard();
        let record = self
            .read(task_id)
            .map_err(|_| other("record"))?
            .ok_or_else(|| other("record"))?;
        let of = |key: &str| record.get(key).as_str().unwrap_or("").to_owned();
        let (base, head) = (of("baseSha"), of("headSha"));
        if of("status") != "released" || !commit_ok(&base) || !commit_ok(&head) {
            return Ok(None);
        }
        let objects = Objects::new(self.git.clone(), self.env().env, PathBuf::from(of("repo")));
        Ok(Some((objects, base, head)))
    }
}

#[cfg(test)]
mod tests {
    use super::stays_in;

    #[test]
    fn a_link_stays_in_or_it_does_not() {
        for (path, target) in [
            ("a", "b"),
            ("d/a", "../b"),
            ("d/e/a", "../../b/c"),
            ("node_modules/.bin/x", "../x/bin/x.js"),
            ("d/a", "./b"),
        ] {
            assert!(stays_in(path, target.as_bytes()), "{path} {target}");
        }
        for (path, target) in [
            ("a", ""),
            ("a", "/etc/passwd"),
            ("a", "../b"),
            ("d/a", "../../b"),
            ("d/a", "e/../../../b"),
            ("d/a", "e/../b"),
            ("a", ".git/config"),
            ("a", "C:\\x"),
            ("a", "b\\..\\c"),
        ] {
            assert!(!stays_in(path, target.as_bytes()), "{path} {target}");
        }
        assert!(!stays_in("a", b"\xff"));
    }
}
