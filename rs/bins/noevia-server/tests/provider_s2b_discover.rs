//! Integration tests for S2b discovery (`POST /api/providers/discover`) using test port/DNS hooks.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    dead_code
)]

use noevia_server::{
    config::Config,
    provider_routes,
    serve::{serve, Limits},
    App,
};
use server_store::rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Once};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const ADMIN: &str = "cowork_session=admin-token; cowork_csrf=csrf";
const MEMBER: &str = "cowork_session=member-token; cowork_csrf=csrf";
const KEY: [u8; 32] = [7; 32];

static ENV: Once = Once::new();

fn env_once() {
    ENV.call_once(|| {
        std::env::set_var("DEFAULT_PROVIDER_LABEL", "Synthetic engine");
        std::env::set_var("INFERENCE_BASE_URL", "http://127.0.0.1:9");
        std::env::set_var("INFERENCE_API_KEY", "sk-default-secret-0000");
        std::env::set_var("MODEL_MANAGER_KIND", "llamacpp");
        std::env::set_var("MEMBER_OUTBOUND_ORIGINS", "https://approved.example.com");
    });
}

fn hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn seed(dir: &std::path::Path) -> Connection {
    std::fs::write(dir.join("secrets.key"), KEY).unwrap();
    let db = Connection::open(dir.join("cowork.db")).unwrap();
    db.execute_batch(include_str!(
        "../../../crates/server-store/tests/fixtures/node-schema.sql"
    ))
    .unwrap();
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS chatgpt_oauth_tokens(user_id TEXT PRIMARY KEY, data_enc TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'connected', updated_at INTEGER NOT NULL)",
    )
    .unwrap();
    let now = noevia_server::identity::now_ms();
    for (uid, role, t) in [(A, "admin", "admin-token"), (B, "member", "member-token")] {
        db.execute(
            "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?1,?1,?1,'Synthetic',?2,'x',?1,1,1)",
            (uid, role),
        )
        .unwrap();
        db.execute(
            "INSERT INTO sessions VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
            (hex(t), uid, hex("csrf"), now, now + 86_400_000),
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("users").join(uid)).unwrap();
    }
    db
}

struct Front {
    addr: std::net::SocketAddr,
    dir: std::path::PathBuf,
}

async fn front(dir: &std::path::Path, ai_providers: bool) -> Front {
    env_once();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let env = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".to_string()),
        ("UI_DATA_DIR", dir.display().to_string()),
        ("PUBLIC_ORIGIN", format!("http://{addr}")),
        (
            "NOEVIA_START_ID",
            "0123456789abcdef0123456789abcdef".to_string(),
        ),
        (
            "NOEVIA_PROJECT_STORE_TOKEN",
            "synthetic-store-token".to_string(),
        ),
        (
            "NOEVIA_FEATURE_AI_PROVIDERS",
            if ai_providers { "1" } else { "0" }.to_string(),
        ),
    ]);
    let app = App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    {
        use server_account::feature_context::{
            source_fingerprint, startup, BootFacts, BrowserFact, Cancellation, ChoiceReason,
            ContextSource, Control, Registration, Reply, Snapshot, Uuid,
        };
        let layer = app.feature_context.clone().unwrap();
        let controller = layer.controller();
        let writer = app.writes.writer().unwrap();
        let initial_snapshot = writer
            .read(|r| {
                Ok(Snapshot {
                    decision: source_fingerprint(r, ContextSource::Decision)?,
                    machines: source_fingerprint(r, ContextSource::InferenceMachines)?,
                    choice: Some(ChoiceReason::Unconfigured),
                    system_one_unconfigured: true,
                })
            })
            .unwrap();
        let facts = BootFacts {
            env: server_features::Feature::ALL.map(|f| {
                env.get(server_features::spec(f).env)
                    .and_then(|v| server_features::parse_env(Some(v)).ok().flatten())
            }),
            restart: [false, false],
            browser: BrowserFact::Available,
            code: false,
            trust_proxy: false,
        };
        let cancel = Cancellation::default();
        let control = Control {
            request: Uuid::new_v4(),
            deadline: std::time::Instant::now() + Duration::from_secs(5),
            cancelled: cancel.signal(),
        };
        let reg = Registration {
            boot: Uuid::new_v4(),
            session: Uuid::new_v4(),
            facts: facts.clone(),
            snapshot: initial_snapshot,
        };
        assert!(matches!(
            controller
                .register(&writer, &control, reg, |tx| {
                    startup::initialize(tx, &facts, 1_700_000_000_000)
                })
                .unwrap(),
            Reply::Ready(_)
        ));
    }
    tokio::spawn(serve(
        listener,
        Arc::clone(&app),
        Limits::default(),
        std::future::pending(),
    ));
    Front {
        addr,
        dir: dir.to_path_buf(),
    }
}

fn request(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    cookie: &str,
    body: &str,
) -> String {
    let csrf = if method == "GET" {
        String::new()
    } else {
        format!("Origin: http://{addr}\r\nX-CSRF-Token: csrf\r\n")
    };
    format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nCookie: {cookie}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{csrf}\r\n{body}",
        body.len()
    )
}

async fn call(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    cookie: &str,
    body: &str,
) -> (u16, serde_json::Value) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(request(addr, method, path, cookie, body).as_bytes())
        .await
        .unwrap();
    let mut bytes = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut bytes)).await;
    let text = String::from_utf8(bytes).unwrap();
    let (h, b) = text.split_once("\r\n\r\n").unwrap();
    let status = h.split_whitespace().nth(1).unwrap().parse().unwrap();
    (
        status,
        serde_json::from_str(b).unwrap_or(serde_json::Value::Null),
    )
}

async fn spawn_mock_http(
    status: u16,
    extra_headers: &'static str,
    body: String,
) -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_bg = Arc::clone(&hits);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            hits_bg.fetch_add(1, Ordering::SeqCst);
            let body = body.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra_headers}Connection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    (addr, hits)
}

#[tokio::test]
async fn discover_admin_only_and_finds_mock_server_on_registered_machine() {
    let dir = tempfile::tempdir().unwrap();
    let db = seed(dir.path());

    let (mock_addr, _) = spawn_mock_http(
        200,
        "",
        r#"{"data":[{"id":"llama-test"},{"id":"bge-embed","object":"embedding"}]}"#.to_owned(),
    )
    .await;

    db.execute(
        "INSERT INTO settings(key, value) VALUES('inference:machines', ?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [r#"{"version":1,"machines":[{"id":"m-local","name":"Local Mock","address":"http://127.0.0.1"}],"assignments":{}}"#],
    )
    .unwrap();

    provider_routes::hooks::DISCOVER_PORTS
        .lock()
        .unwrap()
        .push((dir.path().to_path_buf(), vec![("ollama", mock_addr.port())]));

    let f = front(dir.path(), true).await;

    // Signed-out -> 401
    let (st, _) = call(f.addr, "POST", "/api/providers/discover", "", "{}").await;
    assert_eq!(st, 401);

    // Member -> 403
    let (st, _) = call(f.addr, "POST", "/api/providers/discover", MEMBER, "{}").await;
    assert_eq!(st, 403);

    // Wrong method -> 405
    let (st, _) = call(f.addr, "GET", "/api/providers/discover", ADMIN, "").await;
    assert_eq!(st, 405);

    // Admin -> 200 with discovered mock server
    let (st, body) = call(f.addr, "POST", "/api/providers/discover", ADMIN, "{}").await;
    assert_eq!(st, 200);
    let arr = body.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["machineId"], "m-local");
    assert_eq!(arr[0]["address"], "http://127.0.0.1");
    assert_eq!(arr[0]["port"], mock_addr.port());
    assert_eq!(arr[0]["driverGuess"], "ollama");
    assert_eq!(
        arr[0]["models"],
        serde_json::json!([
            {"id": "llama-test", "kind": "chat"},
            {"id": "bge-embed", "kind": "embedding"}
        ])
    );
}

#[tokio::test]
async fn discover_skips_public_ip_public_dns_and_never_follows_redirects() {
    let dir = tempfile::tempdir().unwrap();
    let db = seed(dir.path());

    let (redir_target_addr, redir_target_hits) =
        spawn_mock_http(200, "", r#"{"data":[{"id":"secret"}]}"#.to_owned()).await;
    let loc: &'static str =
        Box::leak(format!("Location: http://{redir_target_addr}/v1/models\r\n").into_boxed_str());
    let (redir_addr, redir_hits) = spawn_mock_http(302, loc, "".to_owned()).await;

    db.execute(
        "INSERT INTO settings(key, value) VALUES('inference:machines', ?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [r#"{"version":1,"machines":[
            {"id":"m-pub-ip","name":"Public IP","address":"http://93.184.216.34"},
            {"id":"m-pub-dns","name":"Public DNS","address":"http://public.test.invalid"},
            {"id":"m-mixed-dns","name":"Mixed DNS","address":"http://mixed.test.invalid"},
            {"id":"m-redir","name":"Redir Local","address":"http://127.0.0.1"}
        ],"assignments":{}}"#],
    )
    .unwrap();

    provider_routes::hooks::DISCOVER_PORTS
        .lock()
        .unwrap()
        .push((dir.path().to_path_buf(), vec![("vllm", redir_addr.port())]));

    provider_routes::hooks::DISCOVER_RESOLVER
        .lock()
        .unwrap()
        .push((
            dir.path().to_path_buf(),
            vec![
                (
                    "public.test.invalid".to_owned(),
                    vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
                ),
                (
                    "mixed.test.invalid".to_owned(),
                    vec![
                        IpAddr::V4(Ipv4Addr::LOCALHOST),
                        IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
                    ],
                ),
            ],
        ));

    let f = front(dir.path(), true).await;
    let (st, body) = call(f.addr, "POST", "/api/providers/discover", ADMIN, "{}").await;
    assert_eq!(st, 200);
    assert_eq!(body, serde_json::json!([]));
    assert!(redir_hits.load(Ordering::SeqCst) >= 1);
    assert_eq!(redir_target_hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn discover_slow_resolver_respects_per_lookup_and_overall_deadline() {
    let dir = tempfile::tempdir().unwrap();
    let db = seed(dir.path());

    // Register 6 machines with hostnames and a 12s resolver delay.
    // Before R1: sequential untimed lookups took 6 * 12s (or even 1 * 12s > 10s).
    // After R1: per-lookup 2s timeout + bounded concurrency inside the 10s overall cap
    // finishes well below 10s.
    db.execute(
        "INSERT INTO settings(key, value) VALUES('inference:machines', ?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [r#"{"version":1,"machines":[
            {"id":"m-1","name":"Slow 1","address":"http://slow1.test.invalid"},
            {"id":"m-2","name":"Slow 2","address":"http://slow2.test.invalid"},
            {"id":"m-3","name":"Slow 3","address":"http://slow3.test.invalid"},
            {"id":"m-4","name":"Slow 4","address":"http://slow4.test.invalid"},
            {"id":"m-5","name":"Slow 5","address":"http://slow5.test.invalid"},
            {"id":"m-6","name":"Slow 6","address":"http://slow6.test.invalid"}
        ],"assignments":{}}"#],
    )
    .unwrap();

    provider_routes::hooks::DISCOVER_RESOLVER_DELAY
        .lock()
        .unwrap()
        .push((dir.path().to_path_buf(), Duration::from_secs(12)));

    let f = front(dir.path(), true).await;
    let started = std::time::Instant::now();
    let (st, body) = call(f.addr, "POST", "/api/providers/discover", ADMIN, "{}").await;
    let elapsed = started.elapsed();

    assert_eq!(st, 200);
    assert_eq!(body, serde_json::json!([]));
    assert!(
        elapsed < Duration::from_secs(9),
        "discover took {elapsed:?}, expected < 9s (below 10s overall cap)"
    );
}

#[tokio::test]
async fn discover_hostname_happy_path_uses_pinned_connection_and_host_header() {
    let dir = tempfile::tempdir().unwrap();
    let db = seed(dir.path());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let captured_hosts: Arc<std::sync::Mutex<Vec<String>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured_bg = Arc::clone(&captured_hosts);
    let body = r#"{"data":[{"id":"pinned-model"}]}"#.to_owned();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let captured_bg = Arc::clone(&captured_bg);
            let body = body.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                for line in req.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("host") {
                            captured_bg.lock().unwrap().push(v.trim().to_owned());
                        }
                    }
                }
                let resp = format!(
                    "HTTP/1.1 200 OK
Content-Type: application/json
Content-Length: {}
Connection: close

{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    db.execute(
        "INSERT INTO settings(key, value) VALUES('inference:machines', ?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [r#"{"version":1,"machines":[{"id":"m-dns","name":"DNS Mock","address":"http://local.test.invalid"}],"assignments":{}}"#],
    )
    .unwrap();

    provider_routes::hooks::DISCOVER_PORTS
        .lock()
        .unwrap()
        .push((dir.path().to_path_buf(), vec![("ollama", mock_addr.port())]));

    provider_routes::hooks::DISCOVER_RESOLVER
        .lock()
        .unwrap()
        .push((
            dir.path().to_path_buf(),
            vec![(
                "local.test.invalid".to_owned(),
                vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
            )],
        ));

    let f = front(dir.path(), true).await;
    let (st, resp_body) = call(f.addr, "POST", "/api/providers/discover", ADMIN, "{}").await;
    assert_eq!(st, 200);
    let arr = resp_body.as_array().unwrap();
    let dns_entry = arr
        .iter()
        .find(|entry| entry["machineId"] == "m-dns")
        .expect("m-dns entry in discover response");
    assert_eq!(dns_entry["address"], "http://local.test.invalid");
    assert_eq!(dns_entry["port"], mock_addr.port());
    assert_eq!(dns_entry["driverGuess"], "ollama");
    assert_eq!(
        dns_entry["models"],
        serde_json::json!([{"id": "pinned-model", "kind": "chat"}])
    );

    let hosts = captured_hosts.lock().unwrap();
    let expected_host = format!("local.test.invalid:{}", mock_addr.port());
    assert!(
        hosts.iter().any(|h| h.eq_ignore_ascii_case(&expected_host)),
        "expected Host header {expected_host}, got {hosts:?}"
    );
}
