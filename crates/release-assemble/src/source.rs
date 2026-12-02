//! The real [`Source`]: `git archive` for `self` components and an authenticated https download for
//! pinned ones (the repos are private: the read-only token goes to curl on stdin), the way
//! assemble-release.sh does them, with the archives read and written by [`crate::tar`] instead of
//! `tar -x`. Every child process runs under a deadline.

use crate::digest;
use crate::plan::Source;
use crate::tar;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// `git` and `curl` against one noevia checkout.
pub struct ProcessSource {
    /// The noevia checkout (`$repo`).
    pub repo: PathBuf,
    /// The noevia sha as given (`$sha`, used in refusals).
    pub sha: String,
    /// What it resolved to (`$full_sha`).
    pub full_sha: String,
    /// Scratch directory for archives (`$work`).
    pub work: PathBuf,
    /// The download program (default `curl`).
    pub curl: OsString,
    /// The base download URL (default `https://codeload.github.com/sbstndalton`).
    pub base_url: String,
    /// Deadline per child process.
    pub deadline: Duration,
    /// The read-only token for the private repos (default [`read_token_from_env`]). It reaches curl as an
    /// `Authorization` header on stdin (`-H @-`), never on the command line or in the URL.
    pub read_token: Option<String>,
    /// Ceilings on a downloaded archive (default [`tar::LIMITS`], as the shell's `fetch_remote`).
    pub limits: tar::Limits,
}

/// `$NOEVIA_READ_TOKEN`, else the first line of `$NOEVIA_READ_TOKEN_FILE` (default
/// `$HOME/.config/noevia/github-read-token`), as `deploy/tools/lib/gh-read.sh` reads it.
pub fn read_token_from_env() -> Option<String> {
    if let Some(t) = std::env::var("NOEVIA_READ_TOKEN")
        .ok()
        .filter(|t| !t.is_empty())
    {
        return Some(t);
    }
    let file = std::env::var_os("NOEVIA_READ_TOKEN_FILE")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join(".config/noevia/github-read-token"))
        })?;
    let text = std::fs::read_to_string(file).ok()?;
    let line = text.lines().next()?.trim_end_matches('\r');
    (!line.is_empty()).then(|| line.to_string())
}

impl ProcessSource {
    pub fn new(repo: PathBuf, sha: String, full_sha: String, work: PathBuf) -> Self {
        ProcessSource {
            repo,
            sha,
            full_sha,
            work,
            curl: OsString::from("curl"),
            base_url: "https://codeload.github.com/sbstndalton".into(),
            deadline: Duration::from_secs(600),
            read_token: read_token_from_env(),
            limits: tar::LIMITS,
        }
    }
}

/// Run to completion within `deadline` (killed after it); stdout and stderr are discarded.
pub fn run_with_deadline(cmd: &mut Command, deadline: Duration) -> bool {
    run_with_deadline_input(cmd, deadline, None)
}

/// [`run_with_deadline`] with `input` written to the child's stdin (then closed); no input is a null stdin.
pub fn run_with_deadline_input(
    cmd: &mut Command,
    deadline: Duration,
    input: Option<&[u8]>,
) -> bool {
    let stdin = if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let Ok(mut child) = cmd
        .stdin(stdin)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let (Some(bytes), Some(mut pipe)) = (input, child.stdin.take()) {
        use std::io::Write;
        // A child that exits without reading closes the pipe; its exit status decides.
        let _ = pipe.write_all(bytes);
    }
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if start.elapsed() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

#[cfg(unix)]
impl Source for ProcessSource {
    fn export_self(&mut self, dest: &Path, prefix: &str, paths: &[&str]) -> Result<(), String> {
        let mut specs = Vec::with_capacity(paths.len());
        for p in paths {
            let spec = format!("{prefix}/{p}");
            let ok = run_with_deadline(
                Command::new("git")
                    .arg("-C")
                    .arg(&self.repo)
                    .arg("cat-file")
                    .arg("-e")
                    .arg(format!("{}:{spec}", self.full_sha)),
                self.deadline,
            );
            if !ok {
                return Err(format!("{spec} is missing at {}", self.sha));
            }
            specs.push(spec);
        }
        let strip = prefix.bytes().filter(|b| *b == b'/').count() + 1;
        let archive = self
            .work
            .join(format!("export-{}.tar", prefix.replace('/', "_")));
        let ok = run_with_deadline(
            Command::new("git")
                .arg("-C")
                .arg(&self.repo)
                .arg("archive")
                .arg("--format=tar")
                .arg("-o")
                .arg(&archive)
                .arg(&self.full_sha)
                .arg("--")
                .args(&specs),
            self.deadline,
        );
        if !ok {
            return Err(format!("git archive of {prefix} failed at {}", self.sha));
        }
        let entries = std::fs::File::open(&archive)
            .and_then(|mut f| tar::read_all(&mut f))
            .map_err(|e| format!("export of {prefix}: {e}"))?;
        let _ = std::fs::remove_file(&archive);
        std::fs::create_dir_all(dest).map_err(|e| format!("export of {prefix}: {e}"))?;
        tar::extract(&entries, strip, dest).map_err(|e| format!("export of {prefix}: {e}"))?;
        Ok(())
    }

    fn fetch(
        &mut self,
        repo: &str,
        reference: &str,
        sha256: &str,
        dest: &Path,
    ) -> Result<(), String> {
        let tgz = self.work.join(format!("{repo}.tar.gz"));
        let url = format!("{}/{repo}/tar.gz/{reference}", self.base_url);
        let token = self.read_token.as_deref().ok_or_else(|| {
            "no GitHub read token for the private noevia repos: set NOEVIA_READ_TOKEN or create \
             $HOME/.config/noevia/github-read-token (mode 600)"
                .to_string()
        })?;
        let header = format!("Authorization: Bearer {token}\n");
        let max = self.limits.compressed_bytes;
        let ok = run_with_deadline_input(
            Command::new(&self.curl)
                .args([
                    "-H",
                    "@-",
                    "-fsSL",
                    "--proto",
                    "=https",
                    "--tlsv1.2",
                    "--retry",
                    "3",
                    "--max-filesize",
                ])
                .arg(max.to_string())
                .arg("-o")
                .arg(&tgz)
                .arg(&url),
            self.deadline,
            Some(header.as_bytes()),
        );
        if !ok {
            let _ = std::fs::remove_file(&tgz);
            return Err(format!("could not download {repo} at {reference}"));
        }
        // #3157: every refusal below comes before anything is written to `dest`, and drops the download.
        let checked = std::fs::metadata(&tgz)
            .map_err(|_| format!("could not download {repo} at {reference}"))
            .and_then(|m| {
                if m.len() > max {
                    Err(format!(
                        "{repo} tarball at {reference} is over the release archive limit of {max} compressed bytes"
                    ))
                } else {
                    Ok(())
                }
            })
            .and_then(|()| digest::check_tarball(&tgz, repo, reference, sha256))
            .and_then(|()| {
                std::fs::File::open(&tgz)
                    .and_then(|mut f| tar::read_gz_limited(&mut f, &self.limits))
                    .map_err(|e| format!("{repo} tarball at {reference}: {e}"))
            });
        let _ = std::fs::remove_file(&tgz);
        let entries = checked?;
        std::fs::create_dir_all(dest).map_err(|e| format!("{repo}: {e}"))?;
        tar::extract(&entries, 1, dest)
            .map_err(|e| format!("{repo} tarball at {reference}: {e}"))?;
        Ok(())
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
}
