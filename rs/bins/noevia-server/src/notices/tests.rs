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
use super::endpoint::{audience_of, Policy, ALLOWED_HOSTS};
use super::store::{DeviceState, Store, StoreErr, MAX_DEVICES_PER_ACCOUNT};
use super::*;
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

fn make_ua() -> (SecretKey, [u8; PUBLIC_KEY_BYTES], [u8; AUTH_BYTES], String, String) {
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
    assert_eq!(as_secret.public_key().to_encoded_point(false).as_bytes(), as_pub.as_slice());
    assert_eq!(ua_secret.public_key().to_encoded_point(false).as_bytes(), ua_pub.as_slice());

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
    assert_eq!(lengths[0], lengths[1]);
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
    let first_fp = VapidKey::load_from_file(&p).unwrap().fingerprint().to_owned();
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

    // Loose permissions refused.
    let loose = dir.path().join("loose.key");
    assert_eq!(ensure_key_file(&loose).unwrap(), Ensured::Created);
    std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(VapidKey::load_from_file(&loose).is_err());

    // Settings off by default and fail closed on bad value.
    assert!(Settings::read(|_| None, Some(dir.path())).unwrap().is_none());
    let env_bad = HashMap::from([(ENABLE_ENV, "true")]);
    assert!(Settings::read(|k| env_bad.get(k).map(|s| s.to_string()), Some(dir.path())).is_err());
}

// ---------------------------------------------------------------------------
// Endpoint allowlist, DNS pinning (rebinding), and zero redirects
// ---------------------------------------------------------------------------

#[test]
fn endpoint_allowlist_accepts_only_apple_and_fcm() {
    assert_eq!(ALLOWED_HOSTS, ["web.push.apple.com", "fcm.googleapis.com"]);
    let policy = Policy::standard();
    for good in [
        "https://web.push.apple.com/QHb3m...",
        "https://web.push.apple.com:443/abc",
        "https://fcm.googleapis.com/fcm/send/abc",
    ] {
        assert!(policy.parse(good).is_ok(), "should accept {good}");
    }
    for bad in [
        "http://web.push.apple.com/abc",
        "https://web.push.apple.com:8443/abc",
        "https://sub.web.push.apple.com/abc",
        "https://api.push.apple.com/abc",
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
    let url = mixed.parse("https://fcm.googleapis.com/fcm/send/x").unwrap();
    assert!(mixed.resolve_checked(&url).await.is_err());

    // Private-only must be refused.
    let priv_policy = Policy::with_resolver(Arc::new(FlipResolver {
        calls: Arc::new(AtomicUsize::new(0)),
        first: vec![private_ip],
        second: vec![private_ip],
    }));
    assert!(priv_policy.resolve_checked(&url).await.is_err());

    // Rebinding test: resolver flips to 127.0.0.1 on lookup #2; our pinned client must only
    // look up ONCE and pin to lookup #1's checked address.
    let calls = Arc::new(AtomicUsize::new(0));
    let rebind = Policy::with_resolver(Arc::new(FlipResolver {
        calls: Arc::clone(&calls),
        first: vec![public_ip],
        second: vec![private_ip],
    }));
    let checked = rebind.resolve_checked(&url).await.unwrap();
    assert_eq!(checked, vec![public_ip]);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Build pinned client; sending triggers the pinned resolver, NEVER FlipResolver again.
    let client = rebind.client_pinned("fcm.googleapis.com", &checked).unwrap();
    // Connection to 93.184.216.34:443 fails or times out, or is refused in sandbox; either way,
    // FlipResolver must STILL have been called only ONCE!
    let _ = tokio::time::timeout(
        Duration::from_millis(150),
        client.post(url.as_str()).send(),
    )
    .await;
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
        .query_row("SELECT max(version) FROM schema_migrations", [], |r| r.get(0))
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
            .upsert_device("u1", &s1, &ep, &p256dh, &auth, "Dev", &kinds, now + i as i64)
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
    let older_writer = server_store::Writer::open(dir.path(), server_store::RustAuth::owned()).unwrap();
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

    // Re-add on u2, then rotate VAPID key -> all subscriptions wiped.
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
    assert!(rotated.list_devices("u2", now).unwrap().is_empty());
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
        assert_eq!(reqs[0].headers.get("content-encoding").map(String::as_str), Some("aes128gcm"));
        assert_eq!(reqs[0].headers.get("ttl").map(String::as_str), Some("86400"));
        assert_eq!(reqs[0].headers.get("topic").map(String::as_str), Some("novie"));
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
    assert_eq!(ok_seen.lock().unwrap().len(), 1, "here must stay quiet 60 s");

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

    let (tx, rx) = tokio::sync::mpsc::channel(QUEUE_CAPACITY);
    let mut svc_mut = Service {
        settings: svc.settings.clone(),
        store: svc.store.clone(),
        policy: svc.policy.clone(),
        presence: Mutex::new(Presence::default()),
        queue_tx: tx,
        queue_rx: Mutex::new(None),
        wake_door: Arc::clone(&svc.wake_door),
        retry_delay: Duration::from_millis(5),
    };
    let _ = &mut svc_mut;
    let svc = Arc::new(svc_mut);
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
                after_log
                    .lock()
                    .unwrap()
                    .push(after.map(String::from));
                let i = step_c.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(5)).await;
                in_f.fetch_sub(1, Ordering::SeqCst);
                match i {
                    // First answer after start: mark "1" -> MUST NOT send notice.
                    0 => Ok((Some(Id::try_from("1".to_owned()).unwrap()), Some(identity::now_ms()))),
                    // Same mark heartbeat: MUST NOT send notice (and step 0 must not have sent).
                    1 => {
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        assert_eq!(
                            push_check.lock().unwrap().len(),
                            0,
                            "initial mark must never send a notice"
                        );
                        Ok((Some(Id::try_from("1".to_owned()).unwrap()), Some(identity::now_ms())))
                    }
                    // Door error: triggers backoff, must not panic or spam.
                    2 => Err(Refusal::Lost),
                    // New mark "2": MUST send exactly 1 notice!
                    3 => Ok((Some(Id::try_from("2".to_owned()).unwrap()), Some(identity::now_ms()))),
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
        if push_seen.lock().unwrap().len() >= 1 && step.load(Ordering::SeqCst) >= 4 {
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
    use crate::novie_tab::door::{Event, Lines};
    let line = br#"{"v":1,"id":"req-1","n":0,"event":"news","mark":"42","at":"2026-12-25T18:00:00Z"}
"#;
    let mut lines = Lines::new(&line[..], "req-1".into());
    let ev = match lines.next(Duration::from_secs(1)).await {
        Ok(ev) => ev,
        Err(why) => panic!("expected Event::News, got error {}", why.word()),
    };
    assert!(ev.for_page().is_none(), "news must never be forwarded to a browser");
    match ev {
        Event::News { mark, at } => {
            assert_eq!(mark.map(String::from).as_deref(), Some("42"));
            assert!(at.and_then(|t| t.timestamp_ms()).is_some());
        }
        _ => panic!("expected Event::News"),
    }
}

#[test]
fn decode_helpers_reject_bad_inputs() {
    assert!(decode_p256dh("not-base64!").is_err());
    assert!(decode_p256dh(&URL_SAFE_NO_PAD.encode([0x04u8; 64])).is_err());
    assert!(decode_p256dh(&URL_SAFE_NO_PAD.encode([0x02u8; 65])).is_err());
    assert!(decode_auth("short").is_err());
    let (_, pub_bytes, auth, p_b64, a_b64) = make_ua();
    assert_eq!(decode_p256dh(&p_b64).unwrap(), pub_bytes);
    assert_eq!(decode_auth(&a_b64).unwrap(), auth);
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
                server_account::feature_context::startup::initialize(
                    tx,
                    &facts,
                    identity::now_ms(),
                )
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

    // 1. Switched off: knock returns None and /api/features omits `notices`.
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
    let req_off = Request::get("/api/notices").body(Body::empty()).unwrap();
    assert!(knock(&app_off, &req_off).is_none());

    let feat_req = Request::get("/api/features")
        .header("origin", "https://noevia.example.test")
        .header("cookie", "cowork_session=s1; cowork_csrf=csrf1")
        .body(Body::empty())
        .unwrap();
    let conn = crate::serve::Conn {
        peer: "127.0.0.1:12345".parse().unwrap(),
        local: None,
    };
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
        .header("cookie", "cowork_session=s1; cowork_csrf=csrf1")
        .body(Body::empty())
        .unwrap();
    let feat_res_on =
        crate::account_routes::serve(&app_on, conn, feat_req_on, "/api/features".into()).await;
    let feat_json_on: serde_json::Value =
        serde_json::from_slice(&feat_res_on.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    assert_eq!(feat_json_on["flags"][FLAG], true);

    // Non-owner account u2 sees empty kinds and cannot subscribe to novie-wrote.
    let get_u2 = Request::get("/api/notices")
        .header("cookie", "cowork_session=s3; cowork_csrf=csrf3")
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
        .header("cookie", "cowork_session=s3; cowork_csrf=csrf3")
        .body(Body::from(bad_kind_body.clone()))
        .unwrap();
    let c = knock(&app_on, &post_u2).unwrap();
    assert_eq!(serve(&app_on, c, post_u2).await.status(), StatusCode::BAD_REQUEST);

    // Missing CSRF or foreign Origin refused.
    let no_csrf = Request::post("/api/notices/devices")
        .header("origin", "https://noevia.example.test")
        .header("cookie", "cowork_session=s1; cowork_csrf=csrf1")
        .body(Body::from(bad_kind_body.clone()))
        .unwrap();
    let c = knock(&app_on, &no_csrf).unwrap();
    assert_eq!(serve(&app_on, c, no_csrf).await.status(), StatusCode::FORBIDDEN);

    let bad_origin = Request::post("/api/notices/devices")
        .header("origin", "https://evil.example")
        .header("x-csrf-token", "csrf1")
        .header("cookie", "cowork_session=s1; cowork_csrf=csrf1")
        .body(Body::from(bad_kind_body))
        .unwrap();
    let c = knock(&app_on, &bad_origin).unwrap();
    assert_eq!(serve(&app_on, c, bad_origin).await.status(), StatusCode::FORBIDDEN);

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
            .header("cookie", "cowork_session=s1; cowork_csrf=csrf1")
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
            .header("cookie", format!("cowork_session={sid}; cowork_csrf={csrf}"))
            .body(Body::empty())
            .unwrap();
        let c = knock(&app_on, &req).unwrap();
        let res = serve(&app_on, c, req).await;
        assert_eq!(res.status(), StatusCode::OK);
        let j: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(j["kinds"], serde_json::json!(["novie-wrote"]));
        assert_eq!(j["devices"][0]["id"], dev_id);
        assert_eq!(j["devices"][0]["this"], expect_this);
    }

    // u2 cannot delete u1's device.
    let del_u2 = Request::delete(format!("/api/notices/devices/{dev_id}"))
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf3")
        .header("cookie", "cowork_session=s3; cowork_csrf=csrf3")
        .body(Body::empty())
        .unwrap();
    let c = knock(&app_on, &del_u2).unwrap();
    assert_eq!(serve(&app_on, c, del_u2).await.status(), StatusCode::NOT_FOUND);

    // u1 POST /here -> 204.
    let here_req = Request::post("/api/notices/here")
        .header("origin", "https://noevia.example.test")
        .header("x-csrf-token", "csrf1")
        .header("cookie", "cowork_session=s1; cowork_csrf=csrf1")
        .body(Body::from(r#"{"kind":"novie-wrote"}"#))
        .unwrap();
    let c = knock(&app_on, &here_req).unwrap();
    assert_eq!(serve(&app_on, c, here_req).await.status(), StatusCode::NO_CONTENT);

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
