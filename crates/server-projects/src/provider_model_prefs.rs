//! Per-model choices on provider rows (plan 2026-12-02 §7.5, noevia-rs#958 review round 2): which
//! models of a provider are hidden or marked favourite. They are kept apart from the provider rows,
//! because those rows hold the sealed API keys: a hide or favourite click must never rewrite a key
//! file.
//!
//! - `users/<id>/provider-model-prefs.json`: the account's choices on its own private rows.
//! - `shared-provider-model-prefs.json` (beside `shared-providers.json`): the administrators'
//!   choices on the shared rows and on the deployment's default (engine) row, under its id.
//!
//! Both are `{ "providers": { <provider id>: { <model id>: { "hidden"?: true, "favourite"?: true } } } }`.
//! Every change is one read-modify-write under the file's own lock with an atomic write, as for
//! the provider rows. A file that exists but cannot be read as this shape is read as no choices
//! and never overwritten.

use crate::lock;
use crate::store::{self, StoreError};
use js_json::JValue;
use std::path::Path;

/// The account's file, in its user directory.
pub const FILE: &str = "provider-model-prefs.json";

/// The choices map: provider id → (model id → `{hidden?, favourite?}`), in file order.
pub type Prefs = Vec<(String, JValue)>;

fn prefs_of(doc: &JValue) -> Option<Prefs> {
    match doc.get("providers") {
        JValue::Obj(items) => Some(items.clone()),
        _ => None,
    }
}

/// The bytes written: `JSON.stringify({ providers }, null, 2)`.
pub fn serialise(prefs: Prefs) -> String {
    js_json::wtf16::stringify_pretty(&JValue::obj([("providers", JValue::Obj(prefs))]))
        .unwrap_or_default()
}

/// The choices as a reader sees them now: missing, unparseable or the wrong shape is none.
pub fn read_file(file: &Path) -> Prefs {
    match store::read_json(file) {
        Ok(Some(doc)) => prefs_of(&doc).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The account's choices.
pub fn read_user(dir: &Path) -> Prefs {
    read_file(&dir.join(FILE))
}

/// The shared choices.
pub fn read_shared(data_dir: &Path) -> Prefs {
    read_file(&data_dir.join(server_store::ROOT_MODEL_PREFS_FILE))
}

/// One provider's model map, or `Undefined` when it has none.
pub fn for_provider<'a>(prefs: &'a Prefs, provider: &str) -> &'a JValue {
    prefs
        .iter()
        .find(|(k, _)| k == provider)
        .map_or(&JValue::Undefined, |(_, v)| v)
}

/// A write refuses a file that exists but is not this shape: its content is never replaced.
fn prefs_for_write(file: &Path) -> Result<Prefs, StoreError> {
    match std::fs::metadata(file) {
        Ok(_) => match store::read_json(file)? {
            Some(doc) => prefs_of(&doc).ok_or(StoreError::Corrupt),
            None => Err(StoreError::Corrupt),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(StoreError::Io(e)),
    }
}

/// One read-modify-write of `dir/provider-model-prefs.json` under its lock: `change` gets the map as
/// it is on disk now and returns its result and whether it changed it; only then is the file
/// written. The user's directory must exist ([`StoreError::Gone`]: the account was removed).
pub fn update_user<T>(
    dir: &Path,
    switch: server_store::RustProjects,
    change: impl FnOnce(&mut Prefs) -> (T, bool),
) -> Result<T, StoreError> {
    store::existing(dir)?;
    let file = dir.join(FILE);
    let _held = lock::acquire(&file).map_err(|e| store::gone_if_missing(StoreError::from(e)))?;
    let mut prefs = prefs_for_write(&file)?;
    let (out, changed) = change(&mut prefs);
    if changed {
        server_store::json::write_shared_projects(dir, FILE, &serialise(prefs), switch)
            .map_err(|e| store::gone_if_missing(StoreError::Write(e)))?;
    }
    Ok(out)
}

/// [`update_user`] for `shared-provider-model-prefs.json` in the data directory.
pub fn update_shared<T>(
    data_dir: &Path,
    switch: server_store::RustProjects,
    change: impl FnOnce(&mut Prefs) -> (T, bool),
) -> Result<T, StoreError> {
    let file = data_dir.join(server_store::ROOT_MODEL_PREFS_FILE);
    let _held = lock::acquire(&file).map_err(StoreError::from)?;
    let mut prefs = prefs_for_write(&file)?;
    let (out, changed) = change(&mut prefs);
    if changed {
        server_store::json::write_root_shared_model_prefs(data_dir, &serialise(prefs), switch)
            .map_err(StoreError::Write)?;
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const USER: &str = "11111111-2222-4333-8444-555555555555";

    fn on() -> server_store::RustProjects {
        server_store::RustProjects::owned()
    }

    fn entry() -> JValue {
        JValue::obj([("hidden", JValue::Bool(true))])
    }

    #[test]
    fn the_user_file_is_its_own_file_beside_the_provider_rows() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("users").join(USER);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("providers.json"), r#"{"providers":[]}"#).unwrap();
        update_user(&dir, on(), |p| {
            p.push(("p1".into(), JValue::obj([("m", entry())])));
            ((), true)
        })
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("providers.json")).unwrap(),
            r#"{"providers":[]}"#,
            "the key file is untouched"
        );
        let read = read_user(&dir);
        assert_eq!(
            for_provider(&read, "p1").get("m").get("hidden"),
            &JValue::Bool(true)
        );
        assert_eq!(for_provider(&read, "p2"), &JValue::Undefined);
        assert!(dir.join("provider-model-prefs.json.lock").exists());
    }

    #[test]
    fn the_shared_file_sits_beside_the_shared_rows_and_a_damaged_file_is_kept() {
        let root = tempfile::tempdir().unwrap();
        update_shared(root.path(), on(), |p| {
            p.push(("default".into(), JValue::obj([("m", entry())])));
            ((), true)
        })
        .unwrap();
        assert!(!root.path().join("shared-providers.json").exists());
        let read = read_shared(root.path());
        assert_eq!(
            for_provider(&read, "default").get("m").get("hidden"),
            &JValue::Bool(true)
        );
        let file = root.path().join("shared-provider-model-prefs.json");
        std::fs::write(&file, "[1]").unwrap();
        assert!(read_shared(root.path()).is_empty());
        assert!(matches!(
            update_shared(root.path(), on(), |_| ((), true)),
            Err(StoreError::Corrupt)
        ));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[1]");
    }

    #[test]
    fn a_removed_account_is_gone_and_nothing_is_created() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("users").join(USER);
        assert!(matches!(
            update_user(&dir, on(), |_| ((), true)),
            Err(StoreError::Gone)
        ));
        assert!(!dir.exists());
    }
}
