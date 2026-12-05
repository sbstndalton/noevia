//! Process identity from `/proc`. A pid or pgid alone can be reused once its processes are gone;
//! a pid together with its start time cannot. Used for process groups that outlived SIGKILL
//! (noevia#2447) and for the record of running backends that a restarted router reaps
//! (noevia#2444). Without `/proc` nothing can be verified: groups fall back to `killpg(pgid, 0)`
//! and a restarted router reaps nothing. A record names the boot it was made in, since start times
//! count from boot, and a lock held for the router's lifetime keeps a second router off the record
//! (noevia-rs#859).

use nix::sys::signal::killpg;
use nix::unistd::Pid;
use rustix::fs::{flock, FlockOperation};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The process group and the start time (clock ticks since boot) of a running process; `None`
/// when there is no such process, it is a zombie, or `/proc` cannot be read.
pub fn stat(pid: i32) -> Option<(i32, u64)> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name (field 2) is in parentheses and may itself contain them.
    let rest = text.get(text.rfind(')')? + 1..)?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // fields[0] is field 3 (state), fields[2] field 5 (pgrp), fields[19] field 22 (starttime).
    if matches!(fields.first(), Some(&"Z") | Some(&"X") | None) {
        return None;
    }
    Some((fields.get(2)?.parse().ok()?, fields.get(19)?.parse().ok()?))
}

fn have_proc() -> bool {
    Path::new("/proc/self/stat").exists()
}

/// This boot's identity (`/proc/sys/kernel/random/boot_id`); `None` without `/proc`.
pub fn boot_id() -> Option<String> {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let id = id.trim();
    (!id.is_empty()).then(|| id.to_owned())
}

/// One process, identified by its pid and its start time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub pid: i32,
    pub start: u64,
}

impl Member {
    pub fn running_in(&self, pgid: i32) -> bool {
        stat(self.pid) == Some((pgid, self.start))
    }
}

/// The running members of process group `pgid`; `None` without `/proc`.
pub fn members(pgid: i32) -> Option<Vec<Member>> {
    if !have_proc() {
        return None;
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse().ok()) else {
            continue;
        };
        if let Some((pg, start)) = stat(pid) {
            if pg == pgid {
                out.push(Member { pid, start });
            }
        }
    }
    Some(out)
}

/// A process group that outlived SIGKILL, with the members seen at that moment. It counts as
/// alive only while one of those same processes is: a later, unrelated group that reuses the
/// number does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StuckGroup {
    pub pgid: i32,
    /// `None`: `/proc` was not readable, so liveness falls back to `killpg(pgid, 0)`.
    members: Option<Vec<Member>>,
}

impl StuckGroup {
    pub fn snapshot(pgid: i32) -> StuckGroup {
        match members(pgid) {
            Some(ms) => StuckGroup::with_members(pgid, ms),
            None => StuckGroup::unreadable(pgid),
        }
    }

    /// A group whose members could not be listed (`/proc` unreadable).
    pub fn unreadable(pgid: i32) -> StuckGroup {
        StuckGroup {
            pgid,
            members: None,
        }
    }

    /// Whether its members were listed, so that [`Self::alive`] follows those processes rather
    /// than the bare number.
    pub fn verified(&self) -> bool {
        self.members.is_some()
    }

    pub fn with_members(pgid: i32, members: Vec<Member>) -> StuckGroup {
        StuckGroup {
            pgid,
            members: Some(members),
        }
    }

    pub fn alive(&self) -> bool {
        match &self.members {
            Some(ms) => ms.iter().any(|m| m.running_in(self.pgid)),
            None => killpg(Pid::from_raw(self.pgid), None).is_ok(),
        }
    }
}

/// A backend this router started: the group leader's pid (its pgid) and start time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owned {
    pub model: String,
    pub pgid: i32,
    /// `None` when `/proc` could not be read at spawn: such an entry is never reaped.
    pub start: Option<u64>,
    /// The boot it was started in ([`boot_id`]). Start times count from boot, so an entry of
    /// another boot (or of none) is never acted on (noevia-rs#859).
    #[serde(default)]
    pub boot: Option<String>,
}

const STATE_FILE: &str = "router-backends.json";
const LOCK_FILE: &str = "router-backends.lock";

/// Take the record's lock for the router's lifetime: an exclusive flock, released when the file
/// is closed (the router exits, however it ends). A second router on the same logdir would see
/// the first one's live backends as orphans and stop them, so it is refused (noevia-rs#859). The
/// lock is a file of its own because the record is replaced by a rename on every write.
pub fn lock_state(logdir: &Path) -> std::io::Result<std::fs::File> {
    let path = logdir.join(LOCK_FILE);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)?;
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(file),
        Err(e) if e == rustix::io::Errno::WOULDBLOCK => Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            format!(
                "another noevia-router is running with logdir {} (it holds {}); give each router its own --logdir",
                logdir.display(),
                path.display()
            ),
        )),
        Err(e) => Err(e.into()),
    }
}

fn state_path(logdir: &Path) -> PathBuf {
    logdir.join(STATE_FILE)
}

/// The backends recorded in `logdir` (empty when there is no readable record).
pub fn load(logdir: &Path) -> Vec<Owned> {
    std::fs::read(state_path(logdir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(logdir: &Path, owned: &[Owned]) -> std::io::Result<()> {
    let path = state_path(logdir);
    let tmp = logdir.join(format!("{STATE_FILE}.tmp"));
    std::fs::write(
        &tmp,
        serde_json::to_vec(owned).map_err(std::io::Error::other)?,
    )?;
    std::fs::rename(tmp, path)
}

/// Record a backend just started, so a router restarted after a SIGKILL can stop it.
pub fn record(logdir: &Path, entry: Owned) {
    let mut owned = load(logdir);
    owned.retain(|o| o.pgid != entry.pgid);
    owned.push(entry);
    if let Err(e) = save(logdir, &owned) {
        tracing::warn!("could not record backend in {STATE_FILE}: {e}");
    }
}

/// Drop the record of a group that is gone.
pub fn forget(logdir: &Path, pgid: i32) {
    let mut owned = load(logdir);
    let before = owned.len();
    owned.retain(|o| o.pgid != pgid);
    if owned.len() != before {
        if let Err(e) = save(logdir, &owned) {
            tracing::warn!("could not update {STATE_FILE}: {e}");
        }
    }
}

/// What a restarted router may do with a recorded backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Orphan {
    /// Its leader still runs, with the recorded start time: ours, safe to stop.
    Ours,
    /// Its leader is gone but processes remain in the group. They may be ours, or (rarely) a
    /// later group that reused the number: never killed, but kept as stuck while they run.
    Unverified(StuckGroup),
    /// Nothing of it runs any more (or it cannot be checked).
    Gone,
}

pub fn classify(entry: &Owned) -> Orphan {
    let Some(start) = entry.start else {
        return Orphan::Gone;
    };
    if !have_proc() {
        return Orphan::Gone;
    }
    if entry.boot.is_none() || entry.boot != boot_id() {
        // Recorded in another boot (or before boots were recorded): its pid and start time may
        // name an unrelated process of this boot.
        return Orphan::Gone;
    }
    if stat(entry.pgid) == Some((entry.pgid, start)) {
        return Orphan::Ours;
    }
    if stat(entry.pgid).is_some() {
        // The pid runs again under another start time: our group ended and the number was reused
        // (a group's number stays taken while any of its members runs).
        return Orphan::Gone;
    }
    let group = StuckGroup::snapshot(entry.pgid);
    if group.alive() {
        Orphan::Unverified(group)
    } else {
        Orphan::Gone
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use std::os::unix::process::CommandExt;

    #[test]
    fn stat_reads_own_group_and_start() {
        let me = i32::try_from(std::process::id()).unwrap();
        let (pg, start) = stat(me).unwrap();
        assert_eq!(pg, nix::unistd::getpgrp().as_raw());
        assert!(start > 0);
        assert_eq!(stat(me), Some((pg, start)), "start time is stable");
    }

    #[test]
    fn state_file_round_trip_and_classify() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = i32::try_from(child.id()).unwrap();
        let start = stat(pid).unwrap().1;
        let ours = Owned {
            model: "m".into(),
            pgid: pid,
            start: Some(start),
            boot: boot_id(),
        };
        record(dir.path(), ours.clone());
        assert_eq!(load(dir.path()), vec![ours.clone()]);
        assert_eq!(classify(&ours), Orphan::Ours);
        // The same pid with another start time is somebody else.
        let stranger = Owned {
            start: Some(start + 1),
            ..ours.clone()
        };
        assert_eq!(classify(&stranger), Orphan::Gone);
        let other_boot = Owned {
            boot: Some("another-boot".into()),
            ..ours.clone()
        };
        assert_eq!(classify(&other_boot), Orphan::Gone);
        assert!(StuckGroup::snapshot(pid).alive());
        assert!(!StuckGroup::with_members(
            pid,
            vec![Member {
                pid,
                start: start + 1
            }]
        )
        .alive());
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(classify(&ours), Orphan::Gone);
        assert!(!StuckGroup::snapshot(pid).alive());
        forget(dir.path(), pid);
        assert!(load(dir.path()).is_empty());
    }
}
