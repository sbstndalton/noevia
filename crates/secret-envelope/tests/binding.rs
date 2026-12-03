//! Provider-key bindings (sbstndalton/noevia#2996): the exact `bind1|` context strings, the
//! sealed samples Node made with them (`fixtures/provider-key-binding.v1.json`, synthetic key and
//! plaintexts), the forge guard, and that a bound value opens under its own context only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use proptest::prelude::*;
use secret_envelope::{
    open, open_bound, seal, seal_bound, Binding, Error, KeyUsed, Owner, BIND_PREFIX,
};
use serde_json::Value;

const KEY: [u8; 32] = [3; 32];
const OTHER: [u8; 32] = [4; 32];
const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn fixture() -> Value {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/provider-key-binding.v1.json"
    ))
    .expect("fixture file");
    serde_json::from_str(&text).expect("fixture JSON")
}

fn binding_of(c: &Value) -> Result<Binding, Error> {
    let row = c["row"].as_str().unwrap();
    match &c["owner"] {
        Value::String(s) if s == "shared" => Binding::provider_key(Owner::Shared, row),
        o => Binding::provider_key(Owner::Account(o["account"].as_str().unwrap()), row),
    }
}

#[test]
fn binding_strings_match_fixture() {
    let f = fixture();
    let cases = f["cases"].as_array().unwrap();
    assert!(cases.len() >= 13);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        match c["context"].as_str() {
            Some(want) => {
                let b = binding_of(c).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!(b.as_bytes(), want.as_bytes(), "{name}");
                // Node's sample opens with the binding, and with nothing else.
                let sealed = units(c["sealed"].as_str().unwrap());
                let (used, plain) = open_bound(&KEY, None, &sealed, Some(&b)).unwrap();
                assert_eq!(used, KeyUsed::Current, "{name}");
                assert_eq!(plain.as_slice(), c["plain"].as_str().unwrap().as_bytes());
                assert_eq!(
                    open_bound(&KEY, None, &sealed, None).unwrap_err(),
                    Error::Bound
                );
                // Rust seals the same bytes Node did (same key, nonce, context, plaintext).
                let nonce = [u8::try_from(c["nonce"].as_u64().unwrap()).unwrap(); 12];
                let again =
                    seal_bound(&KEY, &nonce, c["plain"].as_str().unwrap().as_bytes(), &b).unwrap();
                assert_eq!(again, c["sealed"].as_str().unwrap(), "{name}");
            }
            None => assert_eq!(binding_of(c).unwrap_err(), Error::Input, "{name}"),
        }
    }
}

#[test]
fn bind_prefix_cannot_be_forged() {
    // Through the account-id path a binding context is refused, whatever follows the prefix.
    for user in [
        &b"bind1|x"[..],
        b"bind1|",
        b"bind1|provider-api-key|shared|row:prov-1",
    ] {
        assert_eq!(
            seal(&KEY, &[1; 12], b"sk-qa", Some(user)).unwrap_err(),
            Error::Input
        );
    }
    // Lookalikes that are not the prefix still seal as account bindings.
    for user in [&b"bind1"[..], b"Bind1|x", b"xbind1|", A.as_bytes()] {
        assert!(seal(&KEY, &[1; 12], b"sk-qa", Some(user)).is_ok());
    }
    assert!(BIND_PREFIX.contains(&b'|'));
}

/// noevia#2996 review R3: the `open` primitive itself refuses a `bind1|` user, so no raw caller
/// (wasm `secret_open`, `SecretKeys::open`, a future one) can open a bound value by naming its
/// binding context as the account id. Only `open_bound` opens a bound value.
#[test]
fn open_refuses_a_binding_context_user() {
    let b = Binding::provider_key(Owner::Account(A), "prov-1").unwrap();
    let bound = units(&seal_bound(&KEY, &[5; 12], b"sk-qa-a1", &b).unwrap());
    assert_eq!(
        open(&KEY, None, &bound, Some(b.as_bytes())).unwrap_err(),
        Error::Unopenable
    );
    // With a previous key configured as well.
    assert_eq!(
        open(&[9; 32], Some(&KEY), &bound, Some(b.as_bytes())).unwrap_err(),
        Error::Unopenable
    );
    // The prefix alone is the refusal: an `enc:v1` value and plaintext are refused too.
    let v1 = units(&seal(&KEY, &[6; 12], b"sk-qa-v1", None).unwrap());
    for user in [&b"bind1|"[..], b"bind1|x", b.as_bytes()] {
        assert_eq!(
            open(&KEY, None, &v1, Some(user)).unwrap_err(),
            Error::Unopenable
        );
        assert_eq!(
            open(&KEY, None, &units("plain"), Some(user)).unwrap_err(),
            Error::Unopenable
        );
    }
    // The bound value still opens through `open_bound` with its own binding.
    let (_, plain) = open_bound(&KEY, None, &bound, Some(&b)).unwrap();
    assert_eq!(&plain[..], b"sk-qa-a1");
    // Lookalikes are ordinary account ids.
    for user in [&b"bind1"[..], b"Bind1|x", b"xbind1|", A.as_bytes()] {
        let sealed = units(&seal(&KEY, &[7; 12], b"sk-qa", Some(user)).unwrap());
        let (_, plain) = open(&KEY, None, &sealed, Some(user)).unwrap();
        assert_eq!(&plain[..], b"sk-qa");
    }
}

/// sbstndalton/noevia-rs#843 R-a: every public entry point that takes a raw user refuses a
/// `bind1|` one, whatever else is wrong with the call (the refusal comes first), and the only
/// public decrypt is `open` (`decrypt_with` is private; the `compile_fail` doc-test on `open`
/// proves it).
#[test]
fn a_binding_context_user_fails_through_every_public_entry_point() {
    let b = Binding::provider_key(Owner::Account(A), "prov-1").unwrap();
    let bound = units(&seal_bound(&KEY, &[5; 12], b"sk-qa-a1", &b).unwrap());
    let oversized = vec![u16::from(b'a'); secret_envelope::MAX_ENVELOPE_UNITS + 1];
    let mut long_user = b"bind1|".to_vec();
    long_user.resize(secret_envelope::MAX_USER_BYTES + 1, b'x');
    for user in [&b"bind1|"[..], b"bind1|x", b.as_bytes(), &long_user] {
        for (current, previous, value) in [
            (&KEY[..], None, &bound[..]),
            (&KEY[..], Some(&OTHER[..]), &bound[..]),
            (&KEY[..], None, &oversized[..]),
            (&KEY[..20], None, &bound[..]),
            (&KEY[..], Some(&OTHER[..3]), &bound[..]),
            (&KEY[..], None, &units("plain")[..]),
        ] {
            assert_eq!(
                open(current, previous, value, Some(user)).unwrap_err(),
                Error::Unopenable
            );
        }
        assert_eq!(
            seal(&KEY, &[6; 12], b"sk-qa", Some(user)).unwrap_err(),
            Error::Input
        );
        assert_eq!(
            seal(&KEY[..3], &[6; 3], b"sk-qa", Some(user)).unwrap_err(),
            Error::Input
        );
    }
}

#[test]
fn a_bound_value_opens_only_for_its_own_row() {
    let a1 = Binding::provider_key(Owner::Account(A), "prov-1").unwrap();
    let sealed = units(&seal_bound(&KEY, &[5; 12], b"sk-qa-a1", &a1).unwrap());
    let others = [
        Binding::provider_key(Owner::Account(A), "prov-2").unwrap(),
        Binding::provider_key(Owner::Account(B), "prov-1").unwrap(),
        Binding::provider_key(Owner::Shared, "prov-1").unwrap(),
    ];
    for other in &others {
        assert_eq!(
            open_bound(&KEY, None, &sealed, Some(other)).unwrap_err(),
            Error::Unopenable,
            "{other:?}"
        );
    }
    // Nor as an account-only value of the same account.
    assert_eq!(
        open(&KEY, None, &sealed, Some(A.as_bytes())).unwrap_err(),
        Error::Unopenable
    );
    // The upper-cased account id names the same row.
    let upper = Binding::provider_key(Owner::Account(&A.to_ascii_uppercase()), "prov-1").unwrap();
    assert_eq!(upper, a1);
    assert_eq!(
        open_bound(&KEY, None, &sealed, Some(&upper))
            .unwrap()
            .1
            .as_slice(),
        b"sk-qa-a1"
    );
    // The retired key still opens it (rotation), reported as the previous key.
    assert_eq!(
        open_bound(&OTHER, Some(&KEY), &sealed, Some(&a1))
            .unwrap()
            .0,
        KeyUsed::Previous
    );
    // An account-only v2 value (MCP, ChatGPT) never opens under a provider binding.
    let account = units(&seal(&KEY, &[6; 12], b"tok", Some(A.as_bytes())).unwrap());
    assert_eq!(
        open_bound(&KEY, None, &account, Some(&a1)).unwrap_err(),
        Error::Unopenable
    );
    // enc:v1 ignores the binding; plaintext is not an envelope.
    let v1 = units(&seal(&KEY, &[7; 12], b"sk-v1", None).unwrap());
    assert_eq!(
        open_bound(&KEY, None, &v1, Some(&a1)).unwrap().1.as_slice(),
        b"sk-v1"
    );
    assert_eq!(
        open_bound(&KEY, None, &v1, None).unwrap().0,
        KeyUsed::Current
    );
    assert_eq!(
        open_bound(&KEY, None, &units("sk-plain"), Some(&a1))
            .unwrap()
            .0,
        KeyUsed::None
    );
}

fn owner_strategy() -> impl Strategy<Value = Option<String>> {
    // None: the shared file.
    proptest::option::of("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
}

fn owner(o: &Option<String>) -> Owner<'_> {
    match o {
        Some(a) => Owner::Account(a),
        None => Owner::Shared,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// `seal_bound(ctx1)` never opens under `ctx2 != ctx1`, nor as any account-only user, nor
    /// without a binding; it always opens under `ctx1`.
    #[test]
    fn bound_never_opens_elsewhere(
        o1 in owner_strategy(), r1 in "[A-Za-z0-9._:-]{1,40}",
        o2 in owner_strategy(), r2 in "[A-Za-z0-9._:-]{1,40}",
        user in "[a-z0-9-]{1,36}",
        plain in proptest::collection::vec(any::<u8>(), 1..64),
        nonce in any::<[u8; 12]>(),
    ) {
        let b1 = Binding::provider_key(owner(&o1), &r1).unwrap();
        let b2 = Binding::provider_key(owner(&o2), &r2).unwrap();
        let sealed = units(&seal_bound(&KEY, &nonce, &plain, &b1).unwrap());
        let (_, got) = open_bound(&KEY, None, &sealed, Some(&b1)).unwrap();
        prop_assert_eq!(got.as_slice(), plain.as_slice());
        if b1 != b2 {
            prop_assert_eq!(open_bound(&KEY, None, &sealed, Some(&b2)).unwrap_err(), Error::Unopenable);
        } else {
            prop_assert_eq!((&o1, &r1), (&o2, &r2));
        }
        prop_assert_eq!(open(&KEY, None, &sealed, Some(user.as_bytes())).unwrap_err(), Error::Unopenable);
        prop_assert_eq!(open_bound(&KEY, None, &sealed, None).unwrap_err(), Error::Bound);
    }
}
