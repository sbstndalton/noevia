#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::crypto::{
    decode_auth, decode_p256dh, decrypt_aes128gcm, encrypt_aes128gcm, encrypt_aes128gcm_with,
    ensure_key_file, Ensured, VapidKey, AUTH_BYTES, ENCRYPTED_BODY_BYTES, PUBLIC_KEY_BYTES,
    SALT_BYTES,
};
use super::endpoint::{
    audience_of, is_allowed_host_by, HostRule, Policy, ResolveErr, ALLOWED_HOST_RULES,
};
use super::store::{DeviceState, Store, StoreErr, MAX_DEVICES_PER_ACCOUNT};
use super::*;
use crate::egress::NoticePush;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::SecretKey;
use rand_core::{OsRng, RngCore};
use server_store::rusqlite::{self, Connection};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const SCHEMA_SQL: &str =
    include_str!("../../../../crates/server-store/tests/fixtures/node-schema.sql");

fn make_ua() -> (
    SecretKey,
    [u8; PUBLIC_KEY_BYTES],
    [u8; AUTH_BYTES],
    String,
    String,
) {
    let mut raw = [0u8; 32];
    let secret = loop {
        OsRng.fill_bytes(&mut raw);
        if let Ok(s) = SecretKey::from_slice(&raw) {
            break s;
        }
    };
    let enc = secret.public_key().to_encoded_point(false);
    let mut pub_bytes = [0u8; PUBLIC_KEY_BYTES];
    pub_bytes.copy_from_slice(enc.as_bytes());
    let mut auth = [0u8; AUTH_BYTES];
    OsRng.fill_bytes(&mut auth);
    let p256dh_b64 = URL_SAFE_NO_PAD.encode(pub_bytes);
    let auth_b64 = URL_SAFE_NO_PAD.encode(auth);
    (secret, pub_bytes, auth, p256dh_b64, auth_b64)
}

fn fixture_db(dir: &Path, now_ms: i64) -> Connection {
    let conn = Connection::open(server_store::db_path(dir)).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")
        .unwrap();
    conn.execute_batch(SCHEMA_SQL).unwrap();
    for (uid, name, role) in [("u1", "owner", "admin"), ("u2", "other", "member")] {
        conn.execute(
            "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at)
             VALUES(?1,?2,?2,?2,?3,'x',?1,?4,?4)",
            rusqlite::params![uid, name, role, now_ms],
        )
        .unwrap();
    }
    for (sid, uid) in [("s1", "u1"), ("s2", "u1"), ("s3", "u2")] {
        conn.execute(
            "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip)
             VALUES(?1,?2,'csrf',?3,?3,?4,'test','127.0.0.1')",
            rusqlite::params![
                server_auth::js::digest(sid),
                uid,
                now_ms,
                now_ms + 3_600_000
            ],
        )
        .unwrap();
    }
    conn
}

// ---------------------------------------------------------------------------
// Crypto: RFC 8291 Appendix A vector, fixed padding, VAPID JWT, key file
// ---------------------------------------------------------------------------

#[test]
fn rfc8291_appendix_a_exact_vector() {
    let ua_priv = URL_SAFE_NO_PAD
        .decode("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94")
        .unwrap();
    let ua_pub = URL_SAFE_NO_PAD
        .decode("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4")
        .unwrap();
    let as_priv = URL_SAFE_NO_PAD
        .decode("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")
        .unwrap();
    let as_pub = URL_SAFE_NO_PAD
        .decode("BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8")
        .unwrap();
    let auth = URL_SAFE_NO_PAD.decode("BTBZMqHH6r4Tts7J_aSIgg").unwrap();
    let salt = URL_SAFE_NO_PAD.decode("DGv6ra1nlYgDCS1FRnbzlw").unwrap();
    let expected = URL_SAFE_NO_PAD
        .decode("DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN")
        .unwrap();

    let as_secret = SecretKey::from_slice(&as_priv).unwrap();
    let ua_secret = SecretKey::from_slice(&ua_priv).unwrap();
    assert_eq!(
        as_secret.public_key().to_encoded_point(false).as_bytes(),
        as_pub.as_slice()
    );
    assert_eq!(
        ua_secret.public_key().to_encoded_point(false).as_bytes(),
        ua_pub.as_slice()
    );

    let ua_pub_arr: [u8; PUBLIC_KEY_BYTES] = ua_pub.try_into().unwrap();
    let auth_arr: [u8; AUTH_BYTES] = auth.try_into().unwrap();
    let salt_arr: [u8; SALT_BYTES] = salt.try_into().unwrap();
    let plaintext = b"When I grow up, I want to be a watermelon";

    let body = encrypt_aes128gcm_with(
        &as_secret,
        &ua_pub_arr,
        &auth_arr,
        &salt_arr,
        plaintext,
        plaintext.len() + 1,
    )
    .unwrap();
    assert_eq!(body, expected);

    let dec = decrypt_aes128gcm(&ua_secret, &ua_pub_arr, &auth_arr, &body).unwrap();
    assert_eq!(dec, plaintext);
}

#[test]
fn all_notice_kinds_encrypt_to_exact_same_length_and_fixed_text() {
    let (ua_secret, ua_pub, auth, _, _) = make_ua();
    let mut lengths = Vec::new();
    for (kind, expected_text) in [
        (Kind::NovieWrote, r#"{"kind":"novie-wrote","v":1}"#),
        (Kind::NewDevice, r#"{"kind":"new-device","v":1}"#),
        (
            Kind::PasswordChanged,
            r#"{"kind":"password-changed","v":1}"#,
        ),
        (Kind::WrongTries, r#"{"kind":"wrong-tries","v":1}"#),
        (Kind::Test, r#"{"kind":"test","v":1}"#),
    ] {
        let payload = kind.payload_json();
        let body = encrypt_aes128gcm(&ua_pub, &auth, payload.as_bytes()).unwrap();
        assert_eq!(body.len(), ENCRYPTED_BODY_BYTES);
        lengths.push(body.len());
        let plain = decrypt_aes128gcm(&ua_secret, &ua_pub, &auth, &body).unwrap();
        let plain_str = String::from_utf8(plain).unwrap();
        assert_eq!(plain_str, expected_text);
        let parsed: serde_json::Value = serde_json::from_str(&plain_str).unwrap();
        assert_eq!(parsed["v"], 1);
        assert_eq!(parsed["kind"], kind.as_str());
    }
    assert!(lengths.iter().all(|l| *l == lengths[0]));
}

#[test]
fn vapid_jwt_verifies_and_debug_hides_key() {
    let key = VapidKey::generate();
    assert_eq!(format!("{key:?}"), "notices::VapidKey(..)");
    let url = url::Url::parse("https://web.push.apple.com/abc/123").unwrap();
    let aud = audience_of(&url);
    assert_eq!(aud, "https://web.push.apple.com");
    let hdr = key.authorization_header(&aud, "https://app.example", 1_700_000_000);
    let rest = hdr.strip_prefix("vapid t=").unwrap();
    let (jwt, pub_part) = rest.split_once(", k=").unwrap();
    assert_eq!(pub_part, key.public_key_b64());
    let parts: Vec<&str> = jwt.split('.').collect();
    assert_eq!(parts.len(), 3);
    let sig_bytes = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
    let sig = Signature::from_slice(&sig_bytes).unwrap();
    let vk = VerifyingKey::from_sec1_bytes(key.public_key_bytes()).unwrap();
    let signed = format!("{}.{}", parts[0], parts[1]);
    vk.verify(signed.as_bytes(), &sig).unwrap();
    let claims: serde_json::Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
    assert_eq!(claims["aud"], "https://web.push.apple.com");
    assert_eq!(claims["sub"], "https://app.example");
    assert_eq!(claims["exp"], 1_700_000_000 + 12 * 3600);
}

#[test]
fn vapid_key_file_permissions_symlink_and_idempotence() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("vapid.key");
    assert_eq!(ensure_key_file(&p).unwrap(), Ensured::Created);
    let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let first_fp = VapidKey::load_from_file(&p)
        .unwrap()
        .fingerprint()
        .to_owned();
    assert_eq!(ensure_key_file(&p).unwrap(), Ensured::Existed);
    assert_eq!(
        VapidKey::load_from_file(&p).unwrap().fingerprint(),
        first_fp
    );

    // Symlink refused.
    let link = dir.path().join("link.key");
    std::os::unix::fs::symlink(&p, &link).unwrap();
    assert!(VapidKey::load_from_file(&link).is_err());
    assert!(ensure_key_file(&link).is_err());

    // Hard link (nlink == 2) refused by both load_from_file and ensure_key_file.
    let hard = dir.path().join("hard.key");
    std::fs::hard_link(&p, &hard).unwrap();
    assert!(VapidKey::load_from_file(&p).is_err());
    assert!(VapidKey::load_from_file(&hard).is_err());
    assert!(ensure_key_file(&p).is_err());
    std::fs::remove_file(&hard).unwrap();
    assert_eq!(
        VapidKey::load_from_file(&p).unwrap().fingerprint(),
        first_fp
    );

    // Loose permissions refused.
    let loose = dir.path().join("loose.key");
    assert_eq!(ensure_key_file(&loose).unwrap(), Ensured::Created);
    std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(VapidKey::load_from_file(&loose).is_err());

    // Empty and partial files refused with plain error and NEVER replaced silently.
    for (name, content) in [("empty.key", &[][..]), ("partial.key", &[1u8; 10][..])] {
        let bad = dir.path().join(name);
        std::fs::write(&bad, content).unwrap();
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o600)).unwrap();
        let err = ensure_key_file(&bad).unwrap_err();
        assert!(err.contains("32 raw bytes"), "unexpected err: {err}");
        assert_eq!(
            std::fs::read(&bad).unwrap(),
            content,
            "{name} must not be replaced"
        );
    }

    // Concurrent ensure_key_file calls both succeed with the exact same winning key.
    let race_dir = tempfile::tempdir().unwrap();
    let race_path = race_dir.path().join("race.key");
    let barrier = Arc::new(std::sync::Barrier::new(4));
    let mut handles = Vec::new();
    for _ in 0..4 {
        let rp = race_path.clone();
        let b = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            b.wait();
            let res = ensure_key_file(&rp).unwrap();
            let fp = VapidKey::load_from_file(&rp)
                .unwrap()
                .fingerprint()
                .to_owned();
            (res, fp)
        }));
    }
    let outcomes: Vec<(Ensured, String)> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let created = outcomes
        .iter()
        .filter(|(r, _)| *r == Ensured::Created)
        .count();
    let existed = outcomes
        .iter()
        .filter(|(r, _)| *r == Ensured::Existed)
        .count();
    assert_eq!(created, 1);
    assert_eq!(existed, 3);
    assert!(outcomes.iter().all(|(_, fp)| fp == &outcomes[0].1));
    let entries: Vec<_> = std::fs::read_dir(race_dir.path()).unwrap().collect();
    assert_eq!(entries.len(), 1, "no temporary key files may remain");

    // Settings off by default and fail closed on bad value.
    assert!(Settings::read(|_| None, Some(dir.path()))
        .unwrap()
        .is_none());
    let env_bad = HashMap::from([(ENABLE_ENV, "true")]);
    assert!(Settings::read(|k| env_bad.get(k).map(|s| s.to_string()), Some(dir.path())).is_err());
}

// ---------------------------------------------------------------------------
// Endpoint allowlist, DNS pinning (rebinding), and zero redirects
// ---------------------------------------------------------------------------

#[test]
fn endpoint_allowlist_accepts_only_apple_and_fcm() {
    assert_eq!(
        ALLOWED_HOST_RULES,
        [
            HostRule::SubdomainOf(".push.apple.com"),
            HostRule::Exact("fcm.googleapis.com"),
        ]
    );
    let policy = Policy::standard();
    for good in [
        "https://web.push.apple.com/QHb3m...",
        "https://web.push.apple.com:443/abc",
        "https://api.push.apple.com/abc",
        "https://a1.region-2.push.apple.com/abc",
        "https://fcm.googleapis.com/fcm/send/abc",
    ] {
        assert!(policy.parse(good).is_ok(), "should accept {good}");
    }
    for bad in [
        "http://web.push.apple.com/abc",
        "https://web.push.apple.com:8443/abc",
        "https://api.push.apple.com:8443/abc",
        "http://api.push.apple.com/abc",
        "https://push.apple.com/abc",
        "https://evilpush.apple.com/abc",
        "https://api.push.apple.com.evil.example/abc",
        "https://xn--abc.push.apple.com/abc",
        "https://a_b.push.apple.com/abc",
        "https://web.push.apple.com./abc",
        "https://other.googleapis.com/fcm/send/abc",
        "https://fcm.googleapis.com./abc",
        "https://updates.push.services.mozilla.com/wpush/v2/abc",
        "https://wns2-ch1p.notify.windows.com/w/?token=abc",
        "https://user:pass@fcm.googleapis.com/fcm/send/abc",
        "https://fcm.googleapis.com/fcm/send/abc#frag",
        "https://xn--fcm-abc.googleapis.com/abc",
        "https://127.0.0.1/abc",
        "https://10.0.0.1/abc", // host-hygiene: allow private-ipv4 -- synthetic test fixture verifying private IP refusal
        "https://169.254.169.254/latest/meta-data", // host-hygiene: allow link-local-ula -- synthetic test fixture verifying link-local metadata refusal
        "https://8.8.8.8/abc",
        "https://[::1]/abc",
        "https://evil.example/push",
        "",
    ] {
        assert!(policy.parse(bad).is_err(), "should refuse {bad}");
    }

    // HostRule::SubdomainOf matches strict lowercase DNS labels.
    let apple_wild = [HostRule::SubdomainOf(".push.apple.com")];
    for good in [
        "web.push.apple.com",
        "api.push.apple.com",
        "a1.region-2.push.apple.com",
    ] {
        assert!(
            is_allowed_host_by(&apple_wild, good),
            "wildcard should allow {good}"
        );
    }
    for bad in [
        "push.apple.com",
        ".push.apple.com",
        "evilpush.apple.com",
        "web.push.apple.com.",
        "WEB.push.apple.com",
        "a_b.push.apple.com",
        "-bad.push.apple.com",
        "bad-.push.apple.com",
        "xn--abc.push.apple.com",
        "fcm.googleapis.com",
    ] {
        assert!(
            !is_allowed_host_by(&apple_wild, bad),
            "wildcard should refuse {bad}"
        );
    }
}

struct FlipResolver {
    calls: Arc<AtomicUsize>,
    first: Vec<SocketAddr>,
    second: Vec<SocketAddr>,
}

impl reqwest::dns::Resolve for FlipResolver {
    fn resolve(&self, _name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        let addrs = if n == 0 {
            self.first.clone()
        } else {
            self.second.clone()
        };
        Box::pin(async move {
            let iter: reqwest::dns::Addrs = Box::new(addrs.into_iter());
            Ok(iter)
        })
    }
}

#[tokio::test]
async fn dns_resolution_refuses_private_or_mixed_and_pins_checked_address() {
    let public_ip = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), 443);
    let private_ip = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 443);

    // Mixed public + private must be refused.
    let mixed_calls = Arc::new(AtomicUsize::new(0));
    let mixed = Policy::with_resolver(Arc::new(FlipResolver {
        calls: Arc::clone(&mixed_calls),
        first: vec![public_ip, private_ip],
        second: vec![public_ip],
    }));
    let url = mixed
        .parse("https://fcm.googleapis.com/fcm/send/x")
        .unwrap();
    assert!(NoticePush::open(&mixed, url.as_str()).await.is_err());

    // Private-only must be refused (IPv4, IPv6, and IPv4-mapped IPv6).
    for bad_ip_str in [
        "127.0.0.1",
        "::1",
        "fe80::1", // host-hygiene: allow link-local-ula -- synthetic test fixture verifying IPv6 link-local refusal
        "fc00::1", // host-hygiene: allow link-local-ula -- synthetic test fixture verifying IPv6 ULA refusal
        "fd00:ec2::254", // host-hygiene: allow link-local-ula -- synthetic test fixture verifying IPv6 IMDS refusal
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1", // host-hygiene: allow private-ipv4 -- synthetic test fixture verifying IPv4-mapped private IP refusal
    ] {
        let bad_ip: IpAddr = bad_ip_str.parse().unwrap();
        let bad_sock = SocketAddr::new(bad_ip, 443);
        let priv_policy = Policy::with_resolver(Arc::new(FlipResolver {
            calls: Arc::new(AtomicUsize::new(0)),
            first: vec![bad_sock],
            second: vec![bad_sock],
        }));
        assert!(
            NoticePush::open(&priv_policy, url.as_str()).await.is_err(),
            "should refuse non-public DNS answer {bad_ip_str}"
        );
    }

    // Rebinding test: resolver flips to 127.0.0.1 on lookup #2; our pinned client must only
    // look up ONCE and pin to lookup #1's checked address.
    let calls = Arc::new(AtomicUsize::new(0));
    let rebind = Policy::with_resolver(Arc::new(FlipResolver {
        calls: Arc::clone(&calls),
        first: vec![public_ip],
        second: vec![private_ip],
    }));
    // Sending uses the pinned address, NEVER FlipResolver again.
    let way = NoticePush::open(&rebind, url.as_str()).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let (_, _, _, p256dh, auth) = make_ua();
    let device = Device {
        p256dh,
        auth,
        ..made_up_device()
    };
    let settings = Settings::for_test(VapidKey::generate(), "https://app.example");
    let notice = SealedNotice::new(Kind::Test, &device, &settings, way.url(), 0).unwrap();
    // Connection to 93.184.216.34:443 fails or times out, or is refused in sandbox; either way,
    // FlipResolver must STILL have been called only ONCE!
    let _ = tokio::time::timeout(Duration::from_millis(150), way.send(&notice)).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "client must reuse checked address instead of doing a second DNS lookup"
    );
}

// ---------------------------------------------------------------------------
// Store lifecycle, session cleanup, key rotation, and rollback safety
// ---------------------------------------------------------------------------

#[test]
fn store_lifecycle_caps_isolation_and_rollback_safety() {
    let dir = tempfile::tempdir().unwrap();
    let now = 1_700_000_000_000i64;
    let db = fixture_db(dir.path(), now);
    let (_, _, _, p256dh, auth) = make_ua();
    let s1 = server_auth::js::digest("s1");
    let s2 = server_auth::js::digest("s2");
    let s3 = server_auth::js::digest("s3");

    let store = Store::new(dir.path(), "fp_v1".into());
    store.ensure().unwrap();

    // Rollback check: schema_migrations stays at 5, and NO foreign keys on push_subscriptions.
    let max_ver: i64 = db
        .query_row("SELECT max(version) FROM schema_migrations", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(max_ver, 5);
    let fk_count: i64 = db
        .query_row(
            "SELECT count(*) FROM pragma_foreign_key_list('push_subscriptions')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(fk_count, 0);

    // Same endpoint renews instead of duplicating.
    let kinds = vec!["novie-wrote".to_owned()];
    let ep0 = "https://fcm.googleapis.com/fcm/send/0";
    let id0 = store
        .upsert_device("u1", &s1, ep0, &p256dh, &auth, "iPhone", &kinds, now)
        .unwrap();
    let id0_renew = store
        .upsert_device("u1", &s2, ep0, &p256dh, &auth, "iPhone 2", &kinds, now + 1)
        .unwrap();
    assert_eq!(id0, id0_renew);
    assert_eq!(store.list_devices("u1", now + 1).unwrap().len(), 1);

    // Fill up to 10 devices; 11th is TooMany.
    for i in 1..MAX_DEVICES_PER_ACCOUNT {
        let ep = format!("https://fcm.googleapis.com/fcm/send/{i}");
        store
            .upsert_device(
                "u1",
                &s1,
                &ep,
                &p256dh,
                &auth,
                "Dev",
                &kinds,
                now + i as i64,
            )
            .unwrap();
    }
    assert_eq!(
        store.upsert_device(
            "u1",
            &s1,
            "https://fcm.googleapis.com/fcm/send/overflow",
            &p256dh,
            &auth,
            "Extra",
            &kinds,
            now + 20,
        ),
        Err(StoreErr::TooMany)
    );

    // Another account cannot delete or test u1's device.
    assert!(!store.delete_device("u2", &id0).unwrap());
    assert!(matches!(
        store.claim_test_send("u2", &id0, now),
        Err(StoreErr::NotFound)
    ));

    // Test rate limit: once per 30 s.
    assert!(store.claim_test_send("u1", &id0, now).is_ok());
    assert!(matches!(
        store.claim_test_send("u1", &id0, now + 5_000),
        Err(StoreErr::RateLimited { .. })
    ));
    assert!(store.claim_test_send("u1", &id0, now + 30_000).is_ok());

    // Simulate an older server_store::Writer deleting session s2 (rollback safety!).
    let older_writer =
        server_store::Writer::open(dir.path(), server_store::RustAuth::owned()).unwrap();
    older_writer
        .write(|tx| tx.execute("DELETE FROM sessions WHERE id_hash = ?1", [&s2]))
        .unwrap();
    // id0 was bound to s2, so it must disappear and never be returned.
    let remaining = store.list_devices("u1", now + 31_000).unwrap();
    assert!(!remaining.iter().any(|d| d.id == id0));
    assert_eq!(remaining.len(), MAX_DEVICES_PER_ACCOUNT - 1);

    // Disabling user removes all their subscriptions.
    db.execute("UPDATE users SET disabled_at = ?1 WHERE id = 'u1'", [now])
        .unwrap();
    assert!(store.list_devices("u1", now + 31_000).unwrap().is_empty());

    // Re-add on member u2 -> swept by role='admin' check; then re-insert and rotate VAPID key.
    store
        .upsert_device(
            "u2",
            &s3,
            "https://web.push.apple.com/u2",
            &p256dh,
            &auth,
            "Mac",
            &kinds,
            now,
        )
        .unwrap();
    assert!(
        store.list_devices("u2", now).unwrap().is_empty(),
        "non-admin user's subscription must be swept"
    );
    store
        .upsert_device(
            "u2",
            &s3,
            "https://web.push.apple.com/u2",
            &p256dh,
            &auth,
            "Mac",
            &kinds,
            now,
        )
        .unwrap();
    let rotated = Store::new(dir.path(), "fp_v2".into());
    rotated.ensure().unwrap();
    let left_after_rotate: i64 = db
        .query_row("SELECT count(*) FROM push_subscriptions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left_after_rotate, 0);
}

// ---------------------------------------------------------------------------
// Made-up push service: headers, decryption, 410, retries, redirects, presence
// ---------------------------------------------------------------------------

struct CapturedReq {
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

async fn spawn_fake_push(
    statuses: Vec<(u16, Option<String>)>,
) -> (SocketAddr, Arc<Mutex<Vec<CapturedReq>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_bg = Arc::clone(&seen);
    crate::egress::spawn_in_context(async move {
        let mut idx = 0usize;
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut buf = Vec::with_capacity(2048);
            let mut tmp = [0u8; 2048];
            let mut header_end = None;
            while header_end.is_none() {
                let Ok(n) = sock.read(&mut tmp).await else {
                    break;
                };
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                header_end = buf.windows(4).position(|w| w == b"\r\n\r\n");
            }
            let Some(hend) = header_end else {
                continue;
            };
            let head_str = String::from_utf8_lossy(&buf[..hend]).to_string();
            let mut lines = head_str.split("\r\n");
            let req_line = lines.next().unwrap_or_default();
            let path = req_line.split_whitespace().nth(1).unwrap_or("/").to_owned();
            let mut headers = HashMap::new();
            let mut content_len = 0usize;
            for line in lines {
                if let Some((k, v)) = line.split_once(':') {
                    let k = k.trim().to_ascii_lowercase();
                    let v = v.trim().to_owned();
                    if k == "content-length" {
                        content_len = v.parse().unwrap_or(0);
                    }
                    headers.insert(k, v);
                }
            }
            let mut body = buf[hend + 4..].to_vec();
            while body.len() < content_len {
                let Ok(n) = sock.read(&mut tmp).await else {
                    break;
                };
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&tmp[..n]);
            }
            body.truncate(content_len);
            seen_bg.lock().unwrap().push(CapturedReq {
                path,
                headers,
                body,
            });
            let (code, loc) = statuses
                .get(idx)
                .cloned()
                .unwrap_or_else(|| statuses.last().cloned().unwrap_or((201, None)));
            idx += 1;
            let extra = loc
                .map(|l| format!("Location: {l}\r\n"))
                .unwrap_or_default();
            let resp = format!(
                "HTTP/1.1 {code} X\r\n{extra}Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    (addr, seen)
}

#[tokio::test]
async fn fake_push_delivers_encrypted_headers_handles_410_retry_and_no_redirect() {
    let dir = tempfile::tempdir().unwrap();
    let now = 1_700_000_000_000i64;
    let _db = fixture_db(dir.path(), now);
    let s1 = server_auth::js::digest("s1");
    let (ua_secret, ua_pub, auth, p256dh_b64, auth_b64) = make_ua();
    let key = VapidKey::generate();
    let settings = Settings::for_test(key, "https://app.example");
    let svc = Service::new_with_policy(
        settings,
        dir.path(),
        Policy::for_test_loopback(),
        Duration::from_millis(10),
    )
    .unwrap();

    // 1. Successful delivery with exact headers and decryptable fixed-length payload.
    let (ok_addr, ok_seen) = spawn_fake_push(vec![(201, None)]).await;
    let ok_ep = format!("http://{ok_addr}/push/ok");
    let dev_id = svc
        .store
        .upsert_device(
            "u1",
            &s1,
            &ok_ep,
            &p256dh_b64,
            &auth_b64,
            "Phone",
            &["novie-wrote".into()],
            now,
        )
        .unwrap();
    svc.process_job(
        Job {
            account: "u1".into(),
            kind: Kind::NovieWrote,
            at_ms: now,
        },
        now,
    )
    .await;
    {
        let reqs = ok_seen.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].path, "/push/ok");
        assert_eq!(
            reqs[0].headers.get("content-encoding").map(String::as_str),
            Some("aes128gcm")
        );
        assert_eq!(
            reqs[0].headers.get("ttl").map(String::as_str),
            Some("86400")
        );
        assert_eq!(
            reqs[0].headers.get("topic").map(String::as_str),
            Some("novie")
        );
        assert_eq!(
            reqs[0].headers.get("urgency").map(String::as_str),
            Some("high")
        );
        assert!(reqs[0]
            .headers
            .get("authorization")
            .is_some_and(|a| a.starts_with("vapid t=")));
        assert_eq!(reqs[0].body.len(), ENCRYPTED_BODY_BYTES);
        let plain = decrypt_aes128gcm(&ua_secret, &ua_pub, &auth, &reqs[0].body).unwrap();
        assert_eq!(plain, br#"{"kind":"novie-wrote","v":1}"#);
    }

    // 2. Presence (here) suppresses for 60 s; cooldown suppresses second notice within 10 min.
    svc.process_job(
        Job {
            account: "u1".into(),
            kind: Kind::NovieWrote,
            at_ms: now + 10_000,
        },
        now + 10_000,
    )
    .await;
    assert_eq!(ok_seen.lock().unwrap().len(), 1, "cooldown must suppress");

    // He looked at the page -> clears cooldown, quiet for 60 s.
    svc.mark_here("u1", Kind::NovieWrote, now + 20_000);
    svc.process_job(
        Job {
            account: "u1".into(),
            kind: Kind::NovieWrote,
            at_ms: now + 50_000,
        },
        now + 50_000,
    )
    .await;
    assert_eq!(
        ok_seen.lock().unwrap().len(),
        1,
        "here must stay quiet 60 s"
    );

    // After 60 s since here, next notice sends!
    svc.process_job(
        Job {
            account: "u1".into(),
            kind: Kind::NovieWrote,
            at_ms: now + 80_000,
        },
        now + 80_000,
    )
    .await;
    assert_eq!(ok_seen.lock().unwrap().len(), 2);

    // 3. 302 redirect is NEVER followed.
    let (target_addr, target_seen) = spawn_fake_push(vec![(200, None)]).await;
    let (redir_addr, redir_seen) =
        spawn_fake_push(vec![(302, Some(format!("http://{target_addr}/secret")))]).await;
    let redir_ep = format!("http://{redir_addr}/push/redir");
    let redir_id = svc
        .store
        .upsert_device(
            "u1",
            &s1,
            &redir_ep,
            &p256dh_b64,
            &auth_b64,
            "Redir",
            &["novie-wrote".into()],
            now,
        )
        .unwrap();
    let redir_dev = svc
        .store
        .list_devices("u1", now)
        .unwrap()
        .into_iter()
        .find(|d| d.id == redir_id)
        .unwrap();
    assert_eq!(
        svc.send_to_device(&redir_dev, Kind::Test, now).await,
        SendOutcome::Failed
    );
    assert_eq!(redir_seen.lock().unwrap().len(), 1);
    assert_eq!(target_seen.lock().unwrap().len(), 0);

    // 4. 500 retries once (2 total tries), then marks failing with since.
    let (fail_addr, fail_seen) = spawn_fake_push(vec![(500, None), (500, None)]).await;
    let fail_ep = format!("http://{fail_addr}/push/fail");
    let fail_id = svc
        .store
        .upsert_device(
            "u1",
            &s1,
            &fail_ep,
            &p256dh_b64,
            &auth_b64,
            "Fail",
            &["novie-wrote".into()],
            now,
        )
        .unwrap();
    let fail_dev = svc
        .store
        .list_devices("u1", now)
        .unwrap()
        .into_iter()
        .find(|d| d.id == fail_id)
        .unwrap();
    assert_eq!(
        svc.send_to_device(&fail_dev, Kind::Test, now).await,
        SendOutcome::Failed
    );
    assert_eq!(fail_seen.lock().unwrap().len(), 2);
    let after_fail = svc
        .store
        .list_devices("u1", now)
        .unwrap()
        .into_iter()
        .find(|d| d.id == fail_id)
        .unwrap();
    assert!(matches!(after_fail.state, DeviceState::Failing { .. }));

    // 5. 410 Gone deletes the subscription immediately with 1 attempt.
    let (gone_addr, gone_seen) = spawn_fake_push(vec![(410, None)]).await;
    let gone_ep = format!("http://{gone_addr}/push/gone");
    let gone_id = svc
        .store
        .upsert_device(
            "u1",
            &s1,
            &gone_ep,
            &p256dh_b64,
            &auth_b64,
            "Gone",
            &["novie-wrote".into()],
            now,
        )
        .unwrap();
    let gone_dev = svc
        .store
        .list_devices("u1", now)
        .unwrap()
        .into_iter()
        .find(|d| d.id == gone_id)
        .unwrap();
    assert_eq!(
        svc.send_to_device(&gone_dev, Kind::Test, now).await,
        SendOutcome::Gone
    );
    assert_eq!(gone_seen.lock().unwrap().len(), 1);
    assert!(!svc
        .store
        .list_devices("u1", now)
        .unwrap()
        .iter()
        .any(|d| d.id == gone_id));
    assert!(svc
        .store
        .list_devices("u1", now)
        .unwrap()
        .iter()
        .any(|d| d.id == dev_id));
}

// ---------------------------------------------------------------------------
// Door listener: idle with no devices, first answer sets mark, sequential, backoff
// ---------------------------------------------------------------------------

#[tokio::test]
async fn door_listener_sets_initial_mark_without_sending_and_backs_off() {
    use crate::novie_tab::door::{Id, Refusal};
    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let _db = fixture_db(dir.path(), now);
    let s1 = server_auth::js::digest("s1");
    let (_, _, _, p256dh_b64, auth_b64) = make_ua();
    let key = VapidKey::generate();
    let svc = Service::new_with_policy(
        Settings::for_test(key, "https://app.example"),
        dir.path(),
        Policy::for_test_loopback(),
        Duration::from_millis(5),
    )
    .unwrap();
    let (push_addr, push_seen) = spawn_fake_push(vec![(201, None)]).await;
    svc.store
        .upsert_device(
            "u1",
            &s1,
            &format!("http://{push_addr}/push"),
            &p256dh_b64,
            &auth_b64,
            "Phone",
            &["novie-wrote".into()],
            now,
        )
        .unwrap();

    let rx = svc.queue_rx.lock().unwrap().take().unwrap();
    let svc_worker = Arc::clone(&svc);
    let worker = crate::egress::spawn_in_context(async move { svc_worker.run_worker(rx).await });

    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));
    let seen_after = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    let step = Arc::new(AtomicUsize::new(0));

    let in_f = Arc::clone(&in_flight);
    let max_f = Arc::clone(&max_in_flight);
    let after_log = Arc::clone(&seen_after);
    let step_c = Arc::clone(&step);
    let push_check = Arc::clone(&push_seen);
    let listener = crate::egress::spawn_in_context(run_door_listener(
        Arc::clone(&svc),
        "u1".into(),
        DoorTiming {
            wait: Duration::from_millis(100),
            backoff_initial: Duration::from_millis(10),
            backoff_max: Duration::from_millis(30),
            min_loop_gap: Duration::from_millis(5),
            none_recheck: Duration::from_millis(50),
            idle_recheck: Duration::from_millis(50),
        },
        move |after| {
            let in_f = Arc::clone(&in_f);
            let max_f = Arc::clone(&max_f);
            let after_log = Arc::clone(&after_log);
            let step_c = Arc::clone(&step_c);
            let push_check = Arc::clone(&push_check);
            async move {
                let cur = in_f.fetch_add(1, Ordering::SeqCst) + 1;
                max_f.fetch_max(cur, Ordering::SeqCst);
                after_log.lock().unwrap().push(after.map(String::from));
                let i = step_c.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(5)).await;
                in_f.fetch_sub(1, Ordering::SeqCst);
                match i {
                    // First answer after start: mark "1" -> MUST NOT send notice.
                    0 => Ok((
                        Some(Id::try_from("1".to_owned()).unwrap()),
                        Some(identity::now_ms()),
                        [None; 3],
                    )),
                    // Same mark heartbeat: MUST NOT send notice (and step 0 must not have sent).
                    1 => {
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        assert_eq!(
                            push_check.lock().unwrap().len(),
                            0,
                            "initial mark must never send a notice"
                        );
                        Ok((
                            Some(Id::try_from("1".to_owned()).unwrap()),
                            Some(identity::now_ms()),
                            [None; 3],
                        ))
                    }
                    // Door error: triggers backoff, must not panic or spam.
                    2 => Err(Refusal::Lost),
                    // New mark "2": MUST send exactly 1 notice!
                    3 => Ok((
                        Some(Id::try_from("2".to_owned()).unwrap()),
                        Some(identity::now_ms()),
                        [None; 3],
                    )),
                    _ => {
                        tokio::time::sleep(Duration::from_secs(10)).await;
                        Err(Refusal::Lost)
                    }
                }
            }
        },
    ));

    // Wait until step 4 has been reached and push received.
    for _ in 0..100 {
        if !push_seen.lock().unwrap().is_empty() && step.load(Ordering::SeqCst) >= 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    listener.abort();
    worker.abort();

    assert_eq!(max_in_flight.load(Ordering::SeqCst), 1);
    let afters = seen_after.lock().unwrap().clone();
    assert_eq!(afters[0], None);
    assert_eq!(afters[1].as_deref(), Some("1"));
    assert_eq!(afters[2].as_deref(), Some("1"));
    assert_eq!(afters[3].as_deref(), Some("1"));
    assert_eq!(push_seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn door_news_event_deserializes_and_never_reaches_page() {
    use crate::novie_tab::door::Lines;
    let line =
        br#"{"v":1,"id":"req-1","n":0,"event":"news","mark":"42","at":"2026-12-25T18:00:00Z","signins":2,"changed":"x"}
"#;
    let mut lines = Lines::new(&line[..], "req-1".into());
    let ev = match lines.next(Duration::from_secs(1)).await {
        Ok(ev) => ev,
        Err(why) => panic!("expected Event::News, got error {}", why.word()),
    };
    assert!(
        ev.for_page().is_none(),
        "news must never be forwarded to a browser"
    );
    let news = crate::novie_tab::door::News::of(ev).expect("news");
    assert_eq!(news.mark.map(String::from).as_deref(), Some("42"));
    assert!(news.at.and_then(|t| t.timestamp_ms()).is_some());
    // One that is no number says nothing, like one that is left out.
    assert_eq!(news.counts, [Some(2), None, None]);
}

#[test]
fn decode_helpers_reject_bad_inputs() {
    assert!(decode_p256dh("not-base64!").is_err());
    assert!(decode_p256dh(&URL_SAFE_NO_PAD.encode([0x04u8; 64])).is_err());
    assert!(decode_p256dh(&URL_SAFE_NO_PAD.encode([0x02u8; 65])).is_err());
    // 65-byte 0x04-prefixed off-curve point MUST be rejected (not just prefix/length checked).
    let mut off_curve = [0u8; 65];
    off_curve[0] = 0x04;
    off_curve[32] = 0x01;
    off_curve[64] = 0x01;
    assert!(decode_p256dh(&URL_SAFE_NO_PAD.encode(off_curve)).is_err());
    assert!(decode_auth("short").is_err());
    let (_, pub_bytes, auth, p_b64, a_b64) = make_ua();
    assert_eq!(decode_p256dh(&p_b64).unwrap(), pub_bytes);
    assert_eq!(decode_auth(&a_b64).unwrap(), auth);

    // Fresh salt and fresh ephemeral AS public key on every encrypt_aes128gcm call.
    let body1 = encrypt_aes128gcm(&pub_bytes, &auth, b"{\"v\":1,\"kind\":\"test\"}").unwrap();
    let body2 = encrypt_aes128gcm(&pub_bytes, &auth, b"{\"v\":1,\"kind\":\"test\"}").unwrap();
    assert_ne!(&body1[..SALT_BYTES], &body2[..SALT_BYTES]);
    assert_ne!(
        &body1[21..21 + PUBLIC_KEY_BYTES],
        &body2[21..21 + PUBLIC_KEY_BYTES]
    );
}

#[test]
fn log_line_contains_only_kind_outcome_and_count() {
    let line = format_log_line(Kind::NovieWrote, "ok", 2);
    assert_eq!(line, "[notices] kind=novie-wrote outcome=ok devices=2");
    assert!(!line.contains("http"));
    assert!(!line.contains("fcm"));
    assert!(!line.contains("apple"));
}

fn register_features(app: &Arc<App>) -> Arc<server_account::feature_context::Controller> {
    use server_account::feature_context::{
        source_fingerprint, BootFacts, BrowserFact, Cancellation, ContextSource, Control,
        Registration, Snapshot,
    };
    let controller = app.feature_context.as_ref().unwrap().controller();
    let writer = app.writes.writer().unwrap();
    let snapshot = writer
        .read(|r| {
            Ok(Snapshot {
                decision: source_fingerprint(r, ContextSource::Decision)?,
                machines: source_fingerprint(r, ContextSource::InferenceMachines)?,
                choice: None,
                system_one_unconfigured: true,
            })
        })
        .unwrap();
    let facts = BootFacts {
        env: [None; 26],
        restart: [false, false],
        browser: BrowserFact::Available,
        code: false,
        trust_proxy: true,
    };
    let cancel = Cancellation::default();
    let control = Control {
        request: "00000000-0000-4000-8000-000000000003".parse().unwrap(),
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(30),
        cancelled: cancel.signal(),
    };
    let result = controller
        .register(
            &writer,
            &control,
            Registration {
                boot: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
                session: "00000000-0000-4000-8000-000000000002".parse().unwrap(),
                facts: facts.clone(),
                snapshot,
            },
            |tx| {
                server_account::feature_context::startup::initialize(tx, &facts, identity::now_ms())
            },
        )
        .unwrap();
    assert!(matches!(
        result,
        server_account::feature_context::Reply::Ready(_)
    ));
    controller
}

#[tokio::test]
async fn routes_enforce_switch_account_csrf_origin_ownership_and_cleanup() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;

    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let db = fixture_db(dir.path(), now);
    let s1_hash = server_auth::js::digest("s1");
    let s2_hash = server_auth::js::digest("s2");
    let s3_hash = server_auth::js::digest("s3");
    for (sid, csrf) in [("s1", "csrf1"), ("s2", "csrf2"), ("s3", "csrf3")] {
        db.execute(
            "UPDATE sessions SET csrf_hash = ?1 WHERE id_hash = ?2",
            rusqlite::params![server_auth::js::digest(csrf), server_auth::js::digest(sid)],
        )
        .unwrap();
    }

    let key_path = dir.path().join("vapid.key");
    ensure_key_file(&key_path).unwrap();
    let ssh_key = dir.path().join("door.key");
    std::fs::write(&ssh_key, "-----BEGIN OPENSSH PRIVATE KEY-----\nmade up\n").unwrap();
    std::fs::set_permissions(&ssh_key, std::fs::Permissions::from_mode(0o400)).unwrap();
    let host_key = dir.path().join("door.host");
    std::fs::write(
        &host_key,
        "novie-door ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMadeUpMadeUpMadeUpMadeUpMadeUpMadeUp00\n",
    )
    .unwrap();
    std::fs::set_permissions(&host_key, std::fs::Permissions::from_mode(0o444)).unwrap();

    // 1. Switched off: knock returns None, Rust front returns direct 404 (never falls through to
    // legacy_proxy), and /api/features omits `notices`.
    let lookup_off = |k: &str| match k {
        "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
        "UI_DATA_DIR" => Some(dir.path().to_string_lossy().into_owned()),
        "NOEVIA_START_ID" => Some("11111111111111111111111111111111".into()),
        "PUBLIC_ORIGIN" => Some("https://noevia.example.test".into()),
        "TRUST_PROXY" => Some("true".into()),
        _ => None,
    };
    let app_off = App::new(crate::config::Config::from_lookup(lookup_off).unwrap());
    let _ctrl_off = register_features(&app_off);
    let conn = crate::serve::Conn {
        peer: "127.0.0.1:12345".parse().unwrap(),
        local: None,
    };
    let req_off = Request::get("/api/notices").body(Body::empty()).unwrap();
    assert!(knock(&app_off, &req_off).is_none());
    let res_off = crate::handle(
        axum::extract::State(Arc::clone(&app_off)),
        axum::extract::ConnectInfo(conn),
        req_off,
    )
    .await;
    assert_eq!(res_off.status(), StatusCode::NOT_FOUND);
    for path in ["/api/x/../notices", "/api/notices/./devices"] {
        let req_off_noncanon = Request::get(path).body(Body::empty()).unwrap();
        let res_off_noncanon = crate::handle(
            axum::extract::State(Arc::clone(&app_off)),
            axum::extract::ConnectInfo(conn),
            req_off_noncanon,
        )
        .await;
        assert_eq!(res_off_noncanon.status(), StatusCode::NOT_FOUND, "{path}");
    }

    let feat_req = Request::get("/api/features")
        .header("origin", "https://noevia.example.test")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::empty())
        .unwrap();
    let feat_res =
        crate::account_routes::serve(&app_off, conn, feat_req, "/api/features".into()).await;
    assert_eq!(feat_res.status(), StatusCode::OK);
    let feat_json: serde_json::Value =
        serde_json::from_slice(&feat_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(feat_json["flags"].get(FLAG).is_none());

    // 2. Switched on with novie_tab assigned to u1.
    let lookup_on = |k: &str| match k {
        "NOEVIA_FEATURE_NOTICES" => Some("1".into()),
        "NOEVIA_NOTICES_KEY_FILE" => Some(key_path.to_string_lossy().into_owned()),
        "NOEVIA_NOVIE_TAB" => Some("1".into()),
        "NOEVIA_NOVIE_TAB_ACCOUNT" => Some("u1".into()),
        "NOEVIA_NOVIE_TAB_DOOR" => Some("novie@127.0.0.1:22".into()),
        "NOEVIA_NOVIE_TAB_KEY_FILE" => Some(ssh_key.to_string_lossy().into_owned()),
        "NOEVIA_NOVIE_TAB_HOST_KEY_FILE" => Some(host_key.to_string_lossy().into_owned()),
        "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
        "UI_DATA_DIR" => Some(dir.path().to_string_lossy().into_owned()),
        "NOEVIA_START_ID" => Some("11111111111111111111111111111111".into()),
        "PUBLIC_ORIGIN" => Some("https://noevia.example.test".into()),
        "TRUST_PROXY" => Some("true".into()),
        _ => None,
    };
    let app_on = App::new(crate::config::Config::from_lookup(lookup_on).unwrap());
    let _ctrl_on = register_features(&app_on);
    let feat_req_on = Request::get("/api/features")
        .header("origin", "https://noevia.example.test")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::empty())
        .unwrap();
    let feat_res_on =
        crate::account_routes::serve(&app_on, conn, feat_req_on, "/api/features".into()).await;
    let feat_json_on: serde_json::Value =
        serde_json::from_slice(&feat_res_on.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    assert_eq!(feat_json_on["flags"][FLAG], true);

    // Non-canonical path under /api/notices returns direct 404 even when enabled.
    for path in ["/api/x/../notices", "/api/notices/./devices"] {
        let req_on_noncanon = Request::get(path).body(Body::empty()).unwrap();
        let res_on_noncanon = crate::handle(
            axum::extract::State(Arc::clone(&app_on)),
            axum::extract::ConnectInfo(conn),
            req_on_noncanon,
        )
        .await;
        assert_eq!(res_on_noncanon.status(), StatusCode::NOT_FOUND, "{path}");
    }

    // Non-owner account u2 does not receive `flags.notices`, sees empty kinds, and cannot subscribe.
    let feat_req_u2 = Request::get("/api/features")
        .header("origin", "https://noevia.example.test")
        .header(
            "cookie",
            "__Host-noevia_session=s3; __Host-noevia_csrf=csrf3",
        )
        .body(Body::empty())
        .unwrap();
    let feat_res_u2 =
        crate::account_routes::serve(&app_on, conn, feat_req_u2, "/api/features".into()).await;
    assert_eq!(feat_res_u2.status(), StatusCode::OK);
    let feat_json_u2: serde_json::Value =
        serde_json::from_slice(&feat_res_u2.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    assert!(feat_json_u2["flags"].get(FLAG).is_none());

    let get_u2 = Request::get("/api/notices")
        .header(
            "cookie",
            "__Host-noevia_session=s3; __Host-noevia_csrf=csrf3",
        )
        .body(Body::empty())
        .unwrap();
    let c_u2 = knock(&app_on, &get_u2).unwrap();
    let r_u2 = serve(&app_on, c_u2, get_u2).await;
    assert_eq!(r_u2.status(), StatusCode::OK);
    let j_u2: serde_json::Value =
        serde_json::from_slice(&r_u2.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(j_u2["kinds"], serde_json::json!([]));

    let (_, _, _, p256dh_b64, auth_b64) = make_ua();
    let bad_kind_body = serde_json::json!({
        "endpoint": "https://fcm.googleapis.com/fcm/send/abc",
        "p256dh": p256dh_b64,
        "auth": auth_b64,
        "name": "Other",
        "kinds": ["novie-wrote"]
    })
    .to_string();
    let post_u2 = Request::post("/api/notices/devices")
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf3")
        .header(
            "cookie",
            "__Host-noevia_session=s3; __Host-noevia_csrf=csrf3",
        )
        .body(Body::from(bad_kind_body.clone()))
        .unwrap();
    let c = knock(&app_on, &post_u2).unwrap();
    assert_eq!(
        serve(&app_on, c, post_u2).await.status(),
        StatusCode::BAD_REQUEST
    );

    // Missing CSRF or foreign Origin refused.
    let no_csrf = Request::post("/api/notices/devices")
        .header("origin", "https://noevia.example.test")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::from(bad_kind_body.clone()))
        .unwrap();
    let c = knock(&app_on, &no_csrf).unwrap();
    assert_eq!(
        serve(&app_on, c, no_csrf).await.status(),
        StatusCode::FORBIDDEN
    );

    let bad_origin = Request::post("/api/notices/devices")
        .header("origin", "https://evil.example")
        .header("x-csrf-token", "csrf1")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::from(bad_kind_body))
        .unwrap();
    let c = knock(&app_on, &bad_origin).unwrap();
    assert_eq!(
        serve(&app_on, c, bad_origin).await.status(),
        StatusCode::FORBIDDEN
    );

    // Foreign endpoint (Mozilla, Microsoft, private IP) -> 400 not_a_push_service.
    for ep in [
        "https://updates.push.services.mozilla.com/wpush/v2/abc",
        "https://wns2-ch1p.notify.windows.com/w/?token=abc",
        "https://127.0.0.1/push",
    ] {
        let body = serde_json::json!({
            "endpoint": ep,
            "p256dh": p256dh_b64,
            "auth": auth_b64,
            "name": "Bad",
            "kinds": ["novie-wrote"]
        })
        .to_string();
        let req = Request::post("/api/notices/devices")
            .header("origin", "https://noevia.example.test")
            .header("x-csrf-token", "csrf1")
            .header(
                "cookie",
                "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
            )
            .body(Body::from(body))
            .unwrap();
        let c = knock(&app_on, &req).unwrap();
        let res = serve(&app_on, c, req).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{ep}");
        let j: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(j["error"], "not_a_push_service", "{ep}");
    }

    // Insert a device directly for u1/s1 so we can test GET/DELETE/test/here/session-end without
    // calling any real push service.
    let dev_id = app_on
        .notices
        .as_ref()
        .unwrap()
        .store()
        .upsert_device(
            "u1",
            &s1_hash,
            "https://web.push.apple.com/made-up-test",
            &p256dh_b64,
            &auth_b64,
            "iPhone",
            &["novie-wrote".into()],
            now,
        )
        .unwrap();

    // u1/s1 sees this:true; u1/s2 sees this:false.
    for (sid, csrf, expect_this) in [("s1", "csrf1", true), ("s2", "csrf2", false)] {
        let req = Request::get("/api/notices")
            .header(
                "cookie",
                format!("__Host-noevia_session={sid}; __Host-noevia_csrf={csrf}"),
            )
            .body(Body::empty())
            .unwrap();
        let c = knock(&app_on, &req).unwrap();
        let res = serve(&app_on, c, req).await;
        assert_eq!(res.status(), StatusCode::OK);
        let j: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(
            j["kinds"],
            serde_json::json!([
                "novie-wrote",
                "new-device",
                "password-changed",
                "wrong-tries"
            ])
        );
        assert_eq!(j["devices"][0]["id"], dev_id);
        assert_eq!(j["devices"][0]["this"], expect_this);
    }
    // u2 cannot delete u1's device.
    let del_u2 = Request::delete(format!("/api/notices/devices/{dev_id}"))
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf3")
        .header(
            "cookie",
            "__Host-noevia_session=s3; __Host-noevia_csrf=csrf3",
        )
        .body(Body::empty())
        .unwrap();
    let c = knock(&app_on, &del_u2).unwrap();
    assert_eq!(
        serve(&app_on, c, del_u2).await.status(),
        StatusCode::NOT_FOUND
    );

    // Regression: POST /api/notices/devices/test must return 404 (never panic on slicing).
    let short_test = Request::post("/api/notices/devices/test")
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf1")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::empty())
        .unwrap();
    let c = knock(&app_on, &short_test).unwrap();
    assert_eq!(
        serve(&app_on, c, short_test).await.status(),
        StatusCode::NOT_FOUND
    );
    let empty_del = Request::delete("/api/notices/devices/")
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf1")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::empty())
        .unwrap();
    let c = knock(&app_on, &empty_del).unwrap();
    assert_eq!(
        serve(&app_on, c, empty_del).await.status(),
        StatusCode::NOT_FOUND
    );

    // u1 POST /here -> 204.
    let here_req = Request::post("/api/notices/here")
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf1")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::from(r#"{"kind":"novie-wrote"}"#))
        .unwrap();
    let c = knock(&app_on, &here_req).unwrap();
    assert_eq!(
        serve(&app_on, c, here_req).await.status(),
        StatusCode::NO_CONTENT
    );

    // Session s1 ends -> device is gone.
    let _ = s2_hash;
    let _ = s3_hash;
    on_session_ended(&app_on, &s1_hash);
    assert!(app_on
        .notices
        .as_ref()
        .unwrap()
        .store()
        .list_devices("u1", now)
        .unwrap()
        .is_empty());
}

// ---------------------------------------------------------------------------
// Additional tests from review: null-mark door state, cooldown & backoff,
// fresh dir / feature flag, Diary taint, status codes, HTTP guards & hooks
// ---------------------------------------------------------------------------

#[tokio::test]
async fn door_listener_handles_null_mark_recheck_gap_and_idle_reset() {
    use crate::novie_tab::door::Id;
    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let _db = fixture_db(dir.path(), now);
    let s1 = server_auth::js::digest("s1");
    let (_, _, _, p256dh_b64, auth_b64) = make_ua();
    let (push_addr, push_seen) = spawn_fake_push(vec![(201, None)]).await;
    let svc = Service::new_with_policy(
        Settings::for_test(VapidKey::generate(), "https://app.example"),
        dir.path(),
        Policy::for_test_loopback(),
        Duration::from_millis(5),
    )
    .unwrap();
    let rx = svc.queue_rx.lock().unwrap().take().unwrap();
    let svc_worker = Arc::clone(&svc);
    let worker = crate::egress::spawn_in_context(async move { svc_worker.run_worker(rx).await });

    let step = Arc::new(AtomicUsize::new(0));
    let call_times = Arc::new(Mutex::new(Vec::<Instant>::new()));
    let after_seen = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    let step_c = Arc::clone(&step);
    let times_c = Arc::clone(&call_times);
    let after_c = Arc::clone(&after_seen);
    let svc_cb = Arc::clone(&svc);
    let listener = crate::egress::spawn_in_context(run_door_listener(
        Arc::clone(&svc),
        "u1".into(),
        DoorTiming {
            wait: Duration::from_millis(100),
            backoff_initial: Duration::from_millis(10),
            backoff_max: Duration::from_millis(30),
            min_loop_gap: Duration::from_millis(5),
            none_recheck: Duration::from_millis(80),
            idle_recheck: Duration::from_millis(300),
        },
        move |after| {
            let step_c = Arc::clone(&step_c);
            let times_c = Arc::clone(&times_c);
            let after_c = Arc::clone(&after_c);
            let svc_cb = Arc::clone(&svc_cb);
            async move {
                times_c.lock().unwrap().push(Instant::now());
                after_c.lock().unwrap().push(after.map(String::from));
                let i = step_c.fetch_add(1, Ordering::SeqCst);
                match i {
                    // Initial answer is mark: null -> NoneYet (no push, sleep none_recheck).
                    0 => Ok((None, None, [None; 3])),
                    // Still none -> still NoneYet (no push, sleep none_recheck).
                    1 => Ok((None, None, [None; 3])),
                    // First proactive message appears after NoneYet -> MUST notify!
                    2 => Ok((
                        Some(Id::try_from("1".to_owned()).unwrap()),
                        Some(identity::now_ms()),
                        [None; 3],
                    )),
                    // Same mark heartbeat -> remove all devices so next wake begins anew.
                    3 => {
                        svc_cb.store.delete_by_user("u1").unwrap();
                        Ok((
                            Some(Id::try_from("1".to_owned()).unwrap()),
                            Some(identity::now_ms()),
                            [None; 3],
                        ))
                    }
                    // After re-subscribing, must start Unasked again (after == None) and NOT push.
                    4 => Ok((
                        Some(Id::try_from("9".to_owned()).unwrap()),
                        Some(identity::now_ms()),
                        [None; 3],
                    )),
                    _ => {
                        tokio::time::sleep(Duration::from_secs(10)).await;
                        Err(crate::novie_tab::door::Refusal::Lost)
                    }
                }
            }
        },
    ));

    // Zero devices: door MUST stay idle (0 calls).
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        step.load(Ordering::SeqCst),
        0,
        "idle door must not call ask_news"
    );

    // Add device and wake door.
    svc.store
        .upsert_device(
            "u1",
            &s1,
            &format!("http://{push_addr}/push"),
            &p256dh_b64,
            &auth_b64,
            "Phone",
            &["novie-wrote".into()],
            now,
        )
        .unwrap();
    svc.wake_door();

    // Wait until step 4 (devices removed after step 3), and give the listener >min_loop_gap
    // to loop around, observe !wanted, and reset state to Unasked before re-subscribing.
    for _ in 0..100 {
        if step.load(Ordering::SeqCst) >= 4 && !push_seen.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    // Re-add device -> listener should begin anew with after=None and NOT re-send mark "9".
    svc.store
        .upsert_device(
            "u1",
            &s1,
            &format!("http://{push_addr}/push"),
            &p256dh_b64,
            &auth_b64,
            "Phone",
            &["novie-wrote".into()],
            now + 100,
        )
        .unwrap();
    svc.wake_door();
    for _ in 0..100 {
        if step.load(Ordering::SeqCst) >= 5 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(40)).await;
    listener.abort();
    worker.abort();

    let afters = after_seen.lock().unwrap().clone();
    assert_eq!(afters[0], None);
    assert_eq!(afters[1], None);
    assert_eq!(afters[2], None);
    assert_eq!(afters[3].as_deref(), Some("1"));
    assert_eq!(
        afters[4], None,
        "removing all devices must reset listener to Unasked"
    );

    let times = call_times.lock().unwrap().clone();
    let gap_01 = times[1].duration_since(times[0]);
    let gap_12 = times[2].duration_since(times[1]);
    assert!(
        gap_01 >= Duration::from_millis(65),
        "NoneYet must sleep none_recheck, got {gap_01:?}"
    );
    assert!(
        gap_12 >= Duration::from_millis(65),
        "NoneYet must sleep none_recheck, got {gap_12:?}"
    );
    assert_eq!(
        push_seen.lock().unwrap().len(),
        1,
        "NoneYet->Some(1) must send exactly 1 notice"
    );
}

#[tokio::test]
async fn cooldown_waits_for_success_failing_device_backs_off_and_logs_stay_clean() {
    let dir = tempfile::tempdir().unwrap();
    let now = 1_700_000_000_000i64;
    let _db = fixture_db(dir.path(), now);
    let s1 = server_auth::js::digest("s1");
    let (_, _, _, p256dh_b64, auth_b64) = make_ua();
    let svc = Service::new_with_policy(
        Settings::for_test(VapidKey::generate(), "https://app.example"),
        dir.path(),
        Policy::for_test_loopback(),
        Duration::from_millis(5),
    )
    .unwrap();

    // 1. Job with zero devices must NOT burn the 10-minute cooldown.
    svc.process_job(
        Job {
            account: "u1".into(),
            kind: Kind::NovieWrote,
            at_ms: now,
        },
        now,
    )
    .await;

    // 2. Failing device (500 x2, then 201 after backoff expires).
    let (fail_addr, fail_seen) = spawn_fake_push(vec![(500, None), (500, None), (201, None)]).await;
    let secret_name = "SUPER_SECRET_DEVICE_NAME_XYZ";
    let fail_id = svc
        .store
        .upsert_device(
            "u1",
            &s1,
            &format!("http://{fail_addr}/secret-path-token"),
            &p256dh_b64,
            &auth_b64,
            secret_name,
            &["novie-wrote".into()],
            now,
        )
        .unwrap();
    svc.process_job(
        Job {
            account: "u1".into(),
            kind: Kind::NovieWrote,
            at_ms: now + 10_000,
        },
        now + 10_000,
    )
    .await;
    assert_eq!(fail_seen.lock().unwrap().len(), 2);

    // Immediate retry (10 s later): failing device is in per-device backoff (NOT hammered again!).
    svc.process_job(
        Job {
            account: "u1".into(),
            kind: Kind::NovieWrote,
            at_ms: now + 20_000,
        },
        now + 20_000,
    )
    .await;
    assert_eq!(
        fail_seen.lock().unwrap().len(),
        2,
        "failing device must back off"
    );

    // After DEVICE_BACKOFF_INITIAL_MS (60 s), it retries and succeeds (cooldown was NOT burned!).
    svc.process_job(
        Job {
            account: "u1".into(),
            kind: Kind::NovieWrote,
            at_ms: now + 10_000 + DEVICE_BACKOFF_INITIAL_MS,
        },
        now + 10_000 + DEVICE_BACKOFF_INITIAL_MS,
    )
    .await;
    assert_eq!(
        fail_seen.lock().unwrap().len(),
        3,
        "must recover after per-device backoff"
    );
    let dev = svc
        .store
        .list_devices("u1", now + 80_000)
        .unwrap()
        .into_iter()
        .find(|d| d.id == fail_id)
        .unwrap();
    assert_eq!(dev.state, DeviceState::Ok);

    // Now that one push succeeded, cooldown suppresses the next notice 10 s later.
    svc.process_job(
        Job {
            account: "u1".into(),
            kind: Kind::NovieWrote,
            at_ms: now + 20_000 + DEVICE_BACKOFF_INITIAL_MS,
        },
        now + 20_000 + DEVICE_BACKOFF_INITIAL_MS,
    )
    .await;
    assert_eq!(
        fail_seen.lock().unwrap().len(),
        3,
        "cooldown must suppress after success"
    );

    // Every emitted log line contains only fixed format fields (no URL, path, or device name).
    let logs = svc.test_logs.lock().unwrap().clone();
    assert!(!logs.is_empty());
    for line in logs {
        assert!(
            line.starts_with("[notices] kind=novie-wrote outcome="),
            "bad log: {line}"
        );
        assert!(!line.contains("http"), "url leaked: {line}");
        assert!(!line.contains("secret-path-token"), "path leaked: {line}");
        assert!(!line.contains(secret_name), "device name leaked: {line}");
    }
}

#[tokio::test]
async fn push_status_codes_retry_and_delete_rules() {
    let dir = tempfile::tempdir().unwrap();
    let now = 1_700_000_000_000i64;
    let _db = fixture_db(dir.path(), now);
    let s1 = server_auth::js::digest("s1");
    let (_, _, _, p256dh_b64, auth_b64) = make_ua();
    let svc = Service::new_with_policy(
        Settings::for_test(VapidKey::generate(), "https://app.example"),
        dir.path(),
        Policy::for_test_loopback(),
        Duration::from_millis(5),
    )
    .unwrap();

    // 404 deletes subscription on attempt 1.
    let (a404, s404) = spawn_fake_push(vec![(404, None)]).await;
    let id404 = svc
        .store
        .upsert_device(
            "u1",
            &s1,
            &format!("http://{a404}/p"),
            &p256dh_b64,
            &auth_b64,
            "D404",
            &["novie-wrote".into()],
            now,
        )
        .unwrap();
    let d404 = svc
        .store
        .list_devices("u1", now)
        .unwrap()
        .into_iter()
        .find(|d| d.id == id404)
        .unwrap();
    assert_eq!(
        svc.send_to_device(&d404, Kind::Test, now).await,
        SendOutcome::Gone
    );
    assert_eq!(s404.lock().unwrap().len(), 1);
    assert!(!svc
        .store
        .list_devices("u1", now)
        .unwrap()
        .iter()
        .any(|d| d.id == id404));

    // 400 and 403 do NOT retry (1 attempt each).
    for status in [400u16, 403u16] {
        let (addr, seen) = spawn_fake_push(vec![(status, None), (201, None)]).await;
        let id = svc
            .store
            .upsert_device(
                "u1",
                &s1,
                &format!("http://{addr}/p"),
                &p256dh_b64,
                &auth_b64,
                "D4xx",
                &["novie-wrote".into()],
                now,
            )
            .unwrap();
        let d = svc
            .store
            .list_devices("u1", now)
            .unwrap()
            .into_iter()
            .find(|d| d.id == id)
            .unwrap();
        assert_eq!(
            svc.send_to_device(&d, Kind::Test, now).await,
            SendOutcome::Failed
        );
        assert_eq!(
            seen.lock().unwrap().len(),
            1,
            "status {status} must not retry"
        );
    }

    // 429 retries once (2 attempts).
    let (a429, s429) = spawn_fake_push(vec![(429, None), (201, None)]).await;
    let id429 = svc
        .store
        .upsert_device(
            "u1",
            &s1,
            &format!("http://{a429}/p"),
            &p256dh_b64,
            &auth_b64,
            "D429",
            &["novie-wrote".into()],
            now,
        )
        .unwrap();
    let d429 = svc
        .store
        .list_devices("u1", now)
        .unwrap()
        .into_iter()
        .find(|d| d.id == id429)
        .unwrap();
    assert_eq!(
        svc.send_to_device(&d429, Kind::Test, now).await,
        SendOutcome::Ok
    );
    assert_eq!(s429.lock().unwrap().len(), 2, "429 must retry once");
}

#[tokio::test]
async fn fresh_dir_does_not_create_cowork_db_and_features_uses_app_notices() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;

    // 1. Fresh empty dir: Store::ensure() MUST NOT create cowork.db.
    let empty_dir = tempfile::tempdir().unwrap();
    let key_path = empty_dir.path().join("vapid.key");
    ensure_key_file(&key_path).unwrap();
    let store = Store::new(empty_dir.path(), "fp".into());
    assert!(store.ensure().is_err());
    assert!(
        !server_store::db_path(empty_dir.path()).exists(),
        "notices must never create cowork.db"
    );

    // 2. Switched off with existing cowork.db: push_subscriptions table MUST NOT be created.
    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let db = fixture_db(dir.path(), now);
    db.execute(
        "UPDATE sessions SET csrf_hash = ?1 WHERE id_hash = ?2",
        rusqlite::params![
            server_auth::js::digest("csrf1"),
            server_auth::js::digest("s1")
        ],
    )
    .unwrap();
    let lookup_off = |k: &str| match k {
        "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
        "UI_DATA_DIR" => Some(dir.path().to_string_lossy().into_owned()),
        "NOEVIA_START_ID" => Some("11111111111111111111111111111111".into()),
        "PUBLIC_ORIGIN" => Some("https://noevia.example.test".into()),
        "TRUST_PROXY" => Some("true".into()),
        _ => None,
    };
    let _app_off = App::new(crate::config::Config::from_lookup(lookup_off).unwrap());
    let has_table: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='push_subscriptions')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        !has_table,
        "switched off must not create push_subscriptions"
    );

    // 3. config.notices is Some, but app.notices is None -> /api/features MUST omit `notices`.
    let lookup_on = |k: &str| match k {
        "NOEVIA_FEATURE_NOTICES" => Some("1".into()),
        "NOEVIA_NOTICES_KEY_FILE" => Some(key_path.to_string_lossy().into_owned()),
        "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
        "UI_DATA_DIR" => Some(dir.path().to_string_lossy().into_owned()),
        "NOEVIA_START_ID" => Some("11111111111111111111111111111111".into()),
        "PUBLIC_ORIGIN" => Some("https://noevia.example.test".into()),
        "TRUST_PROXY" => Some("true".into()),
        _ => None,
    };
    let mut app_disabled = App::new(crate::config::Config::from_lookup(lookup_on).unwrap());
    assert!(app_disabled.config.notices.is_some());
    assert!(app_disabled.notices.is_some());
    Arc::get_mut(&mut app_disabled).unwrap().notices = None;
    let _ctrl = register_features(&app_disabled);
    let conn = crate::serve::Conn {
        peer: "127.0.0.1:12345".parse().unwrap(),
        local: None,
    };
    let req = Request::get("/api/features")
        .header("origin", "https://noevia.example.test")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::empty())
        .unwrap();
    let res = crate::account_routes::serve(&app_disabled, conn, req, "/api/features".into()).await;
    assert_eq!(res.status(), StatusCode::OK);
    let j: serde_json::Value =
        serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(
        j["flags"].get(FLAG).is_none(),
        "/api/features must follow app.notices, not config.notices"
    );
}

fn made_up_device() -> Device {
    Device {
        id: "nd_1".into(),
        user_id: "u1".into(),
        session_hash: String::new(),
        endpoint: String::new(),
        p256dh: String::new(),
        auth: String::new(),
        name: "Phone".into(),
        kinds: Vec::new(),
        created_at: 0,
        state: DeviceState::Ok,
    }
}

/// Every word a notice can say. One more is a change that Security looks at.
#[test]
fn a_notice_says_one_of_five_fixed_words() {
    let source = include_str!("../notices.rs");
    let (_, rest) = source.split_once("pub enum Kind {").unwrap();
    let (list, _) = rest.split_once('}').unwrap();
    let words: Vec<&str> = list
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("//"))
        .collect();
    let want = [
        "NovieWrote,",
        "NewDevice,",
        "PasswordChanged,",
        "WrongTries,",
        "Test,",
    ];
    assert_eq!(words, want);
}

/// The notices have a way out of their own: whatever else is refused, they go, and they say the same to the byte.
#[tokio::test]
async fn the_notices_go_their_own_way_and_say_the_same_on_it() {
    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let _db = fixture_db(dir.path(), now);
    let (addr, seen) = spawn_fake_push(vec![(201, None)]).await;
    let named = Policy::for_test_named(Arc::new(FlipResolver {
        calls: Arc::new(AtomicUsize::new(0)),
        first: vec![addr],
        second: vec![addr],
    }));
    let svc = Service::new_with_policy(
        Settings::for_test(VapidKey::generate(), "https://app.example"),
        dir.path(),
        named,
        Duration::from_millis(5),
    )
    .unwrap();
    let (secret, ua_pub, ua_auth, p256dh, auth) = make_ua();
    let s1 = server_auth::js::digest("s1");
    let ep = format!("http://fcm.googleapis.com:{}/fcm/send/x", addr.port());
    let kinds = SUBSCRIBABLE.map(|k| k.as_str().to_owned());
    svc.store
        .upsert_device("u1", &s1, &ep, &p256dh, &auth, "Phone", &kinds, now)
        .unwrap();
    let device = svc.store.list_devices("u1", now).unwrap().remove(0);

    let bridge = Arc::new(crate::hermes_diary_bridge::BridgeState::new());
    bridge.test_set_tenant_taint_times_for_verification(
        dir.path(),
        "u1",
        now,
        now + crate::hermes_diary_bridge::MIN_TAINT_CLEAR_WAIT_MS,
    );
    let source = crate::egress::TaintSource::from_bridge(
        bridge,
        Some(dir.path().to_path_buf()),
        "default".into(),
        None,
        Vec::new(),
    );
    let locked = crate::egress::EgressContext::for_source(source, Some("u1".into()));
    let all = [
        (Kind::NovieWrote, r#"{"kind":"novie-wrote","v":1}"#),
        (Kind::NewDevice, r#"{"kind":"new-device","v":1}"#),
        (
            Kind::PasswordChanged,
            r#"{"kind":"password-changed","v":1}"#,
        ),
        (Kind::WrongTries, r#"{"kind":"wrong-tries","v":1}"#),
        (Kind::Test, r#"{"kind":"test","v":1}"#),
    ];
    let send_all = || async {
        for (kind, _) in all {
            let outcome = svc.send_to_device(&device, kind, now).await;
            assert_eq!(outcome, SendOutcome::Ok, "{}", kind.as_str());
        }
    };
    send_all().await;
    crate::egress::scope_context(locked.clone(), send_all()).await;
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2 * all.len());
        let (open, shut) = seen.split_at(all.len());
        for ((a, b), (kind, words)) in open.iter().zip(shut).zip(all) {
            assert_eq!(
                (&a.path, &a.headers),
                (&b.path, &b.headers),
                "{}",
                kind.as_str()
            );
            let mut names: Vec<&str> = b.headers.keys().map(String::as_str).collect();
            names.sort_unstable();
            let want = [
                "accept",
                "authorization",
                "content-encoding",
                "content-length",
                "content-type",
                "host",
                "topic",
                "ttl",
                "urgency",
                "user-agent",
            ];
            assert_eq!(names, want);
            for one in [a, b] {
                assert_eq!(one.body.len(), ENCRYPTED_BODY_BYTES);
                let said = decrypt_aes128gcm(&secret, &ua_pub, &ua_auth, &one.body).unwrap();
                assert_eq!(String::from_utf8(said).unwrap(), words);
            }
            // The salt and the key of the one message.
            assert_ne!(a.body, b.body);
        }
    }

    // Also from the door to the device, by itself.
    seen.lock().unwrap().clear();
    crate::egress::scope_context(locked.clone(), async {
        listen(&svc, vec![said(0, 0, 0), said(1, 1, 1)]).await;
        let job = Job {
            account: "u1".into(),
            kind: Kind::NovieWrote,
            at_ms: now,
        };
        svc.process_job(job, now).await;
    })
    .await;
    let mut went = topics(&seen);
    went.sort();
    assert_eq!(went, ["novie", "novie-2", "novie-3", "novie-4"]);

    // It is the notices' way and nobody else's: the same address is refused to every other client, and so is saving a device.
    let count = seen.lock().unwrap().len();
    crate::egress::scope_context(locked, async {
        let other = crate::egress::Client::builder()
            .dns_resolver(Arc::new(FlipResolver {
                calls: Arc::new(AtomicUsize::new(0)),
                first: vec![addr],
                second: vec![addr],
            }))
            .build()
            .unwrap();
        let refused = other.post(&ep).body("x").send().await.unwrap_err();
        assert!(crate::egress::is_diary_tainted_error(&refused));
        let ep = "https://fcm.googleapis.com/fcm/send/x";
        let saved = Policy::standard().check_for_save(ep).await;
        assert_eq!(saved.unwrap_err(), ResolveErr::Tainted);
        // With or without a network: never refused for that reason.
        let own = NoticePush::open(&Policy::standard(), ep).await;
        assert_ne!(own.err(), Some(ResolveErr::Tainted));
    })
    .await;
    assert_eq!(seen.lock().unwrap().len(), count);
    let after = svc.store.list_devices("u1", now).unwrap().remove(0);
    assert_eq!(after.state, DeviceState::Ok);
}

#[tokio::test]
async fn routes_enforce_non_session_cross_site_body_cap_test_limit_and_http_cleanup() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;

    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let db = fixture_db(dir.path(), now);
    let s1_hash = server_auth::js::digest("s1");
    let s2_hash = server_auth::js::digest("s2");
    for (sid, csrf) in [("s1", "csrf1"), ("s2", "csrf2"), ("s3", "csrf3")] {
        db.execute(
            "UPDATE sessions SET csrf_hash = ?1 WHERE id_hash = ?2",
            rusqlite::params![server_auth::js::digest(csrf), server_auth::js::digest(sid)],
        )
        .unwrap();
    }
    // Enable nativeClientAuth so an nva_ device token passes gate_current_blocking as
    // Credential::Device and directly exercises our Credential::Session guard.
    db.execute(
        "INSERT INTO settings(key,value) VALUES('feature:nativeClientAuth','true')",
        [],
    )
    .unwrap();
    let raw_dev_token = "nva_test_device_token_000000000000000000000";
    db.execute(
        "INSERT INTO device_grants(id,user_id,client_name,created_at,last_used_at,expires_at,ip,user_agent)
         VALUES('g2','u1','cli',?1,?1,?2,'127.0.0.1','test')",
        rusqlite::params![now, now + 3_600_000],
    )
    .unwrap();
    db.execute(
        "INSERT INTO device_tokens(token_hash,grant_id,kind,created_at,expires_at)
         VALUES(?1,'g2','access',?2,?3)",
        rusqlite::params![server_auth::js::digest(raw_dev_token), now, now + 3_600_000],
    )
    .unwrap();
    // Also insert a valid service token (nvs_...) for u1 (refused by gate_current_blocking too).
    let raw_service_token = "nvs_test_service_token_000000000000000000000";
    db.execute(
        "INSERT INTO device_grants(id,user_id,client_name,created_at,last_used_at,expires_at,ip,user_agent)
         VALUES('g1','u1','service:test:chat',?1,?1,?2,'127.0.0.1','test')",
        rusqlite::params![now, now + 3_600_000],
    )
    .unwrap();
    db.execute(
        "INSERT INTO device_tokens(token_hash,grant_id,kind,created_at,expires_at)
         VALUES(?1,'g1','access',?2,?3)",
        rusqlite::params![
            server_auth::js::digest(raw_service_token),
            now,
            now + 3_600_000
        ],
    )
    .unwrap();

    let key_path = dir.path().join("vapid.key");
    ensure_key_file(&key_path).unwrap();
    let lookup = |k: &str| match k {
        "NOEVIA_FEATURE_NOTICES" => Some("1".into()),
        "NOEVIA_NOTICES_KEY_FILE" => Some(key_path.to_string_lossy().into_owned()),
        "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
        "UI_DATA_DIR" => Some(dir.path().to_string_lossy().into_owned()),
        "NOEVIA_START_ID" => Some("11111111111111111111111111111111".into()),
        "PUBLIC_ORIGIN" => Some("https://noevia.example.test".into()),
        "TRUST_PROXY" => Some("true".into()),
        _ => None,
    };
    let mut app = App::new(crate::config::Config::from_lookup(lookup).unwrap());
    // Swap to loopback-only policy so `/test` and HTTP `409 too_many` never call any real push host.
    let loop_svc = Service::new_with_policy(
        app.config.notices.clone().unwrap(),
        dir.path(),
        Policy::for_test_loopback(),
        Duration::from_millis(5),
    )
    .unwrap();
    loop_svc.start();
    Arc::get_mut(&mut app).unwrap().notices = Some(loop_svc);
    let _ctrl = register_features(&app);
    let conn = crate::serve::Conn {
        peer: "127.0.0.1:12345".parse().unwrap(),
        local: None,
    };

    // 1. Both device bearer (nva_) and service bearer (nvs_) MUST be refused with 403.
    let dev_req = Request::get("/api/notices")
        .header("authorization", format!("Bearer {raw_dev_token}"))
        .body(Body::empty())
        .unwrap();
    let c = knock(&app, &dev_req).unwrap();
    let dev_res = serve(&app, c, dev_req).await;
    assert_eq!(dev_res.status(), StatusCode::FORBIDDEN);
    let dev_body: serde_json::Value =
        serde_json::from_slice(&dev_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(dev_body["error"], "Browser session required");

    let bearer_req = Request::get("/api/notices")
        .header("authorization", format!("Bearer {raw_service_token}"))
        .body(Body::empty())
        .unwrap();
    let c = knock(&app, &bearer_req).unwrap();
    assert_eq!(
        serve(&app, c, bearer_req).await.status(),
        StatusCode::FORBIDDEN
    );

    // 2. Cross-site and same-site GET reads MUST be refused with 403.
    for site in ["cross-site", "same-site"] {
        let req = Request::get("/api/notices")
            .header("sec-fetch-site", site)
            .header(
                "cookie",
                "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
            )
            .body(Body::empty())
            .unwrap();
        let c = knock(&app, &req).unwrap();
        assert_eq!(
            serve(&app, c, req).await.status(),
            StatusCode::FORBIDDEN,
            "Sec-Fetch-Site: {site}"
        );
    }

    // 3. Body > 16 KiB MUST return 413.
    let big = "a".repeat(MAX_BODY_BYTES + 128);
    let big_req = Request::post("/api/notices/devices")
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf1")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::from(big))
        .unwrap();
    let c = knock(&app, &big_req).unwrap();
    assert_eq!(
        serve(&app, c, big_req).await.status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );

    // 4. Without novie_tab (`offered` empty), /test returns 404 while own DELETE still returns 204.
    let (_, _, _, p256dh_b64, auth_b64) = make_ua();
    let dev_id = app
        .notices
        .as_ref()
        .unwrap()
        .store()
        .upsert_device(
            "u1",
            &s1_hash,
            "http://127.0.0.1:9/t0",
            &p256dh_b64,
            &auth_b64,
            "D0",
            &[],
            now,
        )
        .unwrap();
    let denied_test = Request::post(format!("/api/notices/devices/{dev_id}/test"))
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf1")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::empty())
        .unwrap();
    let c = knock(&app, &denied_test).unwrap();
    assert_eq!(
        serve(&app, c, denied_test).await.status(),
        StatusCode::NOT_FOUND
    );
    // 5. Own DELETE -> 204 (stays available even when `offered` is empty).
    let del_own = Request::delete(format!("/api/notices/devices/{dev_id}"))
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf1")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::empty())
        .unwrap();
    let c = knock(&app, &del_own).unwrap();
    assert_eq!(
        serve(&app, c, del_own).await.status(),
        StatusCode::NO_CONTENT
    );

    // 6. HTTP-level 409 too_many when 10 devices already exist for u1.
    for i in 0..MAX_DEVICES_PER_ACCOUNT {
        app.notices
            .as_ref()
            .unwrap()
            .store()
            .upsert_device(
                "u1",
                &s1_hash,
                &format!("http://127.0.0.1:9/cap{i}"),
                &p256dh_b64,
                &auth_b64,
                "C",
                &[],
                now,
            )
            .unwrap();
    }
    let cap_req = Request::post("/api/notices/devices")
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf1")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::from(
            serde_json::json!({
                "endpoint": "http://127.0.0.1:9/cap_overflow",
                "p256dh": p256dh_b64,
                "auth": auth_b64,
                "name": "Extra",
                "kinds": ["novie-wrote"]
            })
            .to_string(),
        ))
        .unwrap();
    // u1 has no novie_tab in this app, so register a device with novie_tab enabled on a second check:
    // here empty kinds -> 400; test 409 directly by checking app_cap with novie_tab.
    let c = knock(&app, &cap_req).unwrap();
    assert_eq!(
        serve(&app, c, cap_req).await.status(),
        StatusCode::BAD_REQUEST
    );
    let _ = app.notices.as_ref().unwrap().store().delete_by_user("u1");

    // 6b. Real HTTP 409 too_many with novie_tab configured for u1.
    let ssh_key = dir.path().join("door2.key");
    std::fs::write(&ssh_key, "-----BEGIN OPENSSH PRIVATE KEY-----\nmade up\n").unwrap();
    std::fs::set_permissions(&ssh_key, std::fs::Permissions::from_mode(0o400)).unwrap();
    let host_key = dir.path().join("door2.host");
    std::fs::write(
        &host_key,
        "novie-door ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMadeUpMadeUpMadeUpMadeUpMadeUpMadeUp00\n",
    )
    .unwrap();
    std::fs::set_permissions(&host_key, std::fs::Permissions::from_mode(0o444)).unwrap();
    let lookup_cap = |k: &str| match k {
        "NOEVIA_FEATURE_NOTICES" => Some("1".into()),
        "NOEVIA_NOTICES_KEY_FILE" => Some(key_path.to_string_lossy().into_owned()),
        "NOEVIA_NOVIE_TAB" => Some("1".into()),
        "NOEVIA_NOVIE_TAB_ACCOUNT" => Some("u1".into()),
        "NOEVIA_NOVIE_TAB_DOOR" => Some("novie@127.0.0.1:22".into()),
        "NOEVIA_NOVIE_TAB_KEY_FILE" => Some(ssh_key.to_string_lossy().into_owned()),
        "NOEVIA_NOVIE_TAB_HOST_KEY_FILE" => Some(host_key.to_string_lossy().into_owned()),
        "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
        "UI_DATA_DIR" => Some(dir.path().to_string_lossy().into_owned()),
        "NOEVIA_START_ID" => Some("11111111111111111111111111111111".into()),
        "PUBLIC_ORIGIN" => Some("https://noevia.example.test".into()),
        "TRUST_PROXY" => Some("true".into()),
        _ => None,
    };
    let mut app_cap = App::new(crate::config::Config::from_lookup(lookup_cap).unwrap());
    let cap_svc = Service::new_with_policy(
        app_cap.config.notices.clone().unwrap(),
        dir.path(),
        Policy::for_test_loopback(),
        Duration::from_millis(5),
    )
    .unwrap();
    cap_svc.start();
    Arc::get_mut(&mut app_cap).unwrap().notices = Some(cap_svc);
    // 6a. Test route with novie_tab enabled: 202 first time, 429 + Retry-After within 30 s, 404 foreign.
    let (fake_addr, fake_seen) = spawn_fake_push(vec![(201, None)]).await;
    let test_dev_id = app_cap
        .notices
        .as_ref()
        .unwrap()
        .store()
        .upsert_device(
            "u1",
            &s1_hash,
            &format!("http://{fake_addr}/t1"),
            &p256dh_b64,
            &auth_b64,
            "D1",
            &["novie-wrote".into()],
            now,
        )
        .unwrap();
    let test_req = |sid: &str, csrf: &str| {
        Request::post(format!("/api/notices/devices/{test_dev_id}/test"))
            .header("origin", "https://noevia.example.test")
            .header("x-csrf-token", csrf)
            .header(
                "cookie",
                format!("__Host-noevia_session={sid}; __Host-noevia_csrf={csrf}"),
            )
            .body(Body::empty())
            .unwrap()
    };
    let r1 = test_req("s1", "csrf1");
    let c = knock(&app_cap, &r1).unwrap();
    assert_eq!(serve(&app_cap, c, r1).await.status(), StatusCode::ACCEPTED);
    for _ in 0..50 {
        if !fake_seen.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(fake_seen.lock().unwrap().len(), 1);
    let r2 = test_req("s1", "csrf1");
    let c = knock(&app_cap, &r2).unwrap();
    let res2 = serve(&app_cap, c, r2).await;
    assert_eq!(res2.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(res2
        .headers()
        .get(axum::http::header::RETRY_AFTER)
        .is_some());
    let r3 = test_req("s3", "csrf3");
    let c = knock(&app_cap, &r3).unwrap();
    assert_eq!(serve(&app_cap, c, r3).await.status(), StatusCode::NOT_FOUND);
    let _ = app_cap
        .notices
        .as_ref()
        .unwrap()
        .store()
        .delete_by_user("u1");
    for i in 0..MAX_DEVICES_PER_ACCOUNT {
        app_cap
            .notices
            .as_ref()
            .unwrap()
            .store()
            .upsert_device(
                "u1",
                &s1_hash,
                &format!("http://127.0.0.1:9/c{i}"),
                &p256dh_b64,
                &auth_b64,
                "C",
                &["novie-wrote".into()],
                now,
            )
            .unwrap();
    }
    let req_409 = Request::post("/api/notices/devices")
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf1")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::from(
            serde_json::json!({
                "endpoint": "http://127.0.0.1:9/overflow",
                "p256dh": p256dh_b64,
                "auth": auth_b64,
                "name": "Extra",
                "kinds": ["novie-wrote"]
            })
            .to_string(),
        ))
        .unwrap();
    let c = knock(&app_cap, &req_409).unwrap();
    let res_409 = serve(&app_cap, c, req_409).await;
    assert_eq!(res_409.status(), StatusCode::CONFLICT);
    let j_409: serde_json::Value =
        serde_json::from_slice(&res_409.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(j_409["error"], "too_many");
    let _ = app_cap
        .notices
        .as_ref()
        .unwrap()
        .store()
        .delete_by_user("u1");

    // 7. HTTP-level DELETE /api/auth/sessions/:id cleanup hook.
    let d_s2 = app
        .notices
        .as_ref()
        .unwrap()
        .store()
        .upsert_device(
            "u1",
            &s2_hash,
            "http://127.0.0.1:9/s2",
            &p256dh_b64,
            &auth_b64,
            "S2",
            &[],
            now,
        )
        .unwrap();
    let del_sess = Request::delete(format!("/api/auth/sessions/{s2_hash}"))
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf1")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::empty())
        .unwrap();
    let del_sess_res = crate::account_routes::serve(
        &app,
        conn,
        del_sess,
        format!("/api/auth/sessions/{s2_hash}"),
    )
    .await;
    assert_eq!(del_sess_res.status(), StatusCode::OK);
    assert!(!app
        .notices
        .as_ref()
        .unwrap()
        .store()
        .list_devices("u1", now)
        .unwrap()
        .iter()
        .any(|d| d.id == d_s2));

    // 8. HTTP-level PUT /api/admin/users/u2/disabled cleanup hook.
    let s3_hash = server_auth::js::digest("s3");
    let d_u2 = app
        .notices
        .as_ref()
        .unwrap()
        .store()
        .upsert_device(
            "u2",
            &s3_hash,
            "http://127.0.0.1:9/u2",
            &p256dh_b64,
            &auth_b64,
            "U2",
            &[],
            now,
        )
        .unwrap();
    let disable_req = Request::put("/api/admin/users/u2/disabled")
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf1")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::from(r#"{"disabled":true}"#))
        .unwrap();
    let disable_res = crate::account_routes::serve(
        &app,
        conn,
        disable_req,
        "/api/admin/users/u2/disabled".into(),
    )
    .await;
    assert_eq!(disable_res.status(), StatusCode::OK);
    // Gone at once via eager cleanup hook (even before list_devices sweeps role='member').
    let left_u2: i64 = Connection::open(server_store::db_path(dir.path()))
        .unwrap()
        .query_row(
            "SELECT count(*) FROM push_subscriptions WHERE id = ?1",
            [&d_u2],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left_u2, 0);
    assert!(!app
        .notices
        .as_ref()
        .unwrap()
        .store()
        .list_devices("u2", now)
        .unwrap()
        .iter()
        .any(|d| d.id == d_u2));

    // 9. HTTP-level POST /api/auth/logout cleanup hook.
    let d_s1 = app
        .notices
        .as_ref()
        .unwrap()
        .store()
        .upsert_device(
            "u1",
            &s1_hash,
            "http://127.0.0.1:9/s1",
            &p256dh_b64,
            &auth_b64,
            "S1",
            &[],
            now,
        )
        .unwrap();
    let logout_req = Request::post("/api/auth/logout")
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf1")
        .header(
            "cookie",
            "__Host-noevia_session=s1; __Host-noevia_csrf=csrf1",
        )
        .body(Body::empty())
        .unwrap();
    let logout_res =
        crate::account_routes::serve(&app, conn, logout_req, "/api/auth/logout".into()).await;
    assert_eq!(logout_res.status(), StatusCode::OK);
    // Gone at once: `list_devices` below would tidy up by itself.
    let left: i64 = Connection::open(server_store::db_path(dir.path()))
        .unwrap()
        .query_row(
            "SELECT count(*) FROM push_subscriptions WHERE id = ?1",
            [&d_s1],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
    assert!(!app
        .notices
        .as_ref()
        .unwrap()
        .store()
        .list_devices("u1", now)
        .unwrap()
        .iter()
        .any(|d| d.id == d_s1));
}

// ---------------------------------------------------------------------------
// Alarms: a new device, a changed password, too many wrong tries
// ---------------------------------------------------------------------------

/// One device of `u1` that wants every kind, on a push service that takes everything.
async fn alarmed(dir: &Path, now: i64) -> (Arc<Service>, Arc<Mutex<Vec<CapturedReq>>>) {
    let s1 = server_auth::js::digest("s1");
    let (_, _, _, p256dh, auth) = make_ua();
    let svc = Service::new_with_policy(
        Settings::for_test(VapidKey::generate(), "https://app.example"),
        dir,
        Policy::for_test_loopback(),
        Duration::from_millis(5),
    )
    .unwrap();
    let (addr, seen) = spawn_fake_push(vec![(201, None)]).await;
    let kinds = SUBSCRIBABLE.map(|k| k.as_str().to_owned());
    let ep = format!("http://{addr}/push");
    svc.store
        .upsert_device("u1", &s1, &ep, &p256dh, &auth, "Phone", &kinds, now)
        .unwrap();
    (svc, seen)
}

fn topics(seen: &Mutex<Vec<CapturedReq>>) -> Vec<String> {
    let seen = seen.lock().unwrap();
    seen.iter().map(|r| r.headers["topic"].clone()).collect()
}

type Counts = [Option<u32>; 3];
const fn said(a: u32, b: u32, c: u32) -> Option<Counts> {
    Some([Some(a), Some(b), Some(c)])
}

/// Asks a made-up door that gives these counts one after the other, then nothing more, and sends once what is owed after that.
async fn listen(svc: &Arc<Service>, answers: Vec<Option<Counts>>) {
    let step = Arc::new(AtomicUsize::new(0));
    let (step_c, last) = (Arc::clone(&step), answers.len());
    let brief = Duration::from_millis(2);
    let listener = crate::egress::spawn_in_context(run_door_listener(
        Arc::clone(svc),
        "u1".into(),
        DoorTiming {
            wait: Duration::from_millis(100),
            backoff_initial: brief,
            backoff_max: brief,
            min_loop_gap: brief,
            none_recheck: brief,
            idle_recheck: brief,
        },
        move |_| {
            let n = step_c.fetch_add(1, Ordering::SeqCst);
            let (over, answer) = (n >= answers.len(), answers.get(n).copied().flatten());
            async move {
                if over {
                    std::future::pending::<()>().await;
                }
                answer
                    .map(|counts| (None, None, counts))
                    .ok_or(crate::novie_tab::door::Refusal::Lost)
            }
        },
    ));
    for _ in 0..500 {
        if step.load(Ordering::SeqCst) > last {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(step.load(Ordering::SeqCst) > last, "the door was asked");
    listener.abort();
    let _ = listener.await;
    svc.pay_owed(&mut Pauses::new()).await;
}

/// The same store in a server that has just started.
fn restarted(svc: &Arc<Service>, dir: &Path) -> Arc<Service> {
    Service::new_with_policy(
        svc.settings.clone(),
        dir,
        Policy::for_test_loopback(),
        Duration::from_millis(5),
    )
    .unwrap()
}

#[tokio::test]
async fn a_count_that_changes_is_one_alarm_and_nothing_else_is() {
    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let _db = fixture_db(dir.path(), now);
    let (svc, seen) = alarmed(dir.path(), now).await;
    // The first answer is no news, however large. The same again isn't either; nor is a line that breaks.
    listen(
        &svc,
        vec![said(4, 2, 1), said(4, 2, 1), None, said(4, 2, 1)],
    )
    .await;
    assert_eq!(topics(&seen), Vec::<String>::new());
    listen(&svc, vec![said(5, 2, 1), said(5, 2, 1)]).await;
    assert_eq!(topics(&seen), ["novie-2"]);
    listen(&svc, vec![said(5, 3, 2)]).await;
    assert_eq!(topics(&seen).len(), 3);
    // Left out is not 0: nothing is told, and nothing is told again when it is back.
    let less = Some([None, Some(3), None]);
    listen(&svc, vec![less, said(5, 3, 2), Some([None; 3])]).await;
    assert_eq!(topics(&seen).len(), 3);
    // Her door counts anew: 0 is no news, the first one after it is, whether the 0 was said or not.
    listen(&svc, vec![said(0, 3, 2), said(1, 3, 2)]).await;
    assert_eq!(topics(&seen).len(), 4);
    listen(&svc, vec![said(7, 3, 2), less, said(1, 3, 2)]).await;
    assert_eq!(
        topics(&seen).len(),
        5,
        "7 and then 1 are one notice while both are owed"
    );
    assert_eq!(topics(&seen)[3..], ["novie-2", "novie-2"]);
}

#[tokio::test]
async fn what_happened_while_the_server_was_down_is_told_and_with_nobody_listening_not() {
    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let _db = fixture_db(dir.path(), now);
    let (svc, seen) = alarmed(dir.path(), now).await;
    listen(&svc, vec![said(1, 0, 0)]).await;
    let again = restarted(&svc, dir.path());
    listen(&again, vec![said(2, 0, 0)]).await;
    assert_eq!(topics(&seen), ["novie-2"]);
    // Switched off everywhere: the counts go with the last device.
    again.store.delete_by_user("u1").unwrap();
    let idle = crate::egress::spawn_in_context(run_door_listener(
        Arc::clone(&again),
        "u1".into(),
        DoorTiming {
            idle_recheck: Duration::from_millis(2),
            ..DoorTiming::default()
        },
        |_| async { Err(crate::novie_tab::door::Refusal::Lost) },
    ));
    tokio::time::sleep(Duration::from_millis(200)).await;
    idle.abort();
    let _ = idle.await;
    assert_eq!(again.store.count("u1", [Some(7); 3], now), Ok(false));
}

/// A device of `u1` that wants every kind, at this push service.
fn device_at(svc: &Service, addr: SocketAddr, now: i64) -> String {
    let (_, _, _, p256dh, auth) = make_ua();
    let kinds = SUBSCRIBABLE.map(|k| k.as_str().to_owned());
    let s1 = server_auth::js::digest("s1");
    let ep = format!("http://{addr}/push");
    svc.store
        .upsert_device("u1", &s1, &ep, &p256dh, &auth, "Phone", &kinds, now)
        .unwrap()
}

#[tokio::test]
async fn an_alarm_stays_owed_until_each_device_has_it_over_a_restart_and_then_no_longer() {
    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let _db = fixture_db(dir.path(), now);
    let (svc, good) = alarmed(dir.path(), now).await;
    // A second device whose push service is away: two tries now, two after the restart, then it takes it.
    let away = vec![(503, None); 4]
        .into_iter()
        .chain([(201, None)])
        .collect();
    let (addr, bad) = spawn_fake_push(away).await;
    device_at(&svc, addr, now);
    svc.store.count("u1", [Some(1); 3], now).unwrap();
    assert_eq!(svc.store.count("u1", [Some(2), None, None], now), Ok(true));
    let mut pauses = Pauses::new();
    let wait = svc.pay_owed(&mut pauses).await;
    assert_eq!((topics(&good).len(), topics(&bad).len()), (1, 2));
    assert!(wait <= Duration::from_millis(5) * OWED_FIRST, "{wait:?}");
    // Not before the pause is over.
    svc.pay_owed(&mut pauses).await;
    assert_eq!((topics(&good).len(), topics(&bad).len()), (1, 2));
    let again = restarted(&svc, dir.path());
    again.pay_owed(&mut Pauses::new()).await;
    assert_eq!((topics(&good).len(), topics(&bad).len()), (1, 4));
    again.pay_owed(&mut Pauses::new()).await;
    assert_eq!((topics(&good).len(), topics(&bad).len()), (1, 5));
    assert!(again.store.owed(now).unwrap().is_empty());
    again.pay_owed(&mut Pauses::new()).await;
    assert_eq!(
        (topics(&good).len(), topics(&bad).len()),
        (1, 5),
        "none twice"
    );
}

#[tokio::test]
async fn what_is_owed_goes_out_by_itself_and_is_tried_again_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let _db = fixture_db(dir.path(), now);
    let (svc, good) = alarmed(dir.path(), now).await;
    let (addr, late) = spawn_fake_push(vec![(503, None), (503, None), (201, None)]).await;
    device_at(&svc, addr, now);
    svc.store.count("u1", [Some(1); 3], now).unwrap();
    let paying = crate::egress::spawn_in_context(Arc::clone(&svc).run_owed());
    svc.store.count("u1", [Some(2), None, None], now).unwrap();
    svc.owed.notify_one();
    for _ in 0..500 {
        if svc.store.owed(now).unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    paying.abort();
    assert_eq!((topics(&good).len(), topics(&late).len()), (1, 3));
}

#[tokio::test]
async fn a_newer_alarm_is_not_crossed_off_with_the_one_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let _db = fixture_db(dir.path(), now);
    let (svc, _) = alarmed(dir.path(), now).await;
    svc.store.count("u1", [Some(1); 3], now).unwrap();
    svc.store.count("u1", [Some(2), None, None], now).unwrap();
    let id = svc.store.owed(now).unwrap()[0].device.id.clone();
    svc.store.count("u1", [Some(3), None, None], now).unwrap();
    svc.store.settle(&id, "new-device", 2).unwrap();
    let left: Vec<u32> = svc
        .store
        .owed(now)
        .unwrap()
        .iter()
        .map(|o| o.count)
        .collect();
    assert_eq!(left, [3]);
    // And with the device goes what is owed to it.
    svc.store.delete_by_id(&id).unwrap();
    assert!(svc.store.owed(now).unwrap().is_empty());
}

#[tokio::test]
async fn an_alarm_comes_also_while_he_is_here_and_to_a_device_that_failed() {
    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let _db = fixture_db(dir.path(), now);
    let (svc, seen) = alarmed(dir.path(), now).await;
    let id = svc.store.list_devices("u1", now).unwrap()[0].id.clone();
    svc.mark_here("u1", Kind::NovieWrote, now);
    svc.record_device_failure(&id, now);
    let wrote = |at_ms| Job {
        account: "u1".into(),
        kind: Kind::NovieWrote,
        at_ms,
    };
    svc.process_job(wrote(now), now).await;
    svc.store.count("u1", [Some(1); 3], now).unwrap();
    svc.store.count("u1", [Some(2), None, None], now).unwrap();
    svc.pay_owed(&mut Pauses::new()).await;
    assert_eq!(topics(&seen), ["novie-2"]);
    // And it doesn't use up the notice for what she writes.
    let later = now + QUIET_AFTER_HERE_MS + 1;
    svc.process_job(wrote(later), later).await;
    assert_eq!(topics(&seen), ["novie-2", "novie"]);
}

#[tokio::test]
async fn one_slow_device_does_not_hold_the_others_up() {
    let dir = tempfile::tempdir().unwrap();
    let now = identity::now_ms();
    let _db = fixture_db(dir.path(), now);
    let (svc, good) = alarmed(dir.path(), now).await;
    // It takes the line and never answers, and it is asked first.
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    device_at(&svc, silent.local_addr().unwrap(), now - 10);
    svc.store.count("u1", [Some(1); 3], now).unwrap();
    svc.store.count("u1", [Some(2), None, None], now).unwrap();
    let job = Job {
        account: "u1".into(),
        kind: Kind::NovieWrote,
        at_ms: now,
    };
    let (a, b) = (Arc::clone(&svc), Arc::clone(&svc));
    let both = [
        crate::egress::spawn_in_context(async move { a.process_job(job, now).await }),
        crate::egress::spawn_in_context(async move {
            b.pay_owed(&mut Pauses::new()).await;
        }),
    ];
    for _ in 0..200 {
        if topics(&good).len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(topics(&good).len(), 2);
    assert!(both.iter().all(|t| !t.is_finished()));
    for t in both {
        t.abort();
    }
}

#[test]
fn a_session_is_known_by_the_cookie_of_this_install() {
    let of = |cookie: &str, old_names: bool| {
        let creds = Creds::from_headers("POST", [("cookie", cookie.as_bytes())]);
        session_of(&creds, old_names)
    };
    let s1 = Some(server_auth::js::digest("s1"));
    assert_eq!(of("__Host-noevia_session=s1", false), s1);
    assert_eq!(of("__Host-noevia_session=s1", true), s1);
    assert_eq!(of("cowork_session=s1", true), s1);
    assert_eq!(of("cowork_session=s1", false), None);
    assert_eq!(of("__Host-noevia_session=", true), None);
    assert_eq!(of("theme=dark", true), None);
}

#[test]
fn register_rate_limit_caps_at_ten_per_minute() {
    let dir = tempfile::tempdir().unwrap();
    let now = 1_700_000_000_000i64;
    let _db = fixture_db(dir.path(), now);
    let svc = Service::new_with_policy(
        Settings::for_test(VapidKey::generate(), "https://app.example"),
        dir.path(),
        Policy::for_test_loopback(),
        Duration::from_millis(5),
    )
    .unwrap();
    for _ in 0..REGISTER_RATE_LIMIT {
        assert!(svc.charge_register("u1", now).is_ok());
    }
    let err = svc.charge_register("u1", now + 1_000).unwrap_err();
    assert!((1..=60).contains(&err));
    // Separate user is unaffected.
    assert!(svc.charge_register("u2", now + 1_000).is_ok());
    // Window reset after 60 s.
    assert!(svc.charge_register("u1", now + REGISTER_RATE_WINDOW_MS).is_ok());
}
