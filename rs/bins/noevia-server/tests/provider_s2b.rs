//! Integration tests for S2b: provider `enabled` toggle, status `reason` codes,
//! disabled-row skipping across all chat/model readers, and admin-only private discovery.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    dead_code
)]

use noevia_server::{
    chat_provider,
    config::Config,
    provider_key,
    serve::{serve, Limits},
    App,
};
use server_auth::secrets::SecretKeys;
use server_store::rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Once};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use zeroize::Zeroizing;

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
async fn enabled_round_trip_and_validation() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true).await;

    // Non-boolean enabled -> 400 on POST
    for bad in ["\"true\"", "1", "null", "{}", "[]"] {
        let (st, _) = call(
            f.addr,
            "POST",
            "/api/providers",
            ADMIN,
            &format!(r#"{{"label":"Bad","baseUrl":"http://127.0.0.1:9","enabled":{bad}}}"#),
        )
        .await;
        assert_eq!(st, 400, "POST with enabled={bad} must 400");
    }

    // Default enabled=true on POST
    let (st, created) = call(
        f.addr,
        "POST",
        "/api/providers",
        ADMIN,
        r#"{"label":"Defaulted","baseUrl":"http://127.0.0.1:9"}"#,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(created["enabled"], true);
    let pid = created["id"].as_str().unwrap().to_owned();

    // Non-boolean enabled -> 400 on PUT
    for bad in ["\"false\"", "0", "null"] {
        let (st, _) = call(
            f.addr,
            "PUT",
            &format!("/api/providers/{pid}"),
            ADMIN,
            &format!(r#"{{"enabled":{bad}}}"#),
        )
        .await;
        assert_eq!(st, 400, "PUT with enabled={bad} must 400");
    }

    // Toggle false -> true on PUT
    let (st, updated) = call(
        f.addr,
        "PUT",
        &format!("/api/providers/{pid}"),
        ADMIN,
        r#"{"enabled":false}"#,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(updated["enabled"], false);

    let (st, listed) = call(f.addr, "GET", "/api/providers", ADMIN, "").await;
    assert_eq!(st, 200);
    let row = listed["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == pid)
        .unwrap();
    assert_eq!(row["enabled"], false);

    let (st, updated2) = call(
        f.addr,
        "PUT",
        &format!("/api/providers/{pid}"),
        ADMIN,
        r#"{"enabled":true}"#,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(updated2["enabled"], true);
}

#[tokio::test]
async fn legacy_rows_read_as_enabled_without_rewriting() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let shared_path = dir.path().join("shared-providers.json");
    let user_path = dir.path().join("users").join(A).join("providers.json");
    let shared_orig = r#"{"providers":[{"id":"legacy-s","label":"Legacy Shared","baseUrl":"http://127.0.0.1:9","apiKey":"","shared":true}]}"#;
    let user_orig = r#"{"providers":[{"id":"legacy-u","label":"Legacy User","baseUrl":"http://127.0.0.1:9","apiKey":"","shared":false}]}"#;
    std::fs::write(&shared_path, shared_orig).unwrap();
    std::fs::write(&user_path, user_orig).unwrap();

    let f = front(dir.path(), true).await;
    let (st, listed) = call(f.addr, "GET", "/api/providers", ADMIN, "").await;
    assert_eq!(st, 200);
    for id in ["legacy-s", "legacy-u"] {
        let row = listed["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap();
        assert_eq!(row["enabled"], true);
    }
    assert_eq!(std::fs::read_to_string(&shared_path).unwrap(), shared_orig);
    assert_eq!(std::fs::read_to_string(&user_path).unwrap(), user_orig);
}

#[tokio::test]
async fn default_row_cannot_be_disabled() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true).await;
    let (st, _) = call(
        f.addr,
        "PUT",
        "/api/providers/default",
        ADMIN,
        r#"{"enabled":false}"#,
    )
    .await;
    assert_eq!(st, 400);
}

#[tokio::test]
async fn disabled_rows_skipped_by_each_chat_and_model_reader() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mock_addr, mock_hits) =
        spawn_mock_http(200, "", r#"{"data":[{"id":"gpt-mock-1"}]}"#.to_owned()).await;

    // Seed a project owned by ADMIN so we can test project_config_routes too.
    std::fs::write(
        dir.path().join("users").join(A).join("projects.json"),
        r#"{"projects":[{"id":"proj-1","name":"Test Proj","files":[],"routing":"manual","provider":"default","model":"m"}]}"#,
    )
    .unwrap();

    let f = front(dir.path(), true).await;

    // Create a disabled shared provider with an API key.
    let (st, created) = call(
        f.addr,
        "POST",
        "/api/providers",
        ADMIN,
        &format!(
            r#"{{"label":"Disabled Target","baseUrl":"http://{mock_addr}","apiKey":"sk-secret-key","shared":true,"enabled":false,"capabilities":{{"tokenBudgetField":"max_completion_tokens"}}}}"#
        ),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(created["enabled"], false);
    let pid = created["id"].as_str().unwrap().to_owned();

    // 1. Status reader: returns status="disabled", reason="disabled", and NEVER probes mock.
    let (st, status_body) = call(f.addr, "GET", "/api/providers/status", ADMIN, "").await;
    assert_eq!(st, 200);
    let entry = status_body["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == pid)
        .unwrap();
    assert_eq!(entry["status"], "disabled");
    assert_eq!(entry["reason"], "disabled");
    assert_eq!(mock_hits.load(Ordering::SeqCst), 0);

    // 2. Provider models reader: GET /api/providers/{id}/models -> 404 when disabled.
    let (st, _) = call(
        f.addr,
        "GET",
        &format!("/api/providers/{pid}/models"),
        ADMIN,
        "",
    )
    .await;
    assert_eq!(st, 404);
    assert_eq!(mock_hits.load(Ordering::SeqCst), 0);

    // 3. Chat provider reader + key reader: row_of and chat_row_key skip disabled rows.
    let keys = SecretKeys::from_existing_bytes(Zeroizing::new(KEY.to_vec()), None).unwrap();
    assert!(chat_provider::row_of(&f.dir, A, &pid, "default", true).is_none());
    assert!(provider_key::chat_row_key(&f.dir, Some(&keys), A, &pid, true).is_none());

    // 4. Project config reader: POST /api/projects/{id}/config rejects disabled provider.
    let (st, _) = call(
        f.addr,
        "POST",
        "/api/projects/proj-1/config",
        ADMIN,
        &format!(r#"{{"provider":"{pid}"}}"#),
    )
    .await;
    assert_eq!(st, 400);

    // 5. Reasoning settings reader: skips disabled row and falls back to default.
    let defaults = server_reasoning_settings::read::Defaults::from_lookup(|_| None);
    let shared_bytes = std::fs::read(f.dir.join("shared-providers.json")).unwrap();
    let resolved = server_reasoning_settings::read::provider(
        &defaults,
        &server_reasoning_settings::read::File::Bytes(shared_bytes.clone()),
        &server_reasoning_settings::read::File::Missing,
        &js_json::JValue::Str(pid.clone()),
        true,
    )
    .unwrap()
    .unwrap();
    assert_eq!(resolved.get("id").as_str(), Some("default"));

    // Now re-enable and verify all readers see it!
    let (st, _) = call(
        f.addr,
        "PUT",
        &format!("/api/providers/{pid}"),
        ADMIN,
        r#"{"enabled":true}"#,
    )
    .await;
    assert_eq!(st, 200);

    let (st, models_body) = call(
        f.addr,
        "GET",
        &format!("/api/providers/{pid}/models"),
        ADMIN,
        "",
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(models_body["models"], serde_json::json!(["gpt-mock-1"]));
    assert!(chat_provider::row_of(&f.dir, A, &pid, "default", true).is_some());
    assert!(provider_key::chat_row_key(&f.dir, Some(&keys), A, &pid, true).is_some());
    let (st, _) = call(
        f.addr,
        "POST",
        "/api/projects/proj-1/config",
        ADMIN,
        &format!(r#"{{"provider":"{pid}"}}"#),
    )
    .await;
    assert_eq!(st, 200);
    let shared_bytes2 = std::fs::read(f.dir.join("shared-providers.json")).unwrap();
    let resolved2 = server_reasoning_settings::read::provider(
        &defaults,
        &server_reasoning_settings::read::File::Bytes(shared_bytes2),
        &server_reasoning_settings::read::File::Missing,
        &js_json::JValue::Str(pid.clone()),
        true,
    )
    .unwrap()
    .unwrap();
    assert_eq!(resolved2.get("id").as_str(), Some(pid.as_str()));
}

#[tokio::test]
async fn status_reason_mapping() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());

    let (addr_ok, _) = spawn_mock_http(200, "", r#"{"data":[{"id":"m1"}]}"#.to_owned()).await;
    let (addr_404, _) = spawn_mock_http(404, "", "{}".to_owned()).await;
    let (addr_401, _) = spawn_mock_http(401, "", "{}".to_owned()).await;
    let (addr_500, _) = spawn_mock_http(500, "", "{}".to_owned()).await;
    let (addr_redir, _) = spawn_mock_http(
        302,
        "Location: http://127.0.0.1:9/v1/models\r\n",
        "".to_owned(),
    )
    .await;

    // Timeout mock: accepts connection and sleeps longer than 8s.
    let timeout_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr_timeout = timeout_listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((_s, _)) = timeout_listener.accept().await {
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(15)).await;
            });
        }
    });

    let f = front(dir.path(), true).await;

    let mut ids = HashMap::new();
    for (name, url, cookie) in [
        ("ok", format!("http://{addr_ok}"), ADMIN),
        ("p404", format!("http://{addr_404}"), ADMIN),
        ("p401", format!("http://{addr_401}"), ADMIN),
        ("p500", format!("http://{addr_500}"), ADMIN),
        ("redir", format!("http://{addr_redir}"), ADMIN),
        ("timeout", format!("http://{addr_timeout}"), ADMIN),
        (
            "not_approved",
            "https://approved.example.com".to_owned(),
            MEMBER,
        ),
    ] {
        let (st, created) = call(
            f.addr,
            "POST",
            "/api/providers",
            cookie,
            &format!(r#"{{"label":"{name}","baseUrl":"{url}"}}"#),
        )
        .await;
        assert_eq!(st, 200, "create {name}");
        ids.insert(name, created["id"].as_str().unwrap().to_owned());
    }

    // Revoke member approved origin after creation so status probe hits not_approved.
    std::env::set_var("MEMBER_OUTBOUND_ORIGINS", "https://other.example.com");

    let (st, admin_status) = call(f.addr, "GET", "/api/providers/status", ADMIN, "").await;
    assert_eq!(st, 200);
    let by_id = |body: &serde_json::Value, key: &str| {
        body["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == ids[key])
            .unwrap()
            .clone()
    };

    let ok_e = by_id(&admin_status, "ok");
    assert_eq!(ok_e["status"], "ready");
    assert!(ok_e.get("reason").is_none());

    assert_eq!(by_id(&admin_status, "p404")["reason"], "not_found");
    assert_eq!(by_id(&admin_status, "p401")["reason"], "unauthenticated");
    assert_eq!(by_id(&admin_status, "p500")["reason"], "unavailable");
    assert_eq!(by_id(&admin_status, "redir")["reason"], "unavailable");
    assert_eq!(by_id(&admin_status, "timeout")["reason"], "unavailable");

    let (st, member_status) = call(f.addr, "GET", "/api/providers/status", MEMBER, "").await;
    assert_eq!(st, 200);
    assert_eq!(
        by_id(&member_status, "not_approved")["reason"],
        "not_approved"
    );

    // Restore for other tests in this binary.
    std::env::set_var("MEMBER_OUTBOUND_ORIGINS", "https://approved.example.com");
}

#[tokio::test]
async fn flag_off_preserves_old_responses_and_404s() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), false).await;

    for method in ["GET", "POST", "PUT", "DELETE"] {
        let (st, body) = call(f.addr, method, "/api/providers/discover", ADMIN, "{}").await;
        assert_eq!(st, 404);
        assert_eq!(body["error"], "not found");
    }
    let (st, _) = call(f.addr, "POST", "/api/providers/discover", "", "{}").await;
    assert_eq!(st, 404);

    // Flag off: enabled is ignored on write and omitted on read.
    let (st, created) = call(
        f.addr,
        "POST",
        "/api/providers",
        ADMIN,
        r#"{"label":"Legacy","baseUrl":"http://127.0.0.1:9","enabled":"ignored"}"#,
    )
    .await;
    assert_eq!(st, 200);
    assert!(created.get("enabled").is_none());
    let pid = created["id"].as_str().unwrap().to_owned();

    let (st, listed) = call(f.addr, "GET", "/api/providers", ADMIN, "").await;
    assert_eq!(st, 200);
    let row = listed["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == pid)
        .unwrap();
    assert!(row.get("enabled").is_none());
    assert!(row.get("driver").is_none());
    assert!(row.get("machineId").is_none());

    let (st, updated) = call(
        f.addr,
        "PUT",
        &format!("/api/providers/{pid}"),
        ADMIN,
        r#"{"enabled":false}"#,
    )
    .await;
    assert_eq!(st, 200);
    assert!(updated.get("enabled").is_none());
}

#[tokio::test]
async fn discover_auth_and_method_gate() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true).await;

    let (st, _) = call(f.addr, "POST", "/api/providers/discover", "", "{}").await;
    assert_eq!(st, 401);

    let (st, _) = call(f.addr, "POST", "/api/providers/discover", MEMBER, "{}").await;
    assert_eq!(st, 403);

    let (st, _) = call(f.addr, "GET", "/api/providers/discover", ADMIN, "").await;
    assert_eq!(st, 405);
}

#[tokio::test]
async fn disabled_rows_usable_when_flag_off() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let (mock_addr, _) =
        spawn_mock_http(200, "", r#"{"data":[{"id":"gpt-mock-off"}]}"#.to_owned()).await;

    std::fs::write(
        dir.path().join("users").join(A).join("projects.json"),
        r#"{"projects":[{"id":"proj-1","name":"Test Proj","files":[],"routing":"manual","provider":"default","model":"m"}]}"#,
    )
    .unwrap();

    // Create a disabled shared provider while flag is ON.
    let f_on = front(dir.path(), true).await;
    let (st, created) = call(
        f_on.addr,
        "POST",
        "/api/providers",
        ADMIN,
        &format!(
            r#"{{"label":"Disabled Target","baseUrl":"http://{mock_addr}","apiKey":"sk-secret-key","shared":true,"enabled":false,"capabilities":{{"tokenBudgetField":"max_completion_tokens"}}}}"#
        ),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(created["enabled"], false);
    let pid = created["id"].as_str().unwrap().to_owned();

    // With flag OFF, pre-S2 behaviour applies: enabled:false does not hide the row.
    let f_off = front(dir.path(), false).await;
    let keys = SecretKeys::from_existing_bytes(Zeroizing::new(KEY.to_vec()), None).unwrap();

    assert!(chat_provider::row_of(&f_off.dir, A, &pid, "default", false).is_some());
    assert!(provider_key::chat_row_key(&f_off.dir, Some(&keys), A, &pid, false).is_some());

    let (st, models_body) = call(
        f_off.addr,
        "GET",
        &format!("/api/providers/{pid}/models"),
        ADMIN,
        "",
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(models_body["models"], serde_json::json!(["gpt-mock-off"]));

    let (st, _) = call(
        f_off.addr,
        "POST",
        "/api/projects/proj-1/config",
        ADMIN,
        &format!(r#"{{"provider":"{pid}"}}"#),
    )
    .await;
    assert_eq!(st, 200);

    let defaults = server_reasoning_settings::read::Defaults::from_lookup(|_| None);
    let shared_bytes = std::fs::read(f_off.dir.join("shared-providers.json")).unwrap();
    let resolved = server_reasoning_settings::read::provider(
        &defaults,
        &server_reasoning_settings::read::File::Bytes(shared_bytes),
        &server_reasoning_settings::read::File::Missing,
        &js_json::JValue::Str(pid.clone()),
        false,
    )
    .unwrap()
    .unwrap();
    assert_eq!(resolved.get("id").as_str(), Some(pid.as_str()));
}
