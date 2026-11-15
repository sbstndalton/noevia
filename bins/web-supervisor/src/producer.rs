//! The front as its own feature producer (noevia-server feature_producer.rs,
//! `NOEVIA_RUST_FEATURE_PRODUCER`), paired with who else produces.
//!
//! The front's feature runtime holds one current session. Core registers its own at boot
//! (feature-runtime.cjs `readyFeatures()`), so a front that produces too beside Core would leave one
//! of them refused: Core's start fails and the pair stops. The switch therefore never reaches a
//! start that runs Node:
//! - the pair (the script's start): unset, empty and `0` leave Core the producer, as today; `1` is
//!   refused before anything runs (build/web-supervisor.sh refuses it the same way, at the same
//!   point); any other value is refused as the front refuses it;
//! - the front alone (front_only.rs): nothing else would produce the facts, so every feature would
//!   stay unavailable. The supervisor turns the switch on itself, as it always runs the front's
//!   preparation there, and needs a front that lists [`CAPABILITY`] (an older one ignores the
//!   switch). An explicit `0` is refused there: it can only mean a front without features.

use crate::env::Env;
use crate::pairing::{Features, Refusal};

/// The front's switch (feature_producer.rs `SWITCH`).
pub const SWITCH: &str = "NOEVIA_RUST_FEATURE_PRODUCER";
/// The `--features` line of a front that can produce its own facts (feature_producer.rs
/// `CAPABILITY`).
pub const CAPABILITY: &str = "rust-feature-producer";

/// The switch as the front parses it (feature_producer.rs `Switch::parse`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Unset or empty.
    Unset,
    /// `0`.
    Off,
    /// `1`.
    On,
}

/// `${NOEVIA_RUST_FEATURE_PRODUCER:-0}`, any other value refused as the front refuses it.
pub fn choice(env: &Env) -> Result<Choice, Refusal> {
    match env.get(SWITCH) {
        "" => Ok(Choice::Unset),
        "0" => Ok(Choice::Off),
        "1" => Ok(Choice::On),
        other => Err(Refusal(format!(
            "web-supervisor: {SWITCH} must be 1, 0 or unset, got '{other}'"
        ))),
    }
}

/// The check every start makes right after the front selection: a bad value always refuses, and
/// `1` refuses unless the front starts alone.
pub fn check(env: &Env, front_only: bool) -> Result<Choice, Refusal> {
    let choice = choice(env)?;
    if choice == Choice::On && !front_only {
        return Err(Refusal(format!(
            "web-supervisor: {SWITCH}=1 makes the front the feature producer, but Core beside it produces too; it needs the front alone (NOEVIA_SUPERVISOR_FRONT_ONLY=1 of the native supervisor); unset it"
        )));
    }
    Ok(choice)
}

/// The front alone: the value the front is told (always `1`), or the refusal.
pub fn solo(env: &Env, features: &Features) -> Result<(String, String), Refusal> {
    if choice(env)? == Choice::Off {
        return Err(Refusal(format!(
            "web-supervisor: {SWITCH}=0 with NOEVIA_SUPERVISOR_FRONT_ONLY=1 leaves no feature producer (every feature would stay unavailable); unset {SWITCH}"
        )));
    }
    if !features.has(CAPABILITY) {
        return Err(Refusal(format!(
            "web-supervisor: NOEVIA_SUPERVISOR_FRONT_ONLY=1 but this noevia-server does not advertise {CAPABILITY} (without Core nothing else produces the feature facts); unset NOEVIA_SUPERVISOR_FRONT_ONLY or update the image"
        )));
    }
    Ok((SWITCH.to_owned(), "1".to_owned()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn env(value: Option<&str>) -> Env {
        match value {
            Some(v) => Env::from_pairs([(SWITCH, v)]),
            None => Env::default(),
        }
    }

    fn refusal<T: std::fmt::Debug>(r: Result<T, Refusal>) -> String {
        r.err().map(|r| r.0).unwrap_or_default()
    }

    #[test]
    fn the_value_is_read_as_the_front_reads_it() {
        assert_eq!(choice(&env(None)).ok(), Some(Choice::Unset));
        assert_eq!(choice(&env(Some(""))).ok(), Some(Choice::Unset));
        assert_eq!(choice(&env(Some("0"))).ok(), Some(Choice::Off));
        assert_eq!(choice(&env(Some("1"))).ok(), Some(Choice::On));
        for bad in [" 1", "1 ", "01", "true", "yes", "on", "2", "-1", "00"] {
            let msg = refusal(choice(&env(Some(bad))));
            assert_eq!(
                msg,
                format!("web-supervisor: {SWITCH} must be 1, 0 or unset, got '{bad}'"),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn beside_core_only_the_values_that_leave_core_the_producer_start() {
        for off in [None, Some(""), Some("0")] {
            assert!(check(&env(off), false).is_ok(), "{off:?}");
        }
        let msg = refusal(check(&env(Some("1")), false));
        assert!(msg.contains(&format!("{SWITCH}=1 makes the front the feature producer")));
        assert!(msg.contains("NOEVIA_SUPERVISOR_FRONT_ONLY=1"), "{msg}");
        // A bad value is refused with the same message in both modes.
        for front_only in [false, true] {
            let msg = refusal(check(&env(Some("yes")), front_only));
            assert!(msg.contains("must be 1, 0 or unset"), "{msg}");
        }
    }

    #[test]
    fn the_front_alone_is_always_told_to_produce() {
        let features = Features::parse("front-only-v1\nboot-ensure-v1\nrust-feature-producer\n");
        for value in [None, Some(""), Some("1")] {
            assert!(check(&env(value), true).is_ok(), "{value:?}");
            assert_eq!(
                solo(&env(value), &features).ok(),
                Some((SWITCH.to_owned(), "1".to_owned())),
                "{value:?}"
            );
        }
    }

    #[test]
    fn the_front_alone_refuses_an_explicit_off_and_a_front_that_cannot_produce() {
        let features = Features::parse("front-only-v1\nboot-ensure-v1\nrust-feature-producer\n");
        let msg = refusal(solo(&env(Some("0")), &features));
        assert!(msg.contains("leaves no feature producer"), "{msg}");
        for lines in [
            "front-only-v1\nboot-ensure-v1\n",
            // grep -qx: a line that only contains the name does not count.
            "front-only-v1\nboot-ensure-v1\nrust-feature-producer-v2\n",
            " rust-feature-producer\n",
        ] {
            let msg = refusal(solo(&env(None), &Features::parse(lines)));
            assert!(
                msg.contains(&format!("does not advertise {CAPABILITY}")),
                "{lines:?}: {msg}"
            );
        }
        assert!(refusal(solo(&env(Some("x")), &features)).contains("must be 1, 0 or unset"));
    }
}
