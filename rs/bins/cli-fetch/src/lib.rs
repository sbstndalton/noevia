//! `cli-fetch`, step 1 of the runner's updater: it looks which versions of the official CLIs their makers offer, checks
//! the makers' signatures on that, and writes what it found to one file ([`cli_runner_proto::look`]). It downloads no
//! program, unpacks nothing and runs nothing. It has no homes, no sign-ins and no way to the runner; its only way out
//! is its own copy of the egress proxy (compose.cli-fetch.yaml, deploy/cli-fetch/README.md).

pub mod makers;
pub mod net;
mod pgp;
mod sigstore;

use cli_runner_proto::look::{LookFile, MakerLook, Seen, FILE, MAX_BYTES};
use cli_runner_proto::Cli;
use makers::Found;
use std::io::Write as _;
use std::path::Path;

/// Why something was not believed: a fixed code, never text from outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused(pub &'static str);

/// The programs that have a maker's address to look at.
pub const LOOKED_AT: [Cli; 3] = [Cli::Claude, Cli::Codex, Cli::Agy];

/// Versions remembered per program: more than a year of daily releases. The oldest go first; one that comes back after
/// that counts as new.
const REMEMBERED: usize = 500;

/// Notes the result of one look. A failed one changes nothing but its reason. A version that is known keeps its first
/// time, and is refused when its checksum is no longer the one from that time.
pub fn record(look: &mut MakerLook, got: Result<Found, Refused>, now: i64) {
    let got = got.and_then(|f| match look.seen.get(&f.version.to_string()) {
        Some(s) if s.digest != f.digest => Err(Refused("known_version_changed")),
        _ => Ok(f),
    });
    let found = match got {
        Ok(f) => f,
        Err(Refused(why)) => {
            look.failed = Some(why.to_owned());
            return;
        }
    };
    let version = found.version.to_string();
    look.seen.entry(version.clone()).or_insert(Seen {
        first_seen: now,
        digest: found.digest,
    });
    while look.seen.len() > REMEMBERED {
        let oldest = look.seen.iter().min_by_key(|(_, s)| s.first_seen);
        let Some(oldest) = oldest.map(|(v, _)| v.clone()) else {
            break;
        };
        look.seen.remove(&oldest);
    }
    look.looked_at = Some(now);
    look.newest = Some(version);
    look.signed = found.signed;
    look.failed = None;
}

/// The state in `dir`, new when there is none. One that is there and cannot be read is an error: starting over would
/// forget when each version was first seen.
pub fn load(dir: &Path, now: i64) -> Result<LookFile, String> {
    let path = dir.join(FILE);
    match std::fs::metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LookFile {
                started_at: now,
                ..LookFile::default()
            })
        }
        Ok(m) if m.len() > MAX_BYTES => return Err("the state file is too big".into()),
        _ => {}
    }
    let text = std::fs::read(&path).map_err(|e| format!("the state file: {}", e.kind()))?;
    serde_json::from_slice(&text).map_err(|_| "the state file cannot be read".into())
}

/// Replaces the state in one step: a reader sees the old file or the new one.
pub fn save(dir: &Path, state: &LookFile) -> std::io::Result<()> {
    let tmp = dir.join("look.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec(state)?)?;
    f.sync_all()?;
    std::fs::rename(&tmp, dir.join(FILE))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use cli_runner_proto::look::Version;

    fn found(version: &str, digest: &str) -> Result<Found, Refused> {
        Ok(Found {
            version: Version::parse(version).unwrap(),
            digest: digest.to_owned(),
            signed: true,
        })
    }

    #[test]
    fn a_failed_look_keeps_the_old_time() {
        let mut look = MakerLook::default();
        record(&mut look, Err(Refused("no_answer")), 5);
        assert_eq!((look.looked_at, look.newest.clone()), (None, None));
        record(&mut look, found("1.0.0", "a"), 10);
        let good = look.clone();
        record(&mut look, Err(Refused("no_answer")), 20);
        assert_eq!(look.failed.as_deref(), Some("no_answer"));
        look.failed = None;
        assert_eq!(look, good);
    }

    #[test]
    fn a_version_keeps_the_time_it_was_first_seen() {
        let mut look = MakerLook::default();
        record(&mut look, found("1.0.0", "a"), 10);
        record(&mut look, found("1.0.1", "b"), 20);
        // The maker takes 1.0.1 back, then offers it again.
        record(&mut look, found("1.0.0", "a"), 30);
        assert_eq!(look.newest.as_deref(), Some("1.0.0"));
        record(&mut look, found("1.0.1", "b"), 40);
        assert_eq!(look.seen["1.0.0"].first_seen, 10);
        assert_eq!(look.seen["1.0.1"].first_seen, 20);
        assert_eq!(look.looked_at, Some(40));
        // Still so after a restart.
        let t = tempfile::tempdir().unwrap();
        let mut state = load(t.path(), 1).unwrap();
        state.clis.insert(Cli::Agy, look);
        save(t.path(), &state).unwrap();
        assert_eq!(load(t.path(), 99).unwrap(), state);
    }

    #[test]
    fn a_known_version_with_another_checksum_is_refused() {
        let mut look = MakerLook::default();
        record(&mut look, found("1.0.0", "a"), 10);
        record(&mut look, found("1.0.0", "other"), 20);
        assert_eq!(look.looked_at, Some(10));
        assert_eq!(look.failed.as_deref(), Some("known_version_changed"));
        assert_eq!(look.seen["1.0.0"].digest, "a");
    }

    #[test]
    fn the_oldest_versions_are_forgotten_first() {
        let mut look = MakerLook::default();
        for i in 0..=REMEMBERED {
            record(
                &mut look,
                found(&format!("1.0.{i}"), "a"),
                i64::try_from(i).unwrap(),
            );
        }
        assert_eq!(look.seen.len(), REMEMBERED);
        assert!(!look.seen.contains_key("1.0.0") && look.seen.contains_key("1.0.1"));
    }

    #[test]
    fn a_state_that_cannot_be_read_is_not_started_over() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join(FILE), "{").unwrap();
        assert!(load(t.path(), 1).is_err());
    }
}
