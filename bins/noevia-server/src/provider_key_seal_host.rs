//! The front's host for the seal-on-load migration of a plaintext provider key (crates/
//! provider-key-seal; core workspace.cjs `sealLegacyProviders`), behind
//! `NOEVIA_RUST_PROVIDER_KEY_SEAL=1` (default off). Nothing calls it yet: the caller (the front's
//! provider reads, once core stops its own migration under a paired capability) is
//! council/p15/opus-1.md CONTINUE 2-3. While it is uncalled, core keeps sealing through the store.
//!
//! The front holds the file's own lock (server-projects `provider_rows::update_user`), so one
//! attempt is enough: no compare-and-swap, no conflict. The rows are sealed in place with
//! [`provider_key_seal::seal_rows`] under the current key (`enc:v1:`, never bound to an account,
//! as core's `secrets.encrypt(value)`); a file that is not rows is never rewritten (the writer's
//! `Corrupt`). Per account, a [`Gate`] keeps one migration at a time and stays quiet for 30 s after
//! a failure, as core does. No key, plaintext or ciphertext is logged: a failure is a fixed code.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use provider_key_seal::{seal_rows, Admit, Failure, Gate, Outcome, Plan, Sealer, Unparsed};
use server_auth::secrets::SecretKeys;
use server_projects::provider_rows;
use server_projects::store::StoreError;

/// The switch, read once.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("NOEVIA_RUST_PROVIDER_KEY_SEAL").as_deref() == Ok("1"))
}

/// core `secrets.encrypt(value)` over the front's keys.
pub struct FrontSealer<'a>(pub &'a SecretKeys);

impl Sealer for FrontSealer<'_> {
    fn seal(&self, plaintext: &[u8]) -> Result<String, Failure> {
        // provider_key_seal hands over Node's UTF-8 (lone surrogates already U+FFFD): always valid.
        let plain = std::str::from_utf8(plaintext).map_err(|_| Failure::Seal)?;
        self.0
            .seal(plain, None, &crate::provider_routes::nonce())
            .map_err(|_| Failure::Seal)
    }
}

/// One migration of `dir/providers.json` under its lock. Blocking (file lock and I/O): call it
/// from a blocking task.
pub fn seal_user_file(
    dir: &Path,
    keys: Option<&SecretKeys>,
    switch: server_store::RustProjects,
) -> Outcome {
    let Some(keys) = keys else {
        return Outcome::Nothing {
            plan: Plan::NoSealer,
            attempts: 1,
        };
    };
    let sealer = FrontSealer(keys);
    let result = provider_rows::update_user(dir, switch, |rows| match seal_rows(rows, &sealer) {
        Ok(n) => (Ok(n), n > 0),
        Err(f) => (Err(f), false),
    });
    match result {
        Ok(Ok(0)) => Outcome::Nothing {
            plan: Plan::NothingToSeal,
            attempts: 1,
        },
        Ok(Ok(sealed)) => Outcome::Sealed {
            sealed,
            attempts: 1,
        },
        Ok(Err(f)) => Outcome::Failed(f),
        // A file that is not rows: never overwritten, nothing to do (core: JSON.parse throws or
        // `providers` is not a list, and it returns).
        Err(StoreError::Corrupt) => Outcome::Nothing {
            plan: Plan::NotJson(Unparsed::Invalid),
            attempts: 1,
        },
        Err(_) => Outcome::Failed(Failure::StoreWrite),
    }
}

fn gates() -> &'static Mutex<HashMap<String, Gate>> {
    static GATES: OnceLock<Mutex<HashMap<String, Gate>>> = OnceLock::new();
    GATES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The migration for `user` at `now_ms`, through the account's gate: `None` when it did not run
/// (switch off, one already running, or the quiet window). Blocking, like [`seal_user_file`].
pub fn maybe_seal(
    data_dir: &Path,
    user: &str,
    keys: Option<&SecretKeys>,
    switch: server_store::RustProjects,
    now_ms: u64,
) -> Option<Outcome> {
    if !enabled() {
        return None;
    }
    run_gated(data_dir, user, keys, switch, now_ms)
}

/// [`maybe_seal`] without the switch (tests).
fn run_gated(
    data_dir: &Path,
    user: &str,
    keys: Option<&SecretKeys>,
    switch: server_store::RustProjects,
    now_ms: u64,
) -> Option<Outcome> {
    let dir = server_projects::store::user_dir(data_dir, user).ok()?;
    {
        let mut map = gates().lock().ok()?;
        if map.entry(user.to_owned()).or_default().begin(now_ms) != Admit::Run {
            return None;
        }
    }
    let outcome = seal_user_file(&dir, keys, switch);
    if let Ok(mut map) = gates().lock() {
        map.entry(user.to_owned())
            .or_default()
            .end(&outcome, now_ms);
    }
    if let Some(line) = outcome.warning() {
        eprintln!("{line}");
    }
    Some(outcome)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod tests {
    use super::*;
    use js_json::JValue;

    const USER: &str = "cccccccc-3333-4333-8333-333333333333";

    fn setup() -> (tempfile::TempDir, std::path::PathBuf, SecretKeys) {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("secrets.key"), [7u8; 32]).unwrap();
        let keys = server_auth::secrets::load_existing(root.path(), None).unwrap();
        let dir = root.path().join("users").join(USER);
        std::fs::create_dir_all(&dir).unwrap();
        (root, dir, keys)
    }

    fn rows(dir: &Path) -> Vec<JValue> {
        let text = std::fs::read_to_string(dir.join("providers.json")).unwrap();
        match js_json::wtf16::parse(&text).unwrap().get("providers") {
            JValue::Arr(rows) => rows.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_plaintext_key_is_sealed_under_the_current_key_and_others_are_kept() {
        let (_root, dir, keys) = setup();
        let sealed = keys.seal("synthetic-sealed", None, &[1u8; 12]).unwrap();
        std::fs::write(
            dir.join("providers.json"),
            format!(
                r#"{{"providers":[{{"id":"p","apiKey":"synthetic-plain-key"}},null,{{"id":"s","apiKey":"{sealed}"}},{{"id":"e","apiKey":""}}]}}"#
            ),
        )
        .unwrap();
        let out = seal_user_file(&dir, Some(&keys), server_store::RustProjects::owned());
        assert_eq!(
            out,
            Outcome::Sealed {
                sealed: 1,
                attempts: 1
            }
        );
        let after = rows(&dir);
        let key = after[0].get("apiKey").as_str().unwrap().to_owned();
        assert!(key.starts_with("enc:v1:"), "unbound, as secrets.encrypt");
        assert_eq!(&*keys.open(&key, None).unwrap().0, "synthetic-plain-key");
        assert_eq!(after[1], JValue::Null, "a damaged row is kept");
        assert_eq!(after[2].get("apiKey").as_str(), Some(sealed.as_str()));
        assert_eq!(after[3].get("apiKey").as_str(), Some(""));
        // Nothing left: no write.
        let again = seal_user_file(&dir, Some(&keys), server_store::RustProjects::owned());
        assert_eq!(
            again,
            Outcome::Nothing {
                plan: Plan::NothingToSeal,
                attempts: 1
            }
        );
    }

    #[test]
    fn no_keys_or_a_corrupt_file_writes_nothing() {
        let (_root, dir, keys) = setup();
        let text = r#"{"providers":[{"id":"p","apiKey":"synthetic-plain-key"}]}"#;
        std::fs::write(dir.join("providers.json"), text).unwrap();
        assert_eq!(
            seal_user_file(&dir, None, server_store::RustProjects::owned()),
            Outcome::Nothing {
                plan: Plan::NoSealer,
                attempts: 1
            }
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("providers.json")).unwrap(),
            text
        );
        std::fs::write(dir.join("providers.json"), "{oops").unwrap();
        assert_eq!(
            seal_user_file(&dir, Some(&keys), server_store::RustProjects::owned()),
            Outcome::Nothing {
                plan: Plan::NotJson(Unparsed::Invalid),
                attempts: 1
            }
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("providers.json")).unwrap(),
            "{oops"
        );
    }

    #[test]
    fn the_gate_runs_once_and_the_switch_is_off_by_default() {
        let (root, dir, keys) = setup();
        std::fs::write(
            dir.join("providers.json"),
            r#"{"providers":[{"id":"p","apiKey":"synthetic-plain-key"}]}"#,
        )
        .unwrap();
        if std::env::var("NOEVIA_RUST_PROVIDER_KEY_SEAL").is_err() {
            assert_eq!(
                maybe_seal(
                    root.path(),
                    USER,
                    Some(&keys),
                    server_store::RustProjects::owned(),
                    0
                ),
                None,
                "off by default"
            );
            assert!(rows(&dir)[0].get("apiKey").as_str() == Some("synthetic-plain-key"));
        }
        let out = run_gated(
            root.path(),
            USER,
            Some(&keys),
            server_store::RustProjects::owned(),
            1,
        );
        assert_eq!(
            out,
            Some(Outcome::Sealed {
                sealed: 1,
                attempts: 1
            })
        );
        assert_eq!(
            run_gated(
                root.path(),
                "not-a-user",
                Some(&keys),
                server_store::RustProjects::owned(),
                2
            ),
            None
        );
    }
}
