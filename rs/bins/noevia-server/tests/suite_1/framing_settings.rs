//! `GET` and `PUT /api/admin/framing-settings` through the real front with
//! NOEVIA_RUST_FRAMING_SETTINGS=1, replayed against the recorded Node oracle
//! (tests/fixtures/framing-settings-node.v1.json, made by framing-settings-generate.cjs from
//! noevia-core origin/main). Every case has its own data directory and its own front; the
//! legacy upstream is dead, so a request that fell through to Node would fail.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use noevia_server::{
    config::Config,
    serve::{serve, Limits},
    App,
};
use server_store::rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

const A: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const B: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
const P: &str = "/api/admin/framing-settings";
const ORACLE: &str = include_str!("../fixtures/framing-settings-node.v1.json");

fn hex(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

/// One request; `cookie` is None for no session. Returns the status and the body text.
async fn call(
    addr: std::net::SocketAddr,
    method: &str,
    cookie: Option<&str>,
    body: &[u8],
) -> (u16, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    // A signed-in request that is not a GET carries the same origin and CSRF token the front checks
    // before any route (core index.cjs CSRF gate), so the route's own 405 and PUT answers are reached.
    let cookie = cookie.map_or(String::new(), |c| {
        let csrf = if method == "GET" {
            String::new()
        } else {
            format!("Origin: http://{addr}\r\nX-CSRF-Token: csrf\r\n")
        };
        format!("Cookie: {c}\r\n{csrf}")
    });
    let head = format!(
        "{method} {P} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{cookie}Content-Length: {}\r\n",
        body.len()
    );
    s.write_all(format!("{head}\r\n").as_bytes()).await.unwrap();
    let _ = s.write_all(body).await;
    let mut bytes = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        s.read_to_end(&mut bytes),
    )
    .await
    .unwrap()
    .unwrap();
    let text = String::from_utf8(bytes).unwrap();
    let (h, b) = text.split_once("\r\n\r\n").unwrap();
    (
        h.split_whitespace().nth(1).unwrap().parse().unwrap(),
        b.to_string(),
    )
}

struct Front {
    addr: std::net::SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

async fn front(dir: &std::path::Path) -> Front {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let env = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".to_string()),
        ("UI_DATA_DIR", dir.display().to_string()),
        ("PUBLIC_ORIGIN", format!("http://{addr}")),
        ("NOEVIA_RUST_FRAMING_SETTINGS", "1".to_string()),
    ]);
    let app = App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    let (tx, rx) = oneshot::channel();
    let task = tokio::spawn(serve(listener, app, Limits::default(), async {
        let _ = rx.await;
    }));
    Front {
        addr,
        stop: Some(tx),
        task,
    }
}

impl Front {
    async fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        let _ = self.task.await;
    }
}

/// A schema-complete data directory with an administrator and a member session.
fn seed(dir: &std::path::Path) -> Connection {
    let db = Connection::open(dir.join("cowork.db")).unwrap();
    db.execute_batch(include_str!(
        "../../../../crates/server-store/tests/fixtures/node-schema.sql"
    ))
    .unwrap();
    let now = noevia_server::identity::now_ms();
    for (uid, role, t) in [(A, "admin", "admin-token"), (B, "member", "member-token")] {
        db.execute("INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?1,?1,?1,'Synthetic',?2,'x',?1,?3,?3)", (uid, role, now))
            .unwrap();
        db.execute(
            "INSERT INTO sessions VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
            (hex(t), uid, hex("csrf"), now, now + 86400000),
        )
        .unwrap();
    }
    db
}

fn stored(db: &Connection) -> Option<String> {
    db.query_row(
        "SELECT value FROM settings WHERE key='framing:roles'",
        [],
        |r| r.get(0),
    )
    .ok()
}

fn audits(db: &Connection) -> Vec<(String, String, String)> {
    let mut st = db
        .prepare("SELECT actor_user_id,target_user_id,action,detail FROM audit_events WHERE action LIKE 'framing.%' ORDER BY id")
        .unwrap();
    st.query_map([], |r| {
        let actor: String = r.get(0)?;
        let target: String = r.get(1)?;
        Ok((format!("{actor}/{target}"), r.get(2)?, r.get(3)?))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

const ADMIN: &str = "cowork_session=admin-token; cowork_csrf=csrf";
const MEMBER: &str = "cowork_session=member-token; cowork_csrf=csrf";

#[tokio::test]
async fn framing_settings_replay_the_recorded_node_oracle() {
    let oracle: serde_json::Value = serde_json::from_str(ORACLE).unwrap();
    let cases = oracle["cases"].as_array().unwrap();
    assert!(cases.len() > 150, "the oracle has {} cases", cases.len());
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let d = tempfile::tempdir().unwrap();
        let db = seed(d.path());
        if let Some(seed) = case["seed"].as_str() {
            db.execute(
                "INSERT INTO settings(key,value) VALUES('framing:roles', ?1)",
                [seed],
            )
            .unwrap();
        }
        let cookie = match case["user"].as_str().unwrap() {
            "admin" => Some(ADMIN),
            "member" => Some(MEMBER),
            _ => None,
        };
        let body: Vec<u8> = match (case["bodyLength"].as_u64(), case["body"].as_str()) {
            (Some(n), _) => vec![b' '; n as usize],
            (None, Some(raw)) => raw.as_bytes().to_vec(),
            (None, None) => Vec::new(),
        };
        let front = front(d.path()).await;
        let (status, text) =
            call(front.addr, case["method"].as_str().unwrap(), cookie, &body).await;
        let stored_after = stored(&db);
        let audit_after = audits(&db);
        front.stop().await;

        let expect = &case["expect"];
        assert_eq!(
            status,
            expect["status"].as_u64().unwrap() as u16,
            "{name}: status"
        );
        let want_body = expect["body"].as_str().unwrap();
        if status == 200 {
            assert_eq!(text, want_body, "{name}: body");
        } else {
            let got: serde_json::Value = serde_json::from_str(&text).unwrap();
            let want: serde_json::Value = serde_json::from_str(want_body).unwrap();
            assert_eq!(got, want, "{name}: error body");
        }
        assert_eq!(
            stored_after,
            expect["stored"].as_str().map(str::to_string),
            "{name}: stored row"
        );
        let want_audits: Vec<(String, String, String)> = expect["audits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                let actor = a["actor"].as_str().unwrap();
                (
                    format!("{actor}/{actor}"),
                    a["action"].as_str().unwrap().to_string(),
                    a["detail"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(audit_after, want_audits, "{name}: audit rows");
    }
}

async fn call_path(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    body: &[u8],
) -> (u16, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let cookie = cookie.map_or(String::new(), |c| {
        let csrf = if method == "GET" {
            String::new()
        } else {
            format!("Origin: http://{addr}\r\nX-CSRF-Token: csrf\r\n")
        };
        format!("Cookie: {c}\r\n{csrf}")
    });
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{cookie}Content-Length: {}\r\n",
        body.len()
    );
    s.write_all(format!("{head}\r\n").as_bytes()).await.unwrap();
    let _ = s.write_all(body).await;
    let mut bytes = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        s.read_to_end(&mut bytes),
    )
    .await
    .unwrap()
    .unwrap();
    let text = String::from_utf8(bytes).unwrap();
    let (h, b) = text.split_once("\r\n\r\n").unwrap();
    (
        h.split_whitespace().nth(1).unwrap().parse().unwrap(),
        b.to_string(),
    )
}

async fn front_with_upstream(
    dir: &std::path::Path,
    upstream: &str,
    switch: Option<&str>,
) -> (Front, std::sync::Arc<App>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut env = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM", upstream.to_string()),
        ("UI_DATA_DIR", dir.display().to_string()),
        ("PUBLIC_ORIGIN", format!("http://{addr}")),
    ]);
    if let Some(val) = switch {
        env.insert("NOEVIA_RUST_FRAMING_SETTINGS", val.to_string());
    }
    let app = App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    let app_for_serve = std::sync::Arc::clone(&app);
    let (tx, rx) = oneshot::channel();
    let task = tokio::spawn(serve(listener, app_for_serve, Limits::default(), async {
        let _ = rx.await;
    }));
    (
        Front {
            addr,
            stop: Some(tx),
            task,
        },
        app,
    )
}

/// Counting stub upstream that simulates Node-off (`503 QA_NODE_OFF`) for every request it sees.
async fn spawn_node_off_upstream() -> (
    String,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
    oneshot::Sender<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hits_clone = std::sync::Arc::clone(&hits);
    let (tx, mut rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut rx => break,
                accepted = listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break };
                    hits_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let _ = stream.read(&mut buf).await;
                        let body = r#"{"error":"Node is off for QA","code":"QA_NODE_OFF"}"#;
                        let resp = format!(
                            "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    });
                }
            }
        }
    });
    (format!("http://{addr}"), hits, tx)
}

#[tokio::test]
async fn framing_settings_switch_off_forwards_and_switch_on_bypasses_node_off() {
    use std::sync::atomic::Ordering;

    // 1. Switch OFF (unset and "0") forwards to Node (503 QA_NODE_OFF).
    for off in [None, Some("0")] {
        let d = tempfile::tempdir().unwrap();
        let _db = seed(d.path());
        let (upstream, hits, stop_up) = spawn_node_off_upstream().await;
        let (front, _app) = front_with_upstream(d.path(), &upstream, off).await;
        let (st_get, body_get) = call(front.addr, "GET", Some(ADMIN), &[]).await;
        assert_eq!(st_get, 503, "off={off:?} GET must hit legacy upstream");
        assert!(body_get.contains("QA_NODE_OFF"), "{body_get}");
        let (st_put, body_put) = call(
            front.addr,
            "PUT",
            Some(ADMIN),
            br#"{"framingRouterModel":"r","framingReasonerModel":"m"}"#,
        )
        .await;
        assert_eq!(st_put, 503, "off={off:?} PUT must hit legacy upstream");
        assert!(body_put.contains("QA_NODE_OFF"), "{body_put}");
        assert_eq!(hits.load(Ordering::SeqCst), 2, "off={off:?} hits");
        front.stop().await;
        let _ = stop_up.send(());
    }

    // 2. Switch ON ("1") serves GET/PUT/other methods natively with 0 hits to Node.
    let d = tempfile::tempdir().unwrap();
    let db = seed(d.path());
    let (upstream, hits, stop_up) = spawn_node_off_upstream().await;
    let (front, app) = front_with_upstream(d.path(), &upstream, Some("1")).await;

    let (st, body) = call(front.addr, "GET", Some(ADMIN), &[]).await;
    assert_eq!(st, 200);
    assert_eq!(
        body,
        r#"{"framingRouterModel":"","framingReasonerModel":"","brainContextChars":2000}"#
    );
    assert_eq!(
        noevia_server::framing_settings_routes::reasoner_model(&app),
        ""
    );

    let (st, _) = call(front.addr, "GET", Some(MEMBER), &[]).await;
    assert_eq!(st, 403);
    let (st, _) = call(front.addr, "GET", None, &[]).await;
    assert_eq!(st, 401);

    let (st, body) = call(
        front.addr,
        "PUT",
        Some(ADMIN),
        br#"{"framingRouterModel":" qa-router ","framingReasonerModel":"qa-reasoner","brainContextChars":4096}"#,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(
        body,
        r#"{"framingRouterModel":"qa-router","framingReasonerModel":"qa-reasoner","brainContextChars":4096}"#
    );
    assert_eq!(
        noevia_server::framing_settings_routes::reasoner_model(&app),
        "qa-reasoner"
    );

    // Omitting brainContextChars retains 4096.
    let (st, body) = call(
        front.addr,
        "PUT",
        Some(ADMIN),
        br#"{"framingRouterModel":"","framingReasonerModel":"qa-reasoner-2"}"#,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(
        body,
        r#"{"framingRouterModel":"","framingReasonerModel":"qa-reasoner-2","brainContextChars":4096}"#
    );
    assert_eq!(
        noevia_server::framing_settings_routes::reasoner_model(&app),
        "qa-reasoner-2"
    );
    assert_eq!(audits(&db).len(), 2);

    // Invalid body, member/anon, unsupported methods: all answered locally without touching Node.
    let (st, _) = call(
        front.addr,
        "PUT",
        Some(ADMIN),
        br#"{"framingRouterModel":"bad model; rm"}"#,
    )
    .await;
    assert_eq!(st, 400);
    let (st, _) = call(front.addr, "PUT", Some(MEMBER), b"{}").await;
    assert_eq!(st, 403);
    let (st, _) = call(front.addr, "PUT", None, b"{}").await;
    assert_eq!(st, 401);
    for m in ["POST", "DELETE", "PATCH"] {
        let (st, _) = call(front.addr, m, Some(ADMIN), b"{}").await;
        assert_eq!(st, 405, "{m}");
    }
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "switch ON must never touch Node upstream for /api/admin/framing-settings"
    );

    // Trailing slash is outside exact path and still forwards to legacy upstream.
    let (st, _) = call_path(
        front.addr,
        "GET",
        "/api/admin/framing-settings/",
        Some(ADMIN),
        &[],
    )
    .await;
    assert_eq!(st, 503);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    front.stop().await;
    let _ = stop_up.send(());
}

fn ask_node_reader(
    stdin: &mut std::process::ChildStdin,
    stdout: &mut std::io::BufReader<std::process::ChildStdout>,
) -> serde_json::Value {
    use std::io::{BufRead, Write};
    stdin.write_all(b"get\n").unwrap();
    stdin.flush().unwrap();
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    serde_json::from_str::<serde_json::Value>(line.trim()).unwrap()
}

#[tokio::test]
async fn framing_settings_live_core_parity_and_reread_oracle() {
    let Ok(core) = std::env::var("NOEVIA_CORE_CHECKOUT") else {
        eprintln!("NOEVIA_CORE_CHECKOUT not set: skipped");
        return;
    };

    // Part 1: live parity check against real noevia-core server/chat-framing.cjs + routes/chat-framing.cjs.
    let parity_script = r#"
      const path = require('path');
      const core = process.argv[1];
      const cases = JSON.parse(process.argv[2]);
      const { createFramingSettings } = require(path.join(core, 'server/chat-framing.cjs'));
      const { createChatFramingRoutes } = require(path.join(core, 'server/routes/chat-framing.cjs'));
      const { json, readJson } = require(path.join(core, 'server/http.cjs'));
      const AUTHN = {
        admin: { user: { id: 'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa', role: 'admin' } },
        member: { user: { id: 'bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb', role: 'member' } },
      };
      (async () => {
        const out = [];
        for (const c of cases) {
          const rows = new Map();
          if (c.seed !== null) rows.set('framing:roles', c.seed);
          const audits = [];
          const settings = createFramingSettings({
            store: { get: (k) => rows.get(k), set: (k, v) => rows.set(k, v) },
            audit: (action, actor, detail) => audits.push([`${actor}/${actor}`, action, JSON.stringify(detail)]),
            env: {},
          });
          const route = createChatFramingRoutes({ json, readJson, settings, env: {} });
          const req = {
            method: c.method,
            async *[Symbol.asyncIterator]() {
              if (c.body) yield Buffer.from(c.body, 'utf8');
            },
          };
          let status = null, text = null;
          const res = { writeHead(code) { status = code; }, end(t) { text = t; } };
          await route(req, res, { path: '/api/admin/framing-settings', authn: AUTHN[c.user] });
          out.push({ status, body: text, stored: rows.has('framing:roles') ? rows.get('framing:roles') : null, audits });
        }
        // Also verify NOEVIA_RUST_FRAMING_SETTINGS=1 refuses Node route + writer.
        const ownedRoute = createChatFramingRoutes({
          json,
          readJson: async () => { throw new Error('must not read'); },
          settings: { get: () => { throw new Error('must not get'); }, save: () => { throw new Error('must not save'); } },
          env: { NOEVIA_RUST_FRAMING_SETTINGS: '1' },
        });
        let ownedStatus = null, ownedBody = null;
        await ownedRoute({ method: 'PUT' }, { writeHead(c) { ownedStatus = c; }, end(t) { ownedBody = t; } }, { path: '/api/admin/framing-settings', authn: AUTHN.admin });
        process.stdout.write(JSON.stringify({ results: out, ownedStatus, ownedBody: JSON.parse(ownedBody) }));
      })().catch((e) => { console.error(e); process.exit(1); });
    "#;

    let cases = serde_json::json!([
        {"name": "get-default", "user": "admin", "method": "GET", "seed": null, "body": ""},
        {"name": "get-seeded", "user": "admin", "method": "GET", "seed": r#"{"framingRouterModel":"r1","framingReasonerModel":"m1","brainContextChars":4096}"#, "body": ""},
        {"name": "get-member-403", "user": "member", "method": "GET", "seed": null, "body": ""},
        {"name": "put-valid", "user": "admin", "method": "PUT", "seed": null, "body": r#"{"framingRouterModel":" qa-r ","framingReasonerModel":"qa-m","brainContextChars":9000}"#},
        {"name": "put-omit-brain", "user": "admin", "method": "PUT", "seed": r#"{"framingRouterModel":"r0","framingReasonerModel":"m0","brainContextChars":7777}"#, "body": r#"{"framingRouterModel":"r2","framingReasonerModel":""}"#},
        {"name": "put-bad-role", "user": "admin", "method": "PUT", "seed": null, "body": r#"{"framingRouterModel":"bad model"}"#},
        {"name": "put-bad-brain", "user": "admin", "method": "PUT", "seed": null, "body": r#"{"brainContextChars":200001}"#},
        {"name": "post-405", "user": "admin", "method": "POST", "seed": null, "body": "{}"}
    ]);

    let out = std::process::Command::new("node")
        .arg("-e")
        .arg(parity_script)
        .arg(&core)
        .arg(cases.to_string())
        .stdin(std::process::Stdio::null())
        .output()
        .expect("node parity runs");
    assert!(
        out.status.success(),
        "node parity failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed["ownedStatus"].as_u64(), Some(503));
    assert_eq!(
        parsed["ownedBody"]["code"].as_str(),
        Some("RUST_FRAMING_SETTINGS_OWNED")
    );

    for (c, want) in cases
        .as_array()
        .unwrap()
        .iter()
        .zip(parsed["results"].as_array().unwrap())
    {
        let name = c["name"].as_str().unwrap();
        let d = tempfile::tempdir().unwrap();
        let db = seed(d.path());
        if let Some(s) = c["seed"].as_str() {
            db.execute(
                "INSERT INTO settings(key,value) VALUES('framing:roles', ?1)",
                [s],
            )
            .unwrap();
        }
        let cookie = if c["user"] == "admin" {
            Some(ADMIN)
        } else {
            Some(MEMBER)
        };
        let f = front(d.path()).await;
        let (st, text) = call(
            f.addr,
            c["method"].as_str().unwrap(),
            cookie,
            c["body"].as_str().unwrap().as_bytes(),
        )
        .await;
        let stored_after = stored(&db);
        let audits_after = audits(&db);
        f.stop().await;

        assert_eq!(
            st,
            want["status"].as_u64().unwrap() as u16,
            "{name}: status"
        );
        assert_eq!(text, want["body"].as_str().unwrap(), "{name}: body");
        assert_eq!(
            stored_after,
            want["stored"].as_str().map(str::to_string),
            "{name}: stored"
        );
        let want_audits: Vec<(String, String, String)> = want["audits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                (
                    a[0].as_str().unwrap().to_string(),
                    a[1].as_str().unwrap().to_string(),
                    a[2].as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(audits_after, want_audits, "{name}: audits");
    }

    // Part 2: Cross-process SQLite WAL re-read proof (the rs#662 residual).
    // One live Node process opens cowork.db and constructs createFramingSettings ONCE before any
    // Rust write; after Rust handles PUT /api/admin/framing-settings, the SAME Node process sees
    // the updated framingRouterModel, framingReasonerModel, and brainContextChars without restart.
    let d = tempfile::tempdir().unwrap();
    let _db = seed(d.path());
    let db_path = d.path().join("cowork.db");
    let f = front(d.path()).await;

    let reread_script = r#"
      const path = require('path');
      const readline = require('readline');
      const core = process.argv[1];
      const dbPath = process.argv[2];
      let db;
      try {
        const Database = require(path.join(core, 'server/node_modules/better-sqlite3'));
        db = new Database(dbPath, { readonly: true });
      } catch {
        const { DatabaseSync } = require('node:sqlite');
        db = new DatabaseSync(dbPath, { readOnly: true });
      }
      const { settingsStore } = require(path.join(core, 'server/features.cjs'));
      const { createFramingSettings } = require(path.join(core, 'server/chat-framing.cjs'));
      const settings = createFramingSettings({ store: settingsStore(db), env: { NOEVIA_RUST_FRAMING_SETTINGS: '1' } });
      const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
      rl.on('line', (line) => {
        if (line === 'get') {
          process.stdout.write(JSON.stringify(settings.get()) + '\n');
        } else if (line === 'quit') {
          rl.close();
          db.close();
          process.exit(0);
        }
      });
    "#;

    let mut child = std::process::Command::new("node")
        .arg("-e")
        .arg(reread_script)
        .arg(&core)
        .arg(&db_path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn live node reader");

    let mut child_in = child.stdin.take().unwrap();
    let mut child_out = std::io::BufReader::new(child.stdout.take().unwrap());

    // Initial startup read in Node: defaults.
    let v0 = ask_node_reader(&mut child_in, &mut child_out);
    assert_eq!(
        v0,
        serde_json::json!({"framingRouterModel": "", "framingReasonerModel": "", "brainContextChars": 2000})
    );

    // Rust front writes new framing settings.
    let (st, _) = call(
        f.addr,
        "PUT",
        Some(ADMIN),
        br#"{"framingRouterModel":"live-router","framingReasonerModel":"live-reasoner","brainContextChars":12345}"#,
    )
    .await;
    assert_eq!(st, 200);

    // Same Node process immediately sees Rust's write with no restart.
    let v1 = ask_node_reader(&mut child_in, &mut child_out);
    assert_eq!(
        v1,
        serde_json::json!({"framingRouterModel": "live-router", "framingReasonerModel": "live-reasoner", "brainContextChars": 12345})
    );

    // Second Rust write omitting brainContextChars; Node immediately sees updated roles + retained budget.
    let (st, _) = call(
        f.addr,
        "PUT",
        Some(ADMIN),
        br#"{"framingRouterModel":"","framingReasonerModel":"live-reasoner-2"}"#,
    )
    .await;
    assert_eq!(st, 200);
    let v2 = ask_node_reader(&mut child_in, &mut child_out);
    assert_eq!(
        v2,
        serde_json::json!({"framingRouterModel": "", "framingReasonerModel": "live-reasoner-2", "brainContextChars": 12345})
    );

    {
        use std::io::Write;
        child_in.write_all(b"quit\n").unwrap();
        child_in.flush().unwrap();
    }
    drop(child_in);
    let status = child.wait().unwrap();
    assert!(status.success(), "node reader exited cleanly");
    f.stop().await;
}
