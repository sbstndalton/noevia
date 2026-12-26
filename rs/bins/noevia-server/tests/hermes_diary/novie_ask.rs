//! End-to-end tests for "Novie asks a bigger model" (src/novie_ask.rs).
//! Everything is made up: synthetic TLS, synthetic Ed25519 key (bytes 0..32), fake provider, no network calls.

use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ed25519_dalek::{Signer as _, SigningKey};
use noevia_server::novie_ask::{
    self,
    provider::{Outcome, Readiness},
    types::AskProviderId,
    FakePlan,
};
use noevia_server::novie_door::{self, sign::words};
use std::os::unix::fs::PermissionsExt as _;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use tokio::sync::Notify;
use tokio_rustls::client::TlsStream;

const V1: &str = "/api/novie/v1";
const ASK_PAGE: &str = "/api/novie-door/ask";
const ASKS_PAGE: &str = "/api/novie-door/asks";
const DOOR_PAGE: &str = "/api/novie-door";
const TOKEN: &str = "nvs_qa-novie-ask-0001";
const TOKEN_ID: &str = "adadadadadadadadadadadadadadadad";
const DIARY_TOKEN_ID: &str = "bdbdbdbdbdbdbdbdbdbdbdbdbdbdbdbd";

fn pem(kind: &str, der: &[u8]) -> String {
    format!(
        "-----BEGIN {kind}-----\n{}\n-----END {kind}-----\n",
        STANDARD.encode(der)
    )
}

fn pen(first: u8) -> SigningKey {
    let mut seed = [0u8; 32];
    for (i, b) in seed.iter_mut().enumerate() {
        *b = first + i as u8;
    }
    SigningKey::from_bytes(&seed)
}

fn put(dir: &Path, name: &str, text: &str, mode: u32) -> String {
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path.display().to_string()
}

fn base_env(dir: &Path, ask_on: bool) -> Vec<(&'static str, String)> {
    let mut spki = vec![
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];
    spki.extend_from_slice(pen(0).verifying_key().as_bytes());
    let cert = include_bytes!("../fixtures/synthetic-tls/leaf.der");
    let key = include_bytes!("../fixtures/synthetic-tls/leaf.key.der");
    let mut env = vec![
        (novie_door::ENABLE_ENV, "1".into()),
        (novie_door::ACCOUNT_ENV, OWNER_A.into()),
        (novie_door::BIND_ENV, "127.0.0.1:8098".into()),
        (novie_door::CLIENT_ENV, "127.0.0.1".into()),
        (
            novie_door::CERT_FILE_ENV,
            put(dir, "door.crt", &pem("CERTIFICATE", cert), 0o444),
        ),
        (
            novie_door::KEY_FILE_ENV,
            put(dir, "door.key", &pem("PRIVATE KEY", key), 0o400),
        ),
        (
            novie_door::HER_KEY_FILE_ENV,
            put(dir, "her.pem", &pem("PUBLIC KEY", &spki), 0o444),
        ),
    ];
    if ask_on {
        env.push((novie_ask::ENABLE_ENV, "1".into()));
    }
    env
}

fn now_s() -> i64 {
    now_ms() / 1000
}

fn nonce() -> String {
    static N: AtomicU64 = AtomicU64::new(100);
    format!("{:032x}", N.fetch_add(1, Ordering::SeqCst))
}

fn clean_chat_id(mins_ago: i64, n: u32) -> String {
    format!("api_{}_{n:08x}", now_s() - mins_ago * 60)
}

fn write_clean_chat_record(dir: &Path, uid: &str, marked_minutes_ago: i64) {
    let then = now_ms() - marked_minutes_ago * 60_000;
    let file = dir.join("users").join(uid).join("hermes-diary-chats.json");
    let v = json!({
        "version": 1,
        "runningSinceMs": then,
        "markedUntilMs": then,
        "lastReadAtMs": 0,
        "writtenAtMs": now_ms(),
        "chats": {}
    });
    write_0600(&file, v.to_string().as_bytes());
}

fn write_taint_file(dir: &Path, uid: &str, account_tainted: bool, tokens: Value) {
    let file = dir.join("users").join(uid).join("hermes-diary-tainted.json");
    let now = now_ms();
    let v = json!({
        "version": 4,
        "tainted": account_tainted,
        "firstTaintedAtMs": if account_tainted { now } else { 0 },
        "lastReadAtMs": if account_tainted { now } else { 0 },
        "minClearAtMs": if account_tainted { now + DAY_MS } else { 0 },
        "accountTaint": {
            "tainted": account_tainted,
            "firstTaintedAtMs": if account_tainted { now } else { 0 },
            "lastReadAtMs": if account_tainted { now } else { 0 },
            "minClearAtMs": if account_tainted { now + DAY_MS } else { 0 }
        },
        "tokens": tokens,
        "sessionLineages": {}
    });
    write_0600(&file, v.to_string().as_bytes());
}

fn seed_secrets(dir: &Path) {
    std::fs::write(dir.join("secrets.key"), [0x42u8; 32]).unwrap();
}

fn seed_door_token(dir: &Path) {
    let db = Connection::open(server_store::db_path(dir)).unwrap();
    let n = now_ms();
    db.execute(
        "INSERT OR IGNORE INTO device_grants VALUES(?1,?2,'service:novie-door:workspace:novie',?3,?3,?4,'127.0.0.1','svc')",
        (TOKEN_ID, OWNER_A, n, n + DAY_MS),
    )
    .unwrap();
    db.execute(
        "INSERT OR IGNORE INTO device_tokens VALUES(?1,?2,'access',?3,?4,NULL,NULL)",
        (sha256_hex(TOKEN), TOKEN_ID, n, n + DAY_MS),
    )
    .unwrap();
}

struct AskHarness {
    b: Booted,
    at: SocketAddr,
    _stop: tokio::sync::watch::Sender<bool>,
}

async fn boot_ask(dir: &Path, ask_on: bool) -> AskHarness {
    seed(dir);
    seed_secrets(dir);
    seed_door_token(dir);
    write_clean_chat_record(dir, OWNER_A, 600);
    let env = base_env(dir, ask_on);
    let b = boot_inner(dir, Some("token"), None, true, None, &env).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let (stop, rx) = tokio::sync::watch::channel(false);
    tokio::spawn(novie_door::run(Arc::clone(&b.app), listener, rx));
    let h = AskHarness {
        b,
        at,
        _stop: stop,
    };
    let r = h.his("POST", DOOR_PAGE, &json!({"on": true}).to_string()).await;
    assert_eq!(r.status, 200, "{}", r.body);
    h
}

impl AskHarness {
    async fn line(&self) -> TlsStream<TcpStream> {
        use tokio_rustls::rustls::{crypto::ring, pki_types, ClientConfig, RootCertStore};
        let mut roots = RootCertStore::empty();
        let ca = include_bytes!("../fixtures/synthetic-tls/ca.der");
        roots
            .add(pki_types::CertificateDer::from(ca.to_vec()))
            .unwrap();
        let config = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let stream = TcpStream::connect(self.at).await.unwrap();
        let name = pki_types::ServerName::try_from("127.0.0.1").unwrap();
        tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(name, stream)
            .await
            .unwrap()
    }

    async fn door_call(&self, method: &str, path: &str, body: &str) -> Reply {
        let target = format!("{V1}{path}");
        let time = now_s().to_string();
        let nc = nonce();
        let text = words(method, &target, body.as_bytes(), &time, &nc);
        let sig = STANDARD.encode(pen(0).sign(text.as_bytes()).to_bytes());
        let mut raw = format!(
            "{method} {target} HTTP/1.1\r\nHost: door\r\nAuthorization: Bearer {TOKEN}\r\nX-Novie-Time: {time}\r\nX-Novie-Nonce: {nc}\r\nX-Novie-Signature: {sig}\r\n"
        );
        if !body.is_empty() {
            raw.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            ));
        }
        raw.push_str("\r\n");
        raw.push_str(body);
        let mut s = self.line().await;
        s.write_all(raw.as_bytes()).await.unwrap();
        s.flush().await.unwrap();
        let mut all = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = s.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            all.extend_from_slice(&buf[..n]);
            if let Some(pos) = all.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&all[..pos]);
                let len: usize = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                if all.len() >= pos + 4 + len {
                    break;
                }
            }
        }
        let pos = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&all[..pos]);
        let status: u16 = head
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let body = String::from_utf8_lossy(&all[pos + 4..]).into_owned();
        Reply {
            status,
            headers: Vec::new(),
            body,
        }
    }

    async fn his(&self, method: &str, path: &str, body: &str) -> Reply {
        let h = cookie_hdrs(self.b.public_addr, COOKIE_A);
        send(self.b.public_addr, method, path, &h, body).await
    }

    async fn switch_provider(&self, id: &str, on: bool) -> Reply {
        self.his("POST", ASK_PAGE, &json!({"provider": id, "on": on}).to_string())
            .await
    }

    fn set_ok_fake(&self, answer: &'static str) {
        novie_ask::testing::set_fake(
            &self.b.app,
            Arc::new(move |_, _, _| FakePlan {
                readiness: Readiness::Ready,
                delay: Duration::from_millis(10),
                outcome: Outcome::Done {
                    text: answer.to_owned(),
                    cut: false,
                    warning_reset: None,
                },
                on_cancel: None,
            }),
        );
    }

    async fn post_ask(&self, model: &str, q: &str, chats: &[&str], turn: &str, way: &str) -> Reply {
        let body = json!({
            "question": q,
            "model": model,
            "chats": chats,
            "turn": turn,
            "way": way,
        })
        .to_string();
        self.door_call("POST", "/ask", &body).await
    }
}

#[tokio::test]
async fn test_vector_and_both_allowed_pairs() {
    // Exact test vector from BIGGER-MODEL-BUILD.md section 1.
    let body = br#"{"question":"Why does a lighthouse lamp turn? Two sentences, please.","model":"claude","chats":["api_1798099000_0a1b2c3d","api_1798090000_4e5f6a7b"],"turn":"his","way":"noevia"}"#;
    assert_eq!(body.len(), 177);
    let msg = words(
        "POST",
        "/api/novie/v1/ask",
        body,
        "1798100060",
        "a0b1c2d3e4f5061728394a5b6c7d8e9f",
    );
    assert_eq!(
        sha256_hex(&msg),
        "156580bfc7433d8444429732a985bc9cdfd3f29301bf6688736511a95649b428"
    );
    let sig = STANDARD.encode(pen(0).sign(msg.as_bytes()).to_bytes());
    assert_eq!(
        sig,
        "xsJCrcqEHJq+orTJcIL6mUMNRpWktCPNFHebfB7OPoVh0EYqZgqNPKzcXjqrcuA2B6hWk7aUpL33Qz9eZQ0ICg=="
    );

    let d = tempfile::tempdir().unwrap();
    let h = boot_ask(d.path(), true).await;
    h.set_ok_fake("Because the beam sweeps.");
    assert_eq!(h.switch_provider("claude", true).await.status, 200);
    let c = clean_chat_id(10, 1);

    // Pair 1: his + noevia
    let r1 = h.post_ask("claude", "Why turn?", &[&c], "his", "noevia").await;
    assert_eq!(r1.status, 202, "{}", r1.body);
    let id1 = r1.json()["id"].as_str().unwrap().to_owned();
    let p1 = h.door_call("GET", &format!("/ask/{id1}"), "").await;
    assert_eq!(p1.status, 200, "{}", p1.body);
    assert_eq!(p1.json()["state"], "done");
    assert_eq!(p1.json()["by"], "foreign");
    assert_eq!(p1.json()["text"], "Because the beam sweeps.");

    // Pair 2: own + beat (Dec 25)
    let r2 = h.post_ask("claude", "Check status?", &[&c], "own", "beat").await;
    assert_eq!(r2.status, 202, "{}", r2.body);
    let id2 = r2.json()["id"].as_str().unwrap().to_owned();
    let p2 = h.door_call("GET", &format!("/ask/{id2}"), "").await;
    assert_eq!(p2.status, 200, "{}", p2.body);
    assert_eq!(p2.json()["state"], "done");
}

#[tokio::test]
async fn missing_or_mismatched_turn_and_way_are_refused() {
    let d = tempfile::tempdir().unwrap();
    let h = boot_ask(d.path(), true).await;
    h.set_ok_fake("ok");
    assert_eq!(h.switch_provider("claude", true).await.status, 200);
    let c = clean_chat_id(10, 1);

    // t3 and app refused with ask_way (403)
    for way in ["t3", "app"] {
        for turn in ["his", "own"] {
            let r = h.post_ask("claude", "q", &[&c], turn, way).await;
            assert_eq!(r.status, 403, "{turn}/{way}: {}", r.body);
            assert_eq!(r.json()["error"], "ask_way");
        }
    }
    // mismatched pairs refused with ask_bad (400)
    for (turn, way) in [("his", "beat"), ("own", "noevia"), ("bot", "beat")] {
        let r = h.post_ask("claude", "q", &[&c], turn, way).await;
        assert_eq!(r.status, 400, "{turn}/{way}: {}", r.body);
        assert_eq!(r.json()["error"], "ask_bad");
    }
    // missing turn refused with ask_bad (400)
    let missing_turn = json!({"question": "q", "model": "claude", "chats": [c], "way": "noevia"}).to_string();
    let r = h.door_call("POST", "/ask", &missing_turn).await;
    assert_eq!(r.status, 400);
    assert_eq!(r.json()["error"], "ask_bad");
    assert!(novie_ask::testing::fake_seen(&h.b.app).is_empty());
}

#[tokio::test]
async fn a_marked_unknown_or_missing_chat_and_parent_are_refused_before_dns() {
    let d = tempfile::tempdir().unwrap();
    let h = boot_ask(d.path(), true).await;
    h.set_ok_fake("ok");
    assert_eq!(h.switch_provider("claude", true).await.status, 200);

    let clean = clean_chat_id(10, 1);
    let old_marked = clean_chat_id(900, 2); // before record began -> marked
    let parent_marked = clean_chat_id(800, 3);

    // unknown word
    let r = h.post_ask("claude", "q", &[&clean, "unknown"], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (403, Some("ask_diary")));

    // over 32 chats
    let many: Vec<String> = (0..33).map(|i| clean_chat_id(10, i + 10)).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    let r = h.post_ask("claude", "q", &refs, "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (403, Some("ask_diary")));

    // marked chat itself
    let r = h.post_ask("claude", "q", &[&old_marked], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (403, Some("ask_diary")));

    // marked parent
    let r = h.post_ask("claude", "q", &[&clean, &parent_marked], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (403, Some("ask_diary")));

    // corrupt record fails closed to ask_diary
    let rec = d.path().join("users").join(OWNER_A).join("hermes-diary-chats.json");
    std::fs::write(&rec, "{broken").unwrap();
    let r = h.post_ask("claude", "q", &[&clean], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (403, Some("ask_diary")));

    // No provider was ever contacted.
    assert!(novie_ask::testing::fake_seen(&h.b.app).is_empty());
}

#[tokio::test]
async fn the_account_mark_refuses_and_another_tokens_mark_does_not() {
    let d = tempfile::tempdir().unwrap();
    let h = boot_ask(d.path(), true).await;
    h.set_ok_fake("allowed");
    assert_eq!(h.switch_provider("claude", true).await.status, 200);
    let c = clean_chat_id(10, 1);

    // Another token (her Diary token) is tainted: ask-bigger STILL works under the door token.
    write_taint_file(
        d.path(),
        OWNER_A,
        false,
        json!({
            DIARY_TOKEN_ID: {
                "tainted": true,
                "firstTaintedAtMs": now_ms(),
                "lastReadAtMs": now_ms(),
                "minClearAtMs": now_ms() + DAY_MS
            }
        }),
    );
    let r = h.post_ask("claude", "q1", &[&c], "his", "noevia").await;
    assert_eq!(r.status, 202, "{}", r.body);
    let id1 = r.json()["id"].as_str().unwrap().to_owned();
    let _ = h.door_call("GET", &format!("/ask/{id1}"), "").await;

    // The door's own token is tainted: refused with ask_diary_account.
    write_taint_file(
        d.path(),
        OWNER_A,
        false,
        json!({
            TOKEN_ID: {
                "tainted": true,
                "firstTaintedAtMs": now_ms(),
                "lastReadAtMs": now_ms(),
                "minClearAtMs": now_ms() + DAY_MS
            }
        }),
    );
    let r = h.post_ask("claude", "q2", &[&c], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (403, Some("ask_diary_account")));

    // Whole account taint: refused with ask_diary_account.
    write_taint_file(d.path(), OWNER_A, true, json!({}));
    let r = h.post_ask("claude", "q3", &[&c], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (403, Some("ask_diary_account")));
}

#[tokio::test]
async fn an_unreadable_counter_refuses() {
    let d = tempfile::tempdir().unwrap();
    let h = boot_ask(d.path(), true).await;
    h.set_ok_fake("ok");
    assert_eq!(h.switch_provider("claude", true).await.status, 200);
    let c = clean_chat_id(10, 1);

    // Corrupt counter file fails closed.
    let counter = d.path().join("users").join(OWNER_A).join("novie-ask-count.json");
    std::fs::write(&counter, "{not-json").unwrap();
    let r = h.post_ask("claude", "q", &[&c], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (503, Some("ask_unavailable")));

    // Deleting counter file after switch-on also fails closed (never resets to 0).
    std::fs::remove_file(&counter).unwrap();
    let r = h.post_ask("claude", "q", &[&c], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (503, Some("ask_unavailable")));
    assert!(novie_ask::testing::fake_seen(&h.b.app).is_empty());
}

#[tokio::test]
async fn one_question_at_a_time_and_stop_and_preempt_and_his_turn_ending() {
    let d = tempfile::tempdir().unwrap();
    let h = boot_ask(d.path(), true).await;
    assert_eq!(h.switch_provider("claude", true).await.status, 200);
    let c = clean_chat_id(10, 1);

    let cancelled = Arc::new(Notify::new());
    let c_clone = Arc::clone(&cancelled);
    novie_ask::testing::set_fake(
        &h.b.app,
        Arc::new(move |_, _, _| FakePlan {
            readiness: Readiness::Ready,
            delay: Duration::from_secs(30),
            outcome: Outcome::Done {
                text: "late".to_owned(),
                cut: false,
                warning_reset: None,
            },
            on_cancel: Some(Arc::clone(&c_clone)),
        }),
    );

    // One question at a time.
    let r1 = h.post_ask("claude", "slow1", &[&c], "his", "noevia").await;
    assert_eq!(r1.status, 202);
    let id1 = r1.json()["id"].as_str().unwrap().to_owned();
    let r2 = h.post_ask("claude", "slow2", &[&c], "his", "noevia").await;
    assert_eq!((r2.status, r2.json()["error"].as_str()), (409, Some("ask_busy")));

    // Stop button ends it at once.
    let stop = h.his("POST", &format!("{ASKS_PAGE}/{id1}/stop"), "").await;
    assert_eq!(stop.status, 202);
    let p1 = h.door_call("GET", &format!("/ask/{id1}"), "").await;
    assert_eq!(p1.json()["state"], "failed");
    assert_eq!(p1.json()["error"], "ask_stopped");

    // Preemption: owner's turn cancels hers with ask_gave_way.
    let r3 = h.post_ask("claude", "slow3", &[&c], "own", "beat").await;
    assert_eq!(r3.status, 202);
    let id3 = r3.json()["id"].as_str().unwrap().to_owned();
    let guard = novie_ask::preempt_for_owner_turn(&h.b.app, OWNER_A).await;
    let p3 = h.door_call("GET", &format!("/ask/{id3}"), "").await;
    assert_eq!(p3.json()["error"], "ask_gave_way");
    drop(guard);

    // her_turn_ending stops a `his` question, NOT an `own` question.
    let his_turn = novie_ask::begin_his_novie_turn(&h.b.app);
    let r4 = h.post_ask("claude", "his-q", &[&c], "his", "noevia").await;
    assert_eq!(r4.status, 202);
    let id4 = r4.json()["id"].as_str().unwrap().to_owned();
    drop(his_turn);
    let p4 = h.door_call("GET", &format!("/ask/{id4}"), "").await;
    assert_eq!(p4.json()["error"], "ask_stopped");

    h.set_ok_fake("own-ok");
    let his_turn2 = novie_ask::begin_his_novie_turn(&h.b.app);
    let r5 = h.post_ask("claude", "own-q", &[&c], "own", "beat").await;
    assert_eq!(r5.status, 202);
    let id5 = r5.json()["id"].as_str().unwrap().to_owned();
    drop(his_turn2);
    let p5 = h.door_call("GET", &format!("/ask/{id5}"), "").await;
    assert_eq!(p5.json()["state"], "done");
}

#[tokio::test]
async fn only_his_browser_flips_audit_delete_keeps_counters_and_sealed_everywhere() {
    let d = tempfile::tempdir().unwrap();
    let h = boot_ask(d.path(), true).await;
    const Q_MARK: &str = "qa-question-secret-9911";
    const A_MARK: &str = "qa-answer-secret-8822";
    h.set_ok_fake(A_MARK);

    // Non-browser callers cannot reach /api/novie-door/ask.
    let svc_hdrs = vec![("authorization".to_owned(), format!("Bearer {TOKEN}"))];
    assert_eq!(send(h.b.public_addr, "GET", ASK_PAGE, &svc_hdrs, "").await.status, 404);
    assert_eq!(
        send(h.b.public_addr, "POST", ASK_PAGE, &svc_hdrs, r#"{"provider":"claude","on":true}"#)
            .await
            .status,
        404
    );

    // Flip on and verify audit event has no text.
    assert_eq!(h.switch_provider("claude", true).await.status, 200);
    let c = clean_chat_id(10, 1);
    let r = h.post_ask("claude", Q_MARK, &[&c], "his", "noevia").await;
    assert_eq!(r.status, 202);
    let id = r.json()["id"].as_str().unwrap().to_owned();
    let p = h.door_call("GET", &format!("/ask/{id}"), "").await;
    assert_eq!(p.json()["text"], A_MARK);

    // only_the_question_reaches_the_program: byte-for-byte match.
    let seen = novie_ask::testing::fake_seen(&h.b.app);
    assert_eq!(seen, vec![(AskProviderId::Claude, Q_MARK.to_owned())]);

    // the_answer_is_written_nowhere_else: scan data dir (sealed file is encrypted, no plaintext).
    fn scan(dir: &Path, needle: &[u8], found: &mut Vec<String>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    scan(&p, needle, found);
                } else if let Ok(bytes) = std::fs::read(&p) {
                    if bytes.windows(needle.len()).any(|w| w == needle) {
                        found.push(p.display().to_string());
                    }
                }
            }
        }
    }
    let mut hits = Vec::new();
    scan(d.path(), A_MARK.as_bytes(), &mut hits);
    assert!(hits.is_empty(), "answer leaked in plaintext: {hits:?}");
    let mut q_hits = Vec::new();
    scan(d.path(), Q_MARK.as_bytes(), &mut q_hits);
    assert!(q_hits.is_empty(), "question leaked in plaintext: {q_hits:?}");

    // deleting_the_list_keeps_the_counters
    let del = h.his("DELETE", &format!("{ASKS_PAGE}/{id}"), "").await;
    assert_eq!(del.status, 204);
    let state = h.his("GET", ASK_PAGE, "").await.json();
    assert_eq!(state["used"]["hour"], 1);
    assert_eq!(state["used"]["day"], 1);

    // Check audit events recorded switch on.
    let db = Connection::open(server_store::db_path(d.path())).unwrap();
    let count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM audit_events WHERE action='novie_ask.switch'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn old_runner_refusal_switches_off_and_three_failures_pause() {
    let d = tempfile::tempdir().unwrap();
    let h = boot_ask(d.path(), true).await;
    let c = clean_chat_id(10, 1);

    // Old runner (unpinned) -> ask_not_ready (409).
    assert_eq!(h.switch_provider("claude", true).await.status, 200);
    novie_ask::testing::set_readiness(&h.b.app, Some(Readiness::WrongVersion));
    let r = h.post_ask("claude", "q", &[&c], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (409, Some("ask_not_ready")));
    novie_ask::testing::set_readiness(&h.b.app, Some(Readiness::Ready));

    // Refusal switches off immediately with zero retries.
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_bg = Arc::clone(&calls);
    novie_ask::testing::set_fake(
        &h.b.app,
        Arc::new(move |_, _, _| {
            calls_bg.fetch_add(1, Ordering::SeqCst);
            FakePlan {
                readiness: Readiness::Ready,
                delay: Duration::from_millis(5),
                outcome: Outcome::Refused,
                on_cancel: None,
            }
        }),
    );
    let r = h.post_ask("claude", "q", &[&c], "his", "noevia").await;
    assert_eq!(r.status, 202);
    let id = r.json()["id"].as_str().unwrap().to_owned();
    let p = h.door_call("GET", &format!("/ask/{id}"), "").await;
    assert_eq!(p.json()["error"], "ask_switched_off");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let r2 = h.post_ask("claude", "q2", &[&c], "his", "noevia").await;
    assert_eq!((r2.status, r2.json()["error"].as_str()), (403, Some("ask_off")));

    // Three failures in a row pause the provider.
    assert_eq!(h.switch_provider("chatgpt", true).await.status, 200);
    novie_ask::testing::set_fake(
        &h.b.app,
        Arc::new(|_, _, _| FakePlan {
            readiness: Readiness::Ready,
            delay: Duration::from_millis(5),
            outcome: Outcome::Failed,
            on_cancel: None,
        }),
    );
    for i in 0..3 {
        let r = h.post_ask("chatgpt", "fail", &[&c], "own", "beat").await;
        assert_eq!(r.status, 202, "try {i}: {}", r.body);
        let id = r.json()["id"].as_str().unwrap().to_owned();
        let p = h.door_call("GET", &format!("/ask/{id}"), "").await;
        if i < 2 {
            assert_eq!(p.json()["error"], "ask_failed");
        } else {
            assert_eq!(p.json()["error"], "ask_paused");
        }
    }
    let blocked = h.post_ask("chatgpt", "after", &[&c], "own", "beat").await;
    assert_eq!((blocked.status, blocked.json()["error"].as_str()), (429, Some("ask_paused")));
}

#[tokio::test]
async fn off_by_default_when_env_unset() {
    let d = tempfile::tempdir().unwrap();
    let h = boot_ask(d.path(), false).await;
    assert_eq!(h.his("GET", ASK_PAGE, "").await.status, 404);
    let r = h.door_call("GET", "/ask", "").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (404, Some("missing")));
}

/// Security (Dec 25, 2026): missing, empty, half-written or unreadable chat record refuses everything.
/// Deleting the record can never make a chat askable.
#[tokio::test]
async fn missing_empty_or_half_written_record_refuses_everything() {
    let d = tempfile::tempdir().unwrap();
    let h = boot_ask(d.path(), true).await;
    h.set_ok_fake("should-not-run");
    assert_eq!(h.switch_provider("claude", true).await.status, 200);
    let c = clean_chat_id(10, 1);
    let rec = d.path().join("users").join(OWNER_A).join("hermes-diary-chats.json");

    // First verify the baseline chat is askable with a valid record.
    let ok = h.post_ask("claude", "baseline", &[&c], "his", "noevia").await;
    assert_eq!(ok.status, 202, "{}", ok.body);
    let id = ok.json()["id"].as_str().unwrap().to_owned();
    let _ = h.door_call("GET", &format!("/ask/{id}"), "").await;
    novie_ask::testing::clear_fake_seen(&h.b.app);

    // 1. Deleted (missing) record -> ask_diary.
    std::fs::remove_file(&rec).unwrap();
    let r = h.post_ask("claude", "missing", &[&c], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (403, Some("ask_diary")));

    // 2. Empty record -> ask_diary.
    std::fs::write(&rec, "").unwrap();
    let r = h.post_ask("claude", "empty", &[&c], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (403, Some("ask_diary")));

    // 3. Half-written record -> ask_diary.
    std::fs::write(&rec, r#"{"version":1,"runningSince"#).unwrap();
    let r = h.post_ask("claude", "half", &[&c], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (403, Some("ask_diary")));

    // 4. Unreadable (bad mode 0644 refused by sealed reader) -> ask_diary.
    write_clean_chat_record(d.path(), OWNER_A, 600);
    std::fs::set_permissions(&rec, std::fs::Permissions::from_mode(0o644)).unwrap();
    let r = h.post_ask("claude", "badmode", &[&c], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (403, Some("ask_diary")));

    assert!(novie_ask::testing::fake_seen(&h.b.app).is_empty());
}

/// Security (Dec 25, 2026): a restore script puts made-up data back WITH an older clean chat record
/// inside it, then runs deploy/backups/drop-diary-chat-record.sh AT THE END. Asking about an old
/// chat from before the restore must be refused with ask_diary.
#[tokio::test]
async fn after_restore_an_old_chat_is_refused_with_ask_diary() {
    let d = tempfile::tempdir().unwrap();
    let backup = tempfile::tempdir().unwrap();
    let h = boot_ask(d.path(), true).await;
    h.set_ok_fake("should-not-run");
    assert_eq!(h.switch_provider("claude", true).await.status, 200);

    // Made-up backup holds an OLDER clean record (from 10 hours ago) and an old chat (9 hours ago).
    let backup_user = backup.path().join("users").join(OWNER_A);
    std::fs::create_dir_all(&backup_user).unwrap();
    write_clean_chat_record(backup.path(), OWNER_A, 600);
    let old_chat = clean_chat_id(540, 7);

    // Restore puts the backup's data (including the older clean record) into UI_DATA_DIR...
    let drop_script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../deploy/backups/drop-diary-chat-record.sh");
    let live_user = d.path().join("users").join(OWNER_A);
    let copy_data = || {
        std::fs::copy(
            backup_user.join("hermes-diary-chats.json"),
            live_user.join("hermes-diary-chats.json"),
        )
        .unwrap();
    };
    let run_drop = || {
        let out = std::process::Command::new("bash")
            .arg(&drop_script)
            .arg(d.path())
            .output()
            .unwrap();
        assert!(out.status.success(), "drop script failed: {:?}", out);
    };

    // ...and runs the shared drop step AT THE END (after the data is back).
    copy_data();
    run_drop();

    let r = h.post_ask("claude", "old-after-restore", &[&old_chat], "his", "noevia").await;
    assert_eq!((r.status, r.json()["error"].as_str()), (403, Some("ask_diary")));
    assert!(novie_ask::testing::fake_seen(&h.b.app).is_empty());
}
