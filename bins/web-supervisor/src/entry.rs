//! The native supervisor as the image's entrypoint, behind `NOEVIA_NATIVE_SUPERVISOR` (off).
//!
//! The web image starts build/web-supervisor.sh. With the switch at `1` the script hands the whole
//! start to this binary (`exec`, before it runs any of its own checks: this binary makes every one of
//! them itself), and refuses when the image has no binary; unset, empty and `0` keep the script, as
//! today. Any other value stops the start before anything else, in both, so a typo never silently
//! picks one of the two.
//!
//! Here the switch is read before the prologue (the script reads it on its first line), and both
//! names are then scrubbed so neither child sees them. `1` is this binary's own start: it is the
//! native supervisor, so there is nothing to hand over and the binary path is not looked at.

use std::os::unix::ffi::OsStrExt;

use crate::env::Env;
use crate::pairing::Refusal;

/// The deployment switch the script reads on its first line.
pub const SWITCH: &str = "NOEVIA_NATIVE_SUPERVISOR";
/// The binary the script hands the start to (the image's path unless set: tests only).
pub const BIN: &str = "NOEVIA_WEB_SUPERVISOR_BIN";
/// Where the image installs this binary (build/web.Dockerfile's supervisor stage; /usr/local/bin
/// holds only the front, as the release's feature proof requires).
pub const DEFAULT_BIN: &str = "/opt/noevia/supervisor/noevia-web-supervisor";

/// The switch's value as the script's `case` reads it: unset, empty, `0` and `1` pass; anything
/// else, a value that is not UTF-8 included (the script compares the bytes), is refused and
/// quoted.
pub fn check(env: &Env) -> Result<(), Refusal> {
    match env.get_os(SWITCH).map(|v| v.as_bytes()) {
        None | Some(b"" | b"0" | b"1") => Ok(()),
        Some(other) => Err(Refusal(format!(
            "web-supervisor: {SWITCH} must be 1, 0 or unset, got '{}'",
            String::from_utf8_lossy(other)
        ))),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn the_script_hands_the_start_to_this_path_under_these_names() {
        let script = include_str!("../tests/parity/web-supervisor.sh");
        assert!(script.contains(&format!("native_sup=\"${{{BIN}:-{DEFAULT_BIN}}}\"\n")));
        assert!(script.contains(&format!("case \"${{{SWITCH}:-}}\" in\n")));
        // The hand-over is the script's first step: before its prologue's scrub.
        let hand = script.find("exec \"$native_sup\"").unwrap();
        assert!(hand < script.find("unset NOEVIA_RUST_AUTH_CONFIRMED").unwrap());
    }

    #[test]
    fn unset_empty_zero_and_one_pass() {
        assert!(check(&Env::default()).is_ok());
        for v in ["", "0", "1"] {
            assert!(check(&Env::from_pairs([(SWITCH, v)])).is_ok(), "{v:?}");
        }
    }

    #[test]
    fn anything_else_is_refused_with_the_scripts_words() {
        for v in ["yes", "true", " 1", "1 ", "01", "2", "on"] {
            let msg = check(&Env::from_pairs([(SWITCH, v)])).err().unwrap().0;
            assert_eq!(
                msg,
                format!("web-supervisor: {SWITCH} must be 1, 0 or unset, got '{v}'")
            );
        }
        // The script's case compares bytes: a value that is not UTF-8 is not 1 either.
        let bad = Env::from_pairs([(OsString::from(SWITCH), OsString::from_vec(vec![b'1', 0xff]))]);
        assert!(check(&bad)
            .err()
            .unwrap()
            .0
            .contains("must be 1, 0 or unset"));
    }

    #[test]
    fn the_switch_is_checked_before_the_prologue_and_reaches_no_child() {
        // A bad value refuses before the retired-switch warnings, as the script's first line does.
        let mut env = Env::from_pairs([(SWITCH, "yes"), ("NOEVIA_RUST_AUTH", "1")]);
        let mut warnings = Vec::new();
        let refused = crate::prepare(&mut env, std::path::Path::new("/"), &mut |w| {
            warnings.push(w)
        });
        assert!(refused.err().unwrap().0.contains("must be 1, 0 or unset"));
        assert!(warnings.is_empty(), "{warnings:?}");
        // Accepted values are scrubbed with the binary path, so neither child is told.
        for v in ["", "0", "1"] {
            let mut env = Env::from_pairs([(SWITCH, v), (BIN, "/x")]);
            env.scrub();
            assert!(!env.is_set(SWITCH) && !env.is_set(BIN), "{v:?}");
        }
    }

    #[test]
    fn one_is_this_binarys_own_start_and_never_looks_for_the_binary() {
        // =1 with a missing binary path goes on to the front (missing here), not to a refusal about
        // the supervisor binary: the script's refusal is for an image without this binary.
        let mut env = Env::from_pairs([
            (SWITCH, "1"),
            (BIN, "/nonexistent/noevia-web-supervisor"),
            ("NOEVIA_SERVER_BIN", "/nonexistent/front"),
        ]);
        let msg = crate::prepare(&mut env, std::path::Path::new("/"), &mut |_| {})
            .err()
            .unwrap()
            .0;
        assert!(msg.contains("has no noevia-server"), "{msg}");
    }
}
