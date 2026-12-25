//! What `cli-fetch` found at the makers' own addresses: the file it writes and `noevia-server` reads. A version is in
//! here only after its maker's signature was good, except agy's, which Google does not sign (`signed: false`).
//! Nothing here says that a version is fetched, tested or installed.

use crate::Cli;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The file's name in the worker's state folder.
pub const FILE: &str = "look.json";
/// A reader takes no bigger file.
pub const MAX_BYTES: u64 = 1024 * 1024;

/// A released version, exactly `major.minor.patch`: no preview, no leading zero, no sign.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u32, u32, u32);

impl Version {
    pub fn parse(text: &str) -> Option<Version> {
        let mut parts = text.split('.').map(|p| {
            let plain = (1..=6).contains(&p.len())
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p.len() == 1 || !p.starts_with('0'));
            plain.then(|| p.parse().ok()).flatten()
        });
        let v = Version(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(v)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The whole file. Every time is in ms since 1970.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookFile {
    /// When the worker first ran with this folder.
    pub started_at: i64,
    #[serde(default)]
    pub clis: BTreeMap<Cli, MakerLook>,
}

/// One program's maker.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MakerLook {
    /// The last look that succeeded. A look that fails leaves it alone.
    pub looked_at: Option<i64>,
    /// What the maker offered at that look.
    pub newest: Option<String>,
    /// Whether the maker's signature on it was checked.
    #[serde(default)]
    pub signed: bool,
    /// Why the last look failed (a fixed code); `None` after one that succeeded.
    pub failed: Option<String>,
    /// Every version seen so far.
    #[serde(default)]
    pub seen: BTreeMap<String, Seen>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Seen {
    pub first_seen: i64,
    /// The program's checksum as the maker gave it at first sight (sha256, agy: sha512 of its archive).
    pub digest: String,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_three_plain_numbers() {
        let v = |t| Version::parse(t);
        assert_eq!(v("2.1.358").unwrap().to_string(), "2.1.358");
        assert!(v("2.1.1000") > v("2.1.358") && v("2.10.0") > v("2.9.9"));
        for bad in [
            "",
            "2.1",
            "2.1.3.4",
            "2.1.x",
            "v2.1.3",
            "2.1.3-beta",
            "02.1.3",
            "+2.1.3",
            "2..3",
            "2.1.3\n",
            "2.1.9999999",
        ] {
            assert_eq!(v(bad), None, "{bad:?}");
        }
    }
}
