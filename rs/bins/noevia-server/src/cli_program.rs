//! The `program` of each row of `GET /api/cli-providers`: the version that runs here, and what `cli-fetch` found at its
//! maker (step 1 of the runner's updater, behind `NOEVIA_FEATURE_CLI_UPDATE_LOOK`).
//!
//! | Field | When |
//! |---|---|
//! | `version` | always: the installed one, or `null` |
//! | `lookedAt` | the last look that succeeded, ms. Never the sign-in's `checkedAt` |
//! | `state` | `current` or `cantLook`, administrators only |
//! | `since` | with `cantLook`: no look has succeeded since then |
//! | `next` | a newer version is out, administrators only |
//! | `signed` | with `next`: whether its maker's signature was checked |
//!
//! Nothing installs itself in this step. So a newer version has a `next` and no `state`: every state of the plan for
//! that case promises an installation. There is no date and no `canUpdate`. A field that is not true is left out.

use crate::App;
use cli_runner_proto::look::{LookFile, MakerLook, Version, MAX_BYTES};
use cli_runner_proto::Facts;
use serde_json::{json, Map, Value};
use std::io::Read as _;
use std::path::Path;

/// `cli-fetch` looks every hour. After this long without a good look the page says so.
const CANT_LOOK_AFTER_MS: i64 = 6 * 60 * 60 * 1000;
/// How far the two containers' clocks may be apart; a later time was not written by a look.
const CLOCK_MS: i64 = 5 * 60 * 1000;

/// What the file says, empty when it is missing or cannot be read.
pub struct Look(LookFile);

impl Look {
    /// `None` while the switch is off.
    pub async fn read(app: &App) -> Option<Look> {
        let path = app.config.cli_look.clone()?;
        let read = tokio::task::spawn_blocking(move || read(&path)).await;
        Some(Look(read.ok().flatten().unwrap_or_default()))
    }

    /// `f` is the installed program as the runner reports it now.
    pub fn program(&self, f: &Facts, admin: bool, now: i64) -> Value {
        let installed = f.version.as_deref().filter(|_| f.installed);
        let mut out = Map::new();
        out.insert("version".into(), json!(installed));
        if let Some(look) = self.0.clis.get(&f.cli) {
            self.found(look, installed, admin, now, &mut out);
        }
        Value::Object(out)
    }

    fn found(
        &self,
        look: &MakerLook,
        installed: Option<&str>,
        admin: bool,
        now: i64,
        out: &mut Map<String, Value>,
    ) {
        let real = |t: i64| t > 0 && t <= now + CLOCK_MS;
        let looked_at = look.looked_at.filter(|t| real(*t));
        if let Some(t) = looked_at {
            out.insert("lookedAt".into(), json!(t));
        }
        if !admin {
            return;
        }
        let newest = look.newest.as_deref().and_then(Version::parse);
        let newer = installed
            .and_then(Version::parse)
            .zip(newest)
            .map(|(here, there)| there > here);
        if let (Some(true), Some(v)) = (newer, newest) {
            out.insert("next".into(), json!(v.to_string()));
            out.insert("signed".into(), json!(look.signed));
        }
        let since = looked_at.unwrap_or(self.0.started_at);
        if real(since) && now - since > CANT_LOOK_AFTER_MS {
            out.insert("state".into(), json!("cantLook"));
            out.insert("since".into(), json!(since));
        } else if newer == Some(false) && looked_at.is_some() {
            out.insert("state".into(), json!("current"));
        }
    }
}

/// Only a plain file of a bounded size: the folder belongs to a container that is not trusted.
fn read(path: &Path) -> Option<LookFile> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(i32::try_from(flags.bits()).ok()?)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let mut text = Vec::new();
    file.take(MAX_BYTES).read_to_end(&mut text).ok()?;
    serde_json::from_slice(&text).ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use cli_runner_proto::Cli;

    const NOW: i64 = 1_800_000_000_000;
    const HOUR: i64 = 60 * 60 * 1000;

    fn facts(version: Option<&str>) -> Facts {
        serde_json::from_value(json!({"cli": "claude", "installed": version.is_some(), "version": version,
            "state": "signed_in", "plan": null, "email": null, "checkedAt": NOW - 7, "loginId": null}))
        .unwrap()
    }

    fn look(looked_at: Option<i64>, newest: Option<&str>) -> Look {
        let maker = MakerLook {
            looked_at,
            newest: newest.map(str::to_owned),
            signed: true,
            ..MakerLook::default()
        };
        Look(LookFile {
            started_at: NOW - 100 * HOUR,
            clis: [(Cli::Claude, maker)].into(),
        })
    }

    #[test]
    fn a_newer_version_is_named_and_nothing_is_promised() {
        let at = NOW - 2 * HOUR;
        let l = look(Some(at), Some("2.1.359"));
        assert_eq!(
            l.program(&facts(Some("2.1.358")), true, NOW),
            json!({"version": "2.1.358", "lookedAt": at, "next": "2.1.359", "signed": true})
        );
        // agy: Google signs nothing.
        let mut l = l;
        l.0.clis.values_mut().for_each(|m| m.signed = false);
        assert_eq!(
            l.program(&facts(Some("2.1.358")), true, NOW)["signed"],
            false
        );
        // Numbers, not text: 2.1.1000 is newer than 2.1.359.
        assert_eq!(
            l.program(&facts(Some("2.1.1000")), true, NOW),
            json!({"version": "2.1.1000", "lookedAt": at, "state": "current"})
        );
    }

    #[test]
    fn current_only_where_a_fresh_look_says_so() {
        let same = |l: Look, v| l.program(&facts(v), true, NOW);
        let at = NOW - HOUR;
        assert_eq!(
            same(look(Some(at), Some("2.1.358")), Some("2.1.358")),
            json!({"version": "2.1.358", "lookedAt": at, "state": "current"})
        );
        // Not known what runs here, or what the maker offers.
        for v in [None, Some("nightly")] {
            let p = same(look(Some(at), Some("2.1.358")), v);
            assert_eq!(p, json!({"version": v, "lookedAt": at}));
        }
        let p = same(look(Some(at), None), Some("2.1.358"));
        assert_eq!(p, json!({"version": "2.1.358", "lookedAt": at}));
    }

    #[test]
    fn a_look_that_is_too_old_is_said_and_since_when() {
        let old = NOW - 50 * HOUR;
        let program = |l: Look| l.program(&facts(Some("2.1.358")), true, NOW);
        assert_eq!(
            program(look(Some(old), Some("2.1.358"))),
            json!({"version": "2.1.358", "lookedAt": old, "state": "cantLook", "since": old})
        );
        // Never one that succeeded: since the worker started. A time from the future is no look either.
        for never in [None, Some(NOW + HOUR)] {
            assert_eq!(
                program(look(never, None)),
                json!({"version": "2.1.358", "state": "cantLook", "since": NOW - 100 * HOUR})
            );
        }
    }

    #[test]
    fn a_member_sees_the_version_and_the_look_only() {
        for (at, state) in [(NOW - HOUR, "2.1.359"), (NOW - 50 * HOUR, "2.1.358")] {
            assert_eq!(
                look(Some(at), Some(state)).program(&facts(Some("2.1.358")), false, NOW),
                json!({"version": "2.1.358", "lookedAt": at})
            );
        }
    }

    #[test]
    fn only_a_plain_file_of_a_sane_size_is_read() {
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        std::fs::write(at("good"), r#"{"startedAt":5}"#).unwrap();
        assert_eq!(read(&at("good")).unwrap().started_at, 5);
        std::os::unix::fs::symlink(at("good"), at("link")).unwrap();
        // Opening a pipe nobody writes to must not wait.
        rustix::fs::mkfifoat(rustix::fs::CWD, at("pipe"), rustix::fs::Mode::RUSR).unwrap();
        std::fs::write(at("junk"), "{").unwrap();
        let mut big = r#"{"startedAt":5}"#.to_owned();
        big.push_str(&" ".repeat(usize::try_from(MAX_BYTES).unwrap()));
        std::fs::write(at("big"), big).unwrap();
        for bad in ["link", "pipe", "junk", "big", "missing", "."] {
            assert!(read(&at(bad)).is_none(), "{bad}");
        }
    }
}
