//! noevia#2122: the model router's API key, sent on this process's calls to the llama.cpp backends
//! (the model list, the backend test, benchmarks).
//!
//! `ROUTER_API_KEY_FILE` (a file holding the key) or `ROUTER_API_KEY`; neither set (the default):
//! nothing is sent and every client is the one built before. Both set, a file that cannot be read, or
//! a value that is not a key refuses the start: a router with a key would otherwise answer 401 to
//! everything, and nothing would say why. No message and no `Debug` names the key or the file.
//!
//! The key goes only to the backends, whose names are checked against the configured and discovered
//! llama.cpp containers before any call; the keyed clients follow no redirect and use no proxy.
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
use std::io::Read;

pub const FILE_VAR: &str = "ROUTER_API_KEY_FILE";
pub const VALUE_VAR: &str = "ROUTER_API_KEY";
/// The largest key file read, and the longest key taken.
const CAP: usize = 4096;

const BOTH: &str = "set ROUTER_API_KEY_FILE or ROUTER_API_KEY, not both";
const UNREADABLE: &str = "ROUTER_API_KEY_FILE could not be read";
const NOT_A_KEY: &str =
    "the router API key must be one line of 1..4096 visible ASCII characters, no spaces";

/// The configured key, as the one header that carries it.
#[derive(Clone, Default)]
pub struct RouterKey(Option<HeaderValue>);

impl std::fmt::Debug for RouterKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self.0 {
            Some(_) => "RouterKey(set)",
            None => "RouterKey(unset)",
        })
    }
}

impl RouterKey {
    /// From the environment (`get`); an empty value counts as unset.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<RouterKey, &'static str> {
        let set = |k: &str| get(k).filter(|v| !v.is_empty());
        let raw = match (set(FILE_VAR), set(VALUE_VAR)) {
            (None, None) => return Ok(RouterKey(None)),
            (Some(_), Some(_)) => return Err(BOTH),
            (Some(path), None) => read(&path)?,
            (None, Some(value)) => value,
        };
        // A key file ends in a newline; nothing inside the key is dropped.
        let key = raw.trim_matches(|c: char| c.is_ascii_whitespace());
        if key.is_empty() || key.len() > CAP || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(NOT_A_KEY);
        }
        let mut value = HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| NOT_A_KEY)?;
        value.set_sensitive(true);
        Ok(RouterKey(Some(value)))
    }

    pub fn is_set(&self) -> bool {
        self.0.is_some()
    }

    /// `builder` with the key on every request, no proxy and no redirect. Unset: `builder` as given.
    pub fn apply(&self, builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
        let Some(value) = &self.0 else {
            return builder;
        };
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, value.clone());
        builder
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .default_headers(headers)
    }
}

fn read(path: &str) -> Result<String, &'static str> {
    let file = std::fs::File::open(path).map_err(|_| UNREADABLE)?;
    // A regular file only: never wait on a pipe or read a device.
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(UNREADABLE);
    }
    let mut text = String::new();
    file.take(CAP as u64 + 3)
        .read_to_string(&mut text)
        .map_err(|_| UNREADABLE)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn from(file: Option<&str>, value: Option<&str>) -> Result<bool, &'static str> {
        RouterKey::from_lookup(|k| match k {
            FILE_VAR => file.map(str::to_owned),
            VALUE_VAR => value.map(str::to_owned),
            _ => None,
        })
        .map(|k| k.is_set())
    }

    #[test]
    fn unset_by_default_and_read_from_a_file_or_the_environment() {
        assert_eq!(from(None, None), Ok(false));
        assert_eq!(from(Some(""), Some("")), Ok(false));
        assert_eq!(from(None, Some("qa-key")), Ok(true));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("key");
        std::fs::write(&file, "qa-key\n").unwrap();
        assert_eq!(from(file.to_str(), None), Ok(true));
    }

    #[test]
    fn a_bad_setting_refuses_without_echoing_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("qa-secret-path");
        assert_eq!(from(file.to_str(), None), Err(UNREADABLE));
        assert_eq!(from(dir.path().to_str(), None), Err(UNREADABLE));
        assert_eq!(from(file.to_str(), Some("qa-key")), Err(BOTH));
        for bad in ["", "\n", "two words", "one\ntwo", "qa\u{e9}"] {
            std::fs::write(&file, bad).unwrap();
            assert_eq!(from(file.to_str(), None), Err(NOT_A_KEY), "{bad:?}");
        }
        std::fs::write(&file, "k".repeat(CAP + 1)).unwrap();
        assert_eq!(from(file.to_str(), None), Err(NOT_A_KEY));
        for message in [BOTH, UNREADABLE, NOT_A_KEY] {
            assert!(!message.contains("qa-"));
        }
    }

    #[test]
    fn debug_never_prints_the_key() {
        let key =
            RouterKey::from_lookup(|k| (k == VALUE_VAR).then(|| "qa-secret-value".to_owned()))
                .unwrap();
        assert_eq!(format!("{key:?}"), "RouterKey(set)");
    }
}
