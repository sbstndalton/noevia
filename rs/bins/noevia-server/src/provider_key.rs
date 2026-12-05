//! The one place the front opens or re-seals a provider API key (sbstndalton/noevia#2996, stage A).
//!
//! A provider key is stored in `users/<id>/providers.json` or `shared-providers.json` as plaintext
//! (legacy), `enc:v1` (no associated data) or, once writers bind them, `enc:v2` sealed to the row's
//! place: `bind1|provider-api-key|account:<id>|row:<rowId>` for an account's file,
//! `bind1|provider-api-key|shared|row:<rowId>` for the shared file ([`secret_envelope::Binding`]).
//! A bound key copied to another account, another row or the other file does not open.
//!
//! Every reader goes through [`open_row_key`] / [`open_stored`] with the file the row was read from
//! and the row's id **as stored** (before the view's `lemonade` -> default rename), and every
//! re-seal of an existing key goes through [`seal_like`], which keeps the form the row already had
//! (bound stays bound with its own context; `enc:v1` and plaintext become `enc:v1`). In this stage
//! no writer seals a new key bound; `enc:v1` reading stays for good (unbindable ids, old backups).
//!
//! [`chat_row_key`] is the chat turn's read of a provider row's key, for the native executor's
//! provider host (`chat_upstream::host::Rows::key`): the merged view's row as the signed-in user,
//! opened here, so a chat turn never opens a provider key any other way. It is also the read of
//! the default row's key (the deployment's own, from the environment: noevia#2996 R2), so every
//! key a native chat turn sends comes from this one function.

use crate::provider_test_routes::{find_row, or_empty};
use js_json::JValue;
use secret_envelope::{Binding, KeyUsed, Owner};
use server_auth::secrets::SecretKeys;
use std::path::Path;
use zeroize::Zeroizing;

/// The file a provider row was read from (and is written back to).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFile<'a> {
    /// `users/<account>/providers.json`: the account that owns the file.
    User(&'a str),
    /// `shared-providers.json`.
    Shared,
}

/// What a stored value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// Not an envelope (a legacy plaintext key).
    Plain,
    /// `enc:v1`: no associated data.
    Unbound,
    /// `enc:v2`: bound (to this row's place, if it opens).
    Bound,
}

/// The form of a stored value (secret-envelope `version_of`).
pub fn form_of(stored: &str) -> Form {
    let units: Vec<u16> = stored.encode_utf16().take(7).collect();
    match secret_envelope::version_of(&units) {
        2 => Form::Bound,
        1 => Form::Unbound,
        _ => Form::Plain,
    }
}

/// The binding of the row with stored id `row_id` in `file`; `None` when the row is unbindable
/// (an id that is missing, not a string or outside `^[A-Za-z0-9._:-]{1,128}$`, or an account id
/// that is not one): such a row stays `enc:v1`, and a bound value on it never opens.
pub fn binding(file: KeyFile<'_>, row_id: &JValue) -> Option<Binding> {
    let id = row_id.as_str()?;
    let owner = match file {
        KeyFile::User(account) => Owner::Account(account),
        KeyFile::Shared => Owner::Shared,
    };
    Binding::provider_key(owner, id).ok()
}

/// Opens `stored` (`String(apiKey || '')` of the row whose stored id is `row_id`, read from
/// `file`): the plaintext (the value itself when it is not an envelope), which key opened it, and
/// its form. `None` when no key opens it: wrong key, or a bound value whose context is not this
/// row's (copied from another account, row or file).
pub fn open_stored(
    keys: &SecretKeys,
    file: KeyFile<'_>,
    row_id: &JValue,
    stored: &str,
) -> Option<(Zeroizing<String>, KeyUsed, Form)> {
    let form = form_of(stored);
    let bound = match form {
        Form::Bound => binding(file, row_id),
        _ => None,
    };
    keys.open_bound(stored, bound.as_ref())
        .ok()
        .map(|(plain, used)| (plain, used, form))
}

/// [`open_stored`] of a row's own `apiKey` and `id`.
pub fn open_row_key(
    keys: &SecretKeys,
    file: KeyFile<'_>,
    row: &JValue,
) -> Option<(Zeroizing<String>, KeyUsed, Form)> {
    open_stored(keys, file, row.get("id"), &or_empty(row.get("apiKey")))
}

/// Re-seals an opened key under the current key in the form it was stored in: [`Form::Bound`] with
/// the row's own binding, anything else `enc:v1`. '' for an empty key; `None` when it cannot be
/// sealed (a bound form on an unbindable row is never downgraded to `enc:v1`).
pub fn seal_like(
    keys: &SecretKeys,
    file: KeyFile<'_>,
    row_id: &JValue,
    form: Form,
    plain: &str,
    nonce: &[u8; secret_envelope::NONCE_BYTES],
) -> Option<String> {
    match form {
        Form::Bound => {
            let bound = binding(file, row_id)?;
            keys.seal_bound(plain, &bound, nonce).ok()
        }
        Form::Unbound | Form::Plain => keys.seal(plain, None, nonce).ok(),
    }
}

/// The chat turn's read of a provider row's key (`chat_upstream::host::Rows::key`, read per
/// request so a rotated key is picked up): the row `provider_id` of `user`'s merged view (the shared
/// file first, then the account's own; exact id, never the default fallback), its key opened with
/// the binding of the file it was read from. `None` without credential keys, for a missing row, and
/// for an empty or unreadable key (no bearer is sent, as core `openProviderKey` answers '').
///
/// The default row's key is the deployment's (noevia#2996 R2): core's workspace drops any stored row
/// with the default id and puts `{ ...defaultProvider }` in its place, whose `apiKey` is
/// `INFERENCE_API_KEY` (else `LEMONADE_API_KEY`) and never a sealed value. `None` when it is unset or
/// `local` (core providers.cjs `providerHeaders` sends no bearer then).
pub fn chat_row_key(
    data_dir: &Path,
    keys: Option<&SecretKeys>,
    user: &str,
    provider_id: &str,
    ai_providers: bool,
) -> Option<Zeroizing<String>> {
    chat_row_key_in(data_dir, keys, user, provider_id, ai_providers, |k| {
        std::env::var(k).ok()
    })
}

/// [`chat_row_key`] over any environment lookup (the deployment's id and key).
pub fn chat_row_key_in(
    data_dir: &Path,
    keys: Option<&SecretKeys>,
    user: &str,
    provider_id: &str,
    ai_providers: bool,
    env: impl Fn(&str) -> Option<String>,
) -> Option<Zeroizing<String>> {
    let deployment = crate::provider_deployment::deployment_from(env);
    if provider_id == deployment.id {
        return Some(deployment.key).filter(|k| !k.is_empty() && k.as_str() != "local");
    }
    let keys = keys?;
    let row = find_row(data_dir, user, provider_id, Some(keys))?;
    if !server_reasoning_settings::read::is_provider_enabled(&row.raw, ai_providers) {
        return None;
    }
    Some(row.key).filter(|k| !k.is_empty())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::provider_test_routes::default_provider_id;

    const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

    fn keys() -> SecretKeys {
        SecretKeys::from_existing_bytes(
            Zeroizing::new(vec![3; 32]),
            Some(Zeroizing::new(vec![4; 32])),
        )
        .unwrap()
    }

    fn id(s: &str) -> JValue {
        JValue::Str(s.into())
    }

    fn bound(k: &SecretKeys, file: KeyFile<'_>, row: &str, plain: &str) -> String {
        k.seal_bound(plain, &binding(file, &id(row)).unwrap(), &[1; 12])
            .unwrap()
    }

    fn write(path: &Path, rows: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!(r#"{{"providers":{rows}}}"#)).unwrap();
    }

    #[test]
    fn every_form_opens_and_a_copied_bound_key_does_not() {
        let k = keys();
        let mine = bound(&k, KeyFile::User(A), "prov-1", "sk-qa-a");
        let got = open_stored(&k, KeyFile::User(A), &id("prov-1"), &mine).unwrap();
        assert_eq!(
            (got.0.as_str(), got.1, got.2),
            ("sk-qa-a", KeyUsed::Current, Form::Bound)
        );
        // The account id's case does not matter (the context lower-cases it).
        let upper = A.to_ascii_uppercase();
        assert!(open_stored(&k, KeyFile::User(&upper), &id("prov-1"), &mine).is_some());
        for (file, row) in [
            (KeyFile::User(B), "prov-1"),
            (KeyFile::User(A), "prov-2"),
            (KeyFile::Shared, "prov-1"),
        ] {
            assert!(
                open_stored(&k, file, &id(row), &mine).is_none(),
                "{file:?} {row}"
            );
        }
        // An unbindable id never opens a bound value, and still opens enc:v1 / plaintext.
        for odd in [JValue::Null, JValue::Num(1.0), id("a|b"), id("")] {
            assert!(open_stored(&k, KeyFile::User(A), &odd, &mine).is_none());
        }
        let v1 = k.seal("sk-qa-v1", None, &[2; 12]).unwrap();
        let got = open_stored(&k, KeyFile::Shared, &id("a|b"), &v1).unwrap();
        assert_eq!((got.0.as_str(), got.2), ("sk-qa-v1", Form::Unbound));
        let got = open_stored(&k, KeyFile::Shared, &id("x"), "sk-plain").unwrap();
        assert_eq!(
            (got.0.as_str(), got.1, got.2),
            ("sk-plain", KeyUsed::None, Form::Plain)
        );
    }

    #[test]
    fn seal_like_keeps_the_form() {
        let k = keys();
        let row = id("prov-1");
        let again = seal_like(&k, KeyFile::Shared, &row, Form::Bound, "sk-qa", &[3; 12]).unwrap();
        assert_eq!(form_of(&again), Form::Bound);
        assert_eq!(
            open_stored(&k, KeyFile::Shared, &row, &again)
                .unwrap()
                .0
                .as_str(),
            "sk-qa"
        );
        assert!(open_stored(&k, KeyFile::User(A), &row, &again).is_none());
        for form in [Form::Unbound, Form::Plain] {
            let v1 = seal_like(&k, KeyFile::User(A), &row, form, "sk-qa", &[4; 12]).unwrap();
            assert_eq!(form_of(&v1), Form::Unbound);
        }
        // A bound form on an unbindable row cannot be re-sealed bound: refused, never downgraded.
        assert!(seal_like(&k, KeyFile::Shared, &id("a|b"), Form::Bound, "sk", &[5; 12]).is_none());
    }

    #[test]
    fn the_chat_key_read_opens_bound_private_and_shared_rows_by_their_file() {
        let dir = tempfile::tempdir().unwrap();
        let k = keys();
        let private = bound(&k, KeyFile::User(A), "prov-a", "sk-qa-private");
        let shared = bound(&k, KeyFile::Shared, "prov-s", "sk-qa-shared");
        write(
            &dir.path().join("shared-providers.json"),
            &format!(
                r#"[{{"id":"prov-s","label":"S","baseUrl":"https://s.test","apiKey":"{shared}"}},
                    {{"id":"prov-copy","label":"C","baseUrl":"https://s.test","apiKey":"{private}"}}]"#
            ),
        );
        write(
            &dir.path().join("users").join(A).join("providers.json"),
            &format!(
                r#"[{{"id":"prov-a","label":"A","baseUrl":"https://a.test","apiKey":"{private}"}},
                    {{"id":"prov-moved","label":"M","baseUrl":"https://a.test","apiKey":"{private}"}},
                    {{"id":"prov-from-shared","label":"F","baseUrl":"https://a.test","apiKey":"{shared}"}}]"#
            ),
        );
        write(
            &dir.path().join("users").join(B).join("providers.json"),
            &format!(
                r#"[{{"id":"prov-a","label":"B","baseUrl":"https://a.test","apiKey":"{private}"}}]"#
            ),
        );
        let read = |user: &str, row: &str| {
            chat_row_key(dir.path(), Some(&k), user, row, true).map(|s| s.as_str().to_owned())
        };
        assert_eq!(read(A, "prov-a").as_deref(), Some("sk-qa-private"));
        assert_eq!(read(A, "prov-s").as_deref(), Some("sk-qa-shared"));
        assert_eq!(read(B, "prov-s").as_deref(), Some("sk-qa-shared"));
        // Copies: another account's file, another row id, the other file. None opens.
        for (user, row) in [
            (B, "prov-a"),
            (A, "prov-moved"),
            (A, "prov-from-shared"),
            (A, "prov-copy"),
        ] {
            assert_eq!(read(user, row), None, "{user} {row}");
        }
        assert_eq!(read(A, "missing"), None);
        assert_eq!(read(A, &default_provider_id()), None);
        // R2: the default row's key is the deployment's, whatever a stored row of that id holds.
        write(
            &dir.path().join("users").join(A).join("providers.json"),
            &format!(
                r#"[{{"id":"dflt","label":"D","baseUrl":"https://a.test","apiKey":"{private}"}}]"#
            ),
        );
        let env = |key: Option<&'static str>| {
            move |k: &str| match k {
                "DEFAULT_PROVIDER_ID" => Some("dflt".to_owned()),
                "INFERENCE_API_KEY" => key.map(str::to_owned),
                _ => None,
            }
        };
        let dflt = |key: Option<&'static str>, keys: Option<&SecretKeys>| {
            chat_row_key_in(dir.path(), keys, A, "dflt", true, env(key))
                .map(|s| s.as_str().to_owned())
        };
        assert_eq!(
            dflt(Some("sk-qa-deploy"), Some(&k)).as_deref(),
            Some("sk-qa-deploy")
        );
        assert_eq!(
            dflt(Some("sk-qa-deploy"), None).as_deref(),
            Some("sk-qa-deploy")
        );
        for none in [None, Some(""), Some("local")] {
            assert_eq!(dflt(none, Some(&k)), None, "{none:?}");
        }
        // A row id that is not the deployment's still reads its own row, never the deployment's key.
        assert_eq!(
            chat_row_key_in(
                dir.path(),
                Some(&k),
                B,
                "prov-s",
                true,
                env(Some("sk-qa-deploy"))
            )
            .map(|s| s.as_str().to_owned())
            .as_deref(),
            Some("sk-qa-shared")
        );
        assert_eq!(
            chat_row_key(dir.path(), None, A, "prov-a", true).map(|_| ()),
            None
        );
    }
}
