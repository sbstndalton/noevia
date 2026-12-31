//! Integration tests for `GET /api/novie-tab/screen-card` and `memory_percent` (`hub/lanes/novie/SCREEN-CARD.md`).
//! Uses a made-up door script and a made-up loopback TLS picture server (never touches anything real or any VNC port).

use super::*;
use futures_util::{SinkExt, StreamExt};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::sync::Arc;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

const CERT: &[u8] = include_bytes!("../../../../crates/screen-view/tests/fixtures/screen.der");
const KEY: &[u8] = include_bytes!("../../../../crates/screen-view/tests/fixtures/screen.key.der");
const OPENING: &[u8] = b"RFB 003.008\n\x01\x01";
const PICTURE: &[u8] = b"\0\0\0\0CARD-MARKER-PIC";

struct FakeScreen {
    at: SocketAddr,
    pin: String,
    calls: Arc<std::sync::Mutex<usize>>,
    heard: Arc<std::sync::Mutex<Vec<u8>>>,
}

async fn fake_screen() -> FakeScreen {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let pin = {
        use sha2::{Digest, Sha256};
        Sha256::digest(CERT)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let calls = Arc::new(std::sync::Mutex::new(0));
    let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(CERT)],
            PrivateKeyDer::from(PrivatePkcs8KeyDer::from(KEY)),
        )
        .unwrap();
    let tls = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
    let out = FakeScreen {
        at,
        pin,
        calls: Arc::clone(&calls),
        heard: Arc::clone(&heard),
    };
    tokio::spawn(async move {
        while let Ok((mut io, _)) = listener.accept().await {
            *calls.lock().unwrap() += 1;
            let tls = tls.clone();
            let heard = Arc::clone(&heard);
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let _ = io.write_all(b"RFB 003.008\n").await;
                let _ = io.read_exact(&mut [0u8; 12]).await;
                let _ = io.write_all(&[1, 19]).await;
                let _ = io.read_u8().await;
                let _ = io.write_u16(2).await;
                let _ = io.read_u16().await;
                let _ = io.write_all(&[0, 1]).await;
                let _ = io.write_u32(261).await;
                let _ = io.read_u32().await;
                let _ = io.write_u8(1).await;
                let Ok(mut io) = tls.accept(io).await else { return };
                let _ = io.write_all(&[7u8; 16]).await;
                let _ = io.flush().await;
                let _ = io.read_exact(&mut [0u8; 16]).await;
                let _ = io.write_u32(0).await;
                let _ = io.flush().await;
                let _ = io.read_u8().await;
                let _ = io.write_all(&[0, 64, 0, 48]).await;
                let _ = io.write_all(&[0u8; 16]).await;
                let _ = io.write_u32(4).await;
                let _ = io.write_all(b"card").await;
                let _ = io.write_all(PICTURE).await;
                let _ = io.flush().await;
                let mut buf = [0u8; 512];
                while let Ok(n) = io.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    heard.lock().unwrap().extend_from_slice(&buf[..n]);
                }
            });
        }
    });
    out
}

/// Tiny script-backed door whose `status` response is read from `state.json` on each call.
struct ScriptDoor {
    dir: tempfile::TempDir,
    state_file: PathBuf,
}

impl ScriptDoor {
    fn open(initial: Value) -> ScriptDoor {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let state_file = dir.path().join("state.json");
        std::fs::write(&state_file, serde_json::to_string(&initial).unwrap()).unwrap();
        let node = std::env::var_os("PATH")
            .and_then(|p| {
                std::env::split_paths(&p)
                    .map(|d| d.join("node"))
                    .find(|f| f.exists())
            })
            .expect("these tests need node");
        let script = dir.path().join("door.cjs");
        std::fs::write(
            &script,
            r#"
'use strict';
const fs = require('node:fs');
const stateFile = process.argv[2];
let raw = '';
process.stdin.on('data', (d) => { raw += d; });
process.stdin.on('end', () => {
  const req = JSON.parse(raw.trim());
  const st = JSON.parse(fs.readFileSync(stateFile, 'utf8'));
  const reply = (n, obj) => process.stdout.write(JSON.stringify({ v: 1, id: req.id, n, ...obj }) + '\n');
  const finish = (ev) => { reply(0, ev); reply(1, { event: 'end' }); };
  if (req.do === 'unlock' && req.step === 'lock') return finish({ event: 'locked' });
  if (req.do === 'status') {
    if (st.die) process.exit(1);
    if (st.delay_ms) { setTimeout(() => finish(st.event), st.delay_ms); return; }
    if (st.by_own) {
      const ev = st.by_own[req.own || '__none__'] || { event: 'state', unlocked: true };
      return finish(ev);
    }
    return finish(st.event);
  }
  return finish({ event: 'error', code: 'bad_request', retry_after: null });
});
"#,
        )
        .unwrap();
        write(
            &bin.join("ssh"),
            &format!("#!/bin/sh\nexec {} {} {}\n", node.display(), script.display(), state_file.display()),
            0o700,
        );
        write(
            &dir.path().join("key"),
            "-----BEGIN OPENSSH PRIVATE KEY-----\nmade up\n",
            0o400,
        );
        write(
            &dir.path().join("host"),
            &format!("novie-door ssh-ed25519 {}\n", "MadeUp".repeat(11)),
            0o444,
        );
        ScriptDoor { dir, state_file }
    }

    fn set(&self, next: Value) {
        std::fs::write(&self.state_file, serde_json::to_string(&next).unwrap()).unwrap();
    }
}

fn card_env(data: &Path, door: &ScriptDoor, screen: &FakeScreen) -> HashMap<&'static str, String> {
    let pw = data.join("screen-pw");
    std::fs::write(&pw, "MARKERpw").unwrap();
    std::fs::set_permissions(&pw, std::fs::Permissions::from_mode(0o400)).unwrap();
    let path = format!(
        "{}:{}",
        door.dir.path().join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".into()),
        ("UI_PORT", "1".into()),
        ("UI_DATA_DIR", data.display().to_string()),
        ("NOEVIA_WEB_DIST", data.join("dist").display().to_string()),
        ("PUBLIC_ORIGIN", OURS.into()),
        ("PATH", path),
        ("NOEVIA_NOVIE_TAB", "1".into()),
        ("NOEVIA_NOVIE_TAB_ACCOUNT", A.into()),
        ("NOEVIA_NOVIE_TAB_DOOR", "novie@127.0.0.1:22".into()),
        ("NOEVIA_NOVIE_TAB_KEY_FILE", door.dir.path().join("key").display().to_string()),
        ("NOEVIA_NOVIE_TAB_HOST_KEY_FILE", door.dir.path().join("host").display().to_string()),
        ("NOEVIA_NOVIE_SCREEN", "1".into()),
        ("NOEVIA_NOVIE_SCREEN_ACCOUNT", A.into()),
        ("NOEVIA_NOVIE_SCREEN_TARGET", screen.at.to_string()),
        ("NOEVIA_NOVIE_SCREEN_CERT_SHA256", screen.pin.clone()),
        ("NOEVIA_NOVIE_SCREEN_PASSWORD_FILE", pw.display().to_string()),
    ])
}

fn seal_for(session_token: &str) -> String {
    use sha2::{Digest, Sha256};
    let id_hash = hex(session_token);
    let digest = Sha256::digest(format!("novie-tab\0{id_hash}").as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn cookie_with_pass(session: &str, pass: &str) -> String {
    format!("cowork_session={session}; cowork_csrf=csrf; noevia_novie_pass={}.{pass}", seal_for(session))
}

async fn open_card_ws(
    at: SocketAddr,
    path: &str,
    cookie: &str,
) -> (u16, Option<WebSocketStream<TcpStream>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut io = TcpStream::connect(at).await.unwrap();
    let req = format!(
        "GET {path} HTTP/1.1\r\nhost: 127.0.0.1:18021\r\norigin: {OURS}\r\nsec-fetch-site: same-origin\r\ncookie: {cookie}\r\nconnection: Upgrade\r\nupgrade: websocket\r\nsec-websocket-version: 13\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    io.write_all(req.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if io.read_exact(&mut b).await.is_err() {
            break;
        }
        head.push(b[0]);
    }
    let text = String::from_utf8_lossy(&head);
    let status: u16 = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    if status == 101 {
        let ws = WebSocketStream::from_raw_socket(io, Role::Client, None).await;
        (101, Some(ws))
    } else {
        (status, None)
    }
}

async fn status_get(at: SocketAddr, cookie: &str) -> Value {
    let client = TcpStream::connect(at).await.unwrap();
    let io = hyper_util::rt::TokioIo::new(client);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io).await.unwrap();
    tokio::spawn(async move { let _ = conn.await; });
    let req = Request::builder()
        .uri("/api/novie-tab/status")
        .header("host", "127.0.0.1:18021")
        .header("origin", OURS)
        .header("sec-fetch-site", "same-origin")
        .header("cookie", cookie)
        .body(Full::new(Bytes::new()))
        .unwrap();
    let res = sender.send_request(req).await.unwrap();
    assert_eq!(res.status(), 200);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

async fn wait_close(ws: &mut WebSocketStream<TcpStream>, limit: Duration) -> (u16, String) {
    tokio::time::timeout(limit, async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Close(Some(f)))) => return (u16::from(f.code), f.reason.to_string()),
                Some(Ok(Message::Close(None))) | None => return (u16::from(CloseCode::Normal), String::new()),
                Some(Ok(_)) => continue,
                Some(Err(_)) => return (u16::from(CloseCode::Abnormal), String::new()),
            }
        }
    })
    .await
    .expect("screen card must close promptly")
}

#[tokio::test]
async fn card_status_fields_and_uniform_refusals() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let screen = fake_screen().await;
    let door = ScriptDoor::open(json!({"event": {"event": "state", "unlocked": false, "screen": {"shown": true}, "memory_percent": 42}}));
    let at = front_of(card_env(data.path(), &door, &screen)).await;
    let cookie = cookie_with_pass("admin-token", "pass-valid-0123456789abcdef");

    // Locked: neither field forwarded, card WS refused with 404.
    let s = status_get(at, &cookie).await;
    assert_eq!(s, json!({"unlocked": false}));
    assert_eq!(open_card_ws(at, "/api/novie-tab/screen-card", &cookie).await.0, 404);

    // Invalid fields dropped (including every memory_percent 101..=255 spot-checked on wire); absent screen refused with 404.
    for bad_pct in [101u64, 150, 255] {
        door.set(json!({"event": {"event": "state", "unlocked": true, "screen": {"shown": false}, "memory_percent": bad_pct}}));
        let s = status_get(at, &cookie).await;
        assert!(s.get("screen").is_none(), "pct={bad_pct}");
        assert!(s.get("memory_percent").is_none(), "pct={bad_pct}");
    }
    assert_eq!(open_card_ws(at, "/api/novie-tab/screen-card", &cookie).await.0, 404);

    // Bad query refused.
    door.set(json!({"event": {"event": "state", "unlocked": true, "screen": {"shown": true}, "memory_percent": 55}}));
    let s = status_get(at, &cookie).await;
    assert_eq!(s["screen"], json!({"shown": true}));
    assert_eq!(s["memory_percent"], json!(55));
    assert_eq!(open_card_ws(at, "/api/novie-tab/screen-card?task=not-a-uuid", &cookie).await.0, 404);
    assert_eq!(open_card_ws(at, "/api/novie-tab/screen-card?extra=1", &cookie).await.0, 404);
    assert_eq!(*screen.calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn card_opens_rejects_input_and_cuts_on_taken_back_late_and_door_gone() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let screen = fake_screen().await;
    let door = ScriptDoor::open(json!({"event": {"event": "state", "unlocked": true, "screen": {"shown": true}}}));
    let at = front_of(card_env(data.path(), &door, &screen)).await;
    let cookie = cookie_with_pass("admin-token", "pass-valid-0123456789abcdef");

    // 1. Taken back cuts cleanly with empty 1000.
    let (status, ws) = open_card_ws(at, "/api/novie-tab/screen-card", &cookie).await;
    assert_eq!(status, 101);
    let mut ws = ws.unwrap();
    assert!(matches!(ws.next().await, Some(Ok(Message::Binary(_)))));
    door.set(json!({"event": {"event": "state", "unlocked": true}}));
    assert_eq!(wait_close(&mut ws, Duration::from_secs(3)).await, (1000, String::new()));

    // 2. Late answer cuts cleanly with empty 1000.
    door.set(json!({"event": {"event": "state", "unlocked": true, "screen": {"shown": true}}}));
    let (status, ws) = open_card_ws(at, "/api/novie-tab/screen-card", &cookie).await;
    assert_eq!(status, 101);
    let mut ws = ws.unwrap();
    door.set(json!({"delay_ms": 2500, "event": {"event": "state", "unlocked": true, "screen": {"shown": true}}}));
    assert_eq!(wait_close(&mut ws, Duration::from_secs(3)).await, (1000, String::new()));

    // 3. Door gone cuts cleanly with empty 1000.
    door.set(json!({"event": {"event": "state", "unlocked": true, "screen": {"shown": true}}}));
    let (status, ws) = open_card_ws(at, "/api/novie-tab/screen-card", &cookie).await;
    assert_eq!(status, 101);
    let mut ws = ws.unwrap();
    door.set(json!({"die": true}));
    assert_eq!(wait_close(&mut ws, Duration::from_secs(3)).await, (1000, String::new()));

    // 4. Key (4), pointer (5), and clipboard (6) frames each close immediately and never reach screen.
    for (label, frame, marker) in [
        ("key", vec![4u8, 1, 0, 0, 0, 0, 0, b'x'], b'x'),
        ("pointer", vec![5u8, 1, 0, 10, 0, 20], 20u8),
        ("clipboard", vec![6u8, 0, 0, 0, 0, 0, 0, 2, b'Q', b'Z'], b'Q'),
    ] {
        door.set(json!({"event": {"event": "state", "unlocked": true, "screen": {"shown": true}}}));
        let calls_before = *screen.calls.lock().unwrap();
        let (status, ws) = open_card_ws(at, "/api/novie-tab/screen-card", &cookie).await;
        assert_eq!(status, 101, "{label}");
        let mut ws = ws.unwrap();
        let _ = ws.next().await;
        let before = screen.heard.lock().unwrap().len();
        ws.send(Message::binary([OPENING, frame.as_slice()].concat()))
            .await
            .unwrap();
        assert_eq!(
            wait_close(&mut ws, Duration::from_secs(2)).await,
            (1000, String::new()),
            "{label}"
        );
        assert!(
            !screen.heard.lock().unwrap()[before..].contains(&marker),
            "{label} marker reached picture server"
        );
        let calls_after_close = *screen.calls.lock().unwrap();
        assert_eq!(calls_after_close, calls_before + 1, "{label}: exactly one dial");
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert_eq!(
            *screen.calls.lock().unwrap(),
            calls_after_close,
            "{label}: server must never retry screen port by itself"
        );
    }

    // 5. After taken back / late answer / door gone, server never reconnects to the screen port by itself.
    for (label, next_state) in [
        ("taken-back", json!({"event": {"event": "state", "unlocked": true}})),
        ("late", json!({"delay_ms": 2500, "event": {"event": "state", "unlocked": true, "screen": {"shown": true}}})),
        ("door-gone", json!({"die": true})),
    ] {
        door.set(json!({"event": {"event": "state", "unlocked": true, "screen": {"shown": true}}}));
        let calls_before = *screen.calls.lock().unwrap();
        let (status, ws) = open_card_ws(at, "/api/novie-tab/screen-card", &cookie).await;
        assert_eq!(status, 101, "{label}");
        let mut ws = ws.unwrap();
        let _ = ws.next().await;
        door.set(next_state);
        assert_eq!(
            wait_close(&mut ws, Duration::from_secs(3)).await,
            (1000, String::new()),
            "{label}"
        );
        assert_eq!(*screen.calls.lock().unwrap(), calls_before + 1, "{label}: one dial");
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert_eq!(
            *screen.calls.lock().unwrap(),
            calls_before + 1,
            "{label}: must never retry screen port by itself"
        );
    }
}

#[tokio::test]
async fn card_wrong_task_refused_and_lock_cuts_immediately() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let screen = fake_screen().await;
    let door = ScriptDoor::open(json!({"event": {"event": "state", "unlocked": true, "screen": {"shown": true}}}));
    let mut env = card_env(data.path(), &door, &screen);
    env.insert("NOEVIA_NOVIE_TASKS", "1".into());
    env.insert("NOEVIA_TRY_NEW_ACCOUNTS", A.into());
    let at = front_of(env).await;
    let cookie = cookie_with_pass("admin-token", "pass-valid-0123456789abcdef");

    // Unknown task id fails closed with 404.
    assert_eq!(
        open_card_ws(at, &format!("/api/novie-tab/screen-card?task={UUID}"), &cookie)
            .await
            .0,
        404
    );

    // Seed one task (matching novie_tab::tasks SCHEMA_SQL + PRAGMA user_version = 1).
    let db_path = data.path().join("novie-tasks.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "PRAGMA user_version = 1;
CREATE TABLE IF NOT EXISTS tasks (
  id TEXT PRIMARY KEY, user_id TEXT NOT NULL, own TEXT NOT NULL UNIQUE, request TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('waiting','working','needs_you','ready','checking','unclear','failed','stopped','done')),
  why TEXT, question TEXT, choices TEXT, result TEXT, cut INTEGER NOT NULL DEFAULT 0,
  touched INTEGER NOT NULL DEFAULT 0, stopping INTEGER NOT NULL DEFAULT 0,
  since INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS turns (
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE, n INTEGER NOT NULL,
  message_id TEXT NOT NULL UNIQUE, run TEXT, words TEXT, at INTEGER NOT NULL,
  PRIMARY KEY (task_id, n)
);
CREATE TABLE IF NOT EXISTS writes (
  id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE, at INTEGER NOT NULL
);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO tasks (id,user_id,own,request,state,since,created_at,updated_at) VALUES (?1,?2,'own-one','hi','working',0,0,0)",
        [UUID, A],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO turns (task_id,n,message_id,run,words,at) VALUES (?1,1,'m-1','r-1','hi',0)",
        [UUID],
    )
    .unwrap();
    drop(conn);

    // Missing own_has screen_card -> 404.
    door.set(json!({"by_own": {"own-one": {"event": "state", "unlocked": true, "screen": {"shown": true}}}}));
    assert_eq!(
        open_card_ws(at, &format!("/api/novie-tab/screen-card?task={UUID}"), &cookie)
            .await
            .0,
        404
    );

    // With own_has screen_card -> two devices open; locking device A cuts A immediately and leaves B open.
    door.set(json!({"by_own": {"own-one": {"event": "state", "unlocked": true, "screen": {"shown": true}, "own_has": ["screen_card"]}}}));
    let cookie_b = cookie_with_pass("admin-token", "pass-other-0123456789abcdef");
    let (status_a, ws_a) = open_card_ws(at, &format!("/api/novie-tab/screen-card?task={UUID}"), &cookie).await;
    let (status_b, ws_b) = open_card_ws(at, &format!("/api/novie-tab/screen-card?task={UUID}"), &cookie_b).await;
    assert_eq!((status_a, status_b), (101, 101));
    let (mut ws_a, mut ws_b) = (ws_a.unwrap(), ws_b.unwrap());
    assert!(matches!(ws_b.next().await, Some(Ok(Message::Binary(_)))));

    // Lock device A via API cuts A immediately; B remains open.
    let client = TcpStream::connect(at).await.unwrap();
    let io = hyper_util::rt::TokioIo::new(client);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io).await.unwrap();
    tokio::spawn(async move { let _ = conn.await; });
    let req = Request::builder()
        .method("POST")
        .uri("/api/novie-tab/unlock")
        .header("host", "127.0.0.1:18021")
        .header("origin", OURS)
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", "csrf")
        .header("content-type", "application/json")
        .header("cookie", &cookie)
        .body(Full::new(Bytes::from_static(br#"{"step":"lock"}"#)))
        .unwrap();
    let res = sender.send_request(req).await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(wait_close(&mut ws_a, Duration::from_secs(2)).await, (1000, String::new()));
    // B must remain open (may receive binary picture frames, never Close).
    let b_closed = tokio::time::timeout(Duration::from_millis(700), async {
        loop {
            match ws_b.next().await {
                Some(Ok(Message::Binary(_))) => continue,
                _ => return true,
            }
        }
    })
    .await
    .unwrap_or(false);
    assert!(!b_closed, "locking device A must not close device B");
    // Clean up B when door withdraws shown.
    door.set(json!({"by_own": {"own-one": {"event": "state", "unlocked": true, "own_has": ["screen_card"]}}}));
    assert_eq!(wait_close(&mut ws_b, Duration::from_secs(2)).await, (1000, String::new()));
}
