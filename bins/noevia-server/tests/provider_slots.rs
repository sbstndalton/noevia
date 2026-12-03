//! 9-slot PR1: `/api/providers/slots`, `/api/providers/slots/{slot}` and `/api/providers/slots/status`
//! over HTTP: the aiProviders gate (404 for every method, signed-out included), auth and methods,
//! read-time seeding from `auto-roles.json`, the member redaction, CAS writes (one of two racing
//! writers gets 409), reads that never write, resets, the size cap, a damaged file and the
//! `aiSlots` flag. The validation table itself is crates/provider-slots/tests/contract.rs.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    dead_code
)]

use noevia_server::{
    config::Config,
    serve::{serve, Limits},
    App,
};
use serde_json::{json, Value};
use server_store::rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Once};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const A: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const B: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
const ADMIN: &str = "cowork_session=admin-token; cowork_csrf=csrf";
const MEMBER: &str = "cowork_session=member-token; cowork_csrf=csrf";
const KEY: [u8; 32] = [7; 32];
const SLOTS: &str = "/api/providers/slots";
const STATUS: &str = "/api/providers/slots/status";
const FILE: &str = "provider-slots.json";

static ENV: Once = Once::new();

fn env_once() {
    ENV.call_once(|| {
        std::env::set_var("DEFAULT_PROVIDER_LABEL", "Synthetic engine");
        std::env::set_var("INFERENCE_BASE_URL", "http://127.0.0.1:9");
        std::env::set_var("INFERENCE_API_KEY", "sk-default-secret-0000");
        std::env::set_var("MODEL_MANAGER_KIND", "llamacpp");
    });
}

fn hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// An administrator (A, the instance owner) with Fast/Smart/Code roles and a member (B).
fn seed(dir: &Path) {
    std::fs::write(dir.join("secrets.key"), KEY).unwrap();
    let db = Connection::open(dir.join("cowork.db")).unwrap();
    db.execute_batch(include_str!(
        "../../../crates/server-store/tests/fixtures/node-schema.sql"
    ))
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
    std::fs::write(
        dir.join("users").join(A).join("auto-roles.json"),
        r#"{"fast":"model-a","smart":"model-b","code":"model-c"}"#,
    )
    .unwrap();
}

fn env_map(
    dir: &Path,
    addr: std::net::SocketAddr,
    ai_providers: bool,
    ai_slots: bool,
) -> HashMap<&'static str, String> {
    HashMap::from([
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
        (
            "NOEVIA_FEATURE_AI_SLOTS",
            if ai_slots { "1" } else { "0" }.to_string(),
        ),
    ])
}

struct Front {
    addr: std::net::SocketAddr,
    dir: PathBuf,
}

async fn front(dir: &Path, ai_providers: bool, ai_slots: bool) -> Front {
    env_once();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let env = env_map(dir, addr, ai_providers, ai_slots);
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

struct Answer {
    status: u16,
    head: String,
    body: Value,
}

async fn send(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    cookie: &str,
    body: &str,
) -> Answer {
    let csrf = if method == "GET" {
        String::new()
    } else {
        format!("Origin: http://{addr}\r\nX-CSRF-Token: csrf\r\n")
    };
    let raw = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nCookie: {cookie}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{csrf}\r\n{body}",
        body.len()
    );
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(raw.as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut bytes)).await;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (h, b) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    Answer {
        status: h.split_whitespace().nth(1).unwrap().parse().unwrap(),
        head: h.to_ascii_lowercase(),
        body: serde_json::from_str(b).unwrap_or(Value::Null),
    }
}

async fn get(f: &Front, path: &str, cookie: &str) -> Answer {
    send(f.addr, "GET", path, cookie, "").await
}

async fn put(f: &Front, path: &str, body: Value) -> Answer {
    send(f.addr, "PUT", path, ADMIN, &body.to_string()).await
}

async fn delete(f: &Front, path: &str) -> Answer {
    send(f.addr, "DELETE", path, ADMIN, "").await
}

fn row<'a>(body: &'a Value, slot: &str) -> &'a Value {
    body["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["slot"] == slot)
        .unwrap()
}

fn file_of(f: &Front) -> PathBuf {
    f.dir.join(FILE)
}

#[tokio::test]
async fn flag_off_is_404_for_every_method_signed_out_included() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), false, false).await;
    for path in [
        SLOTS,
        STATUS,
        "/api/providers/slots/fast_worker",
        "/api/providers/slots/bogus",
    ] {
        for method in ["GET", "PUT", "DELETE", "POST", "PATCH"] {
            for cookie in [ADMIN, MEMBER, ""] {
                let a = send(f.addr, method, path, cookie, "{}").await;
                assert_eq!(a.status, 404, "{method} {path} [{cookie}]");
                assert_eq!(a.body, json!({"error": "not found"}), "{method} {path}");
            }
        }
    }
    assert!(!file_of(&f).exists());
    let features = get(&f, "/api/features", ADMIN).await;
    assert_eq!(features.status, 200);
    assert_ne!(features.body["flags"]["aiSlots"], true);
}

#[tokio::test]
async fn the_ai_slots_flag_is_published_and_needs_ai_providers() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true, true).await;
    for cookie in [ADMIN, MEMBER] {
        let features = get(&f, "/api/features", cookie).await;
        assert_eq!(features.body["flags"]["aiSlots"], true, "{}", features.body);
    }
    assert_eq!(get(&f, SLOTS, ADMIN).await.body["routingActive"], true);
    let dir2 = tempfile::tempdir().unwrap();
    seed(dir2.path());
    let off = front(dir2.path(), true, false).await;
    assert_ne!(
        get(&off, "/api/features", MEMBER).await.body["flags"]["aiSlots"],
        true
    );
    assert_eq!(get(&off, SLOTS, ADMIN).await.body["routingActive"], false);
    let addr: std::net::SocketAddr = "127.0.0.1:1".parse().unwrap();
    let env = env_map(dir.path(), addr, false, true);
    let refused = Config::from_lookup(|k| env.get(k).cloned()).err().unwrap();
    assert!(refused.contains("NOEVIA_FEATURE_AI_SLOTS"), "{refused}");
}

#[tokio::test]
async fn auth_and_methods() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true, false).await;
    assert_eq!(get(&f, SLOTS, "").await.status, 401);
    assert_eq!(get(&f, STATUS, "").await.status, 401);
    for (method, path, allow) in [
        ("POST", SLOTS, "get, put, delete"),
        ("PATCH", SLOTS, "get, put, delete"),
        ("GET", "/api/providers/slots/fast_worker", "put, delete"),
        ("POST", "/api/providers/slots/fast_worker", "put, delete"),
        ("PUT", STATUS, "get"),
        ("DELETE", STATUS, "get"),
    ] {
        let a = send(f.addr, method, path, ADMIN, "{}").await;
        assert_eq!(a.status, 405, "{method} {path}");
        assert!(
            a.head.contains(&format!("allow: {allow}")),
            "{method} {path}: {}",
            a.head
        );
    }
    for (method, path) in [
        ("PUT", SLOTS),
        ("DELETE", "/api/providers/slots?generation=0&confirm=all"),
        ("PUT", "/api/providers/slots/fast_worker"),
        ("DELETE", "/api/providers/slots/fast_worker?generation=0"),
    ] {
        let a = send(
            f.addr,
            method,
            path,
            MEMBER,
            r#"{"generation":0,"slots":{}}"#,
        )
        .await;
        assert_eq!(a.status, 403, "{method} {path}");
        assert_eq!(a.body, json!({"error": "administrator required"}));
    }
    assert_eq!(get(&f, "/api/providers/slots/a/b", ADMIN).await.status, 404);
    // `slots` never reaches the provider registry's edit or remove.
    let providers = get(&f, "/api/providers", ADMIN).await;
    assert!(providers.body["providers"]
        .as_array()
        .unwrap()
        .iter()
        .all(|p| p["id"] != "slots"));
    assert!(!file_of(&f).exists());
}

#[tokio::test]
async fn admin_read_is_seeded_from_auto_roles_and_lists_nine_rows() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true, false).await;
    let a = get(&f, SLOTS, ADMIN).await;
    assert_eq!(a.status, 200);
    assert_eq!(a.body["generation"], 0);
    assert_eq!(a.body["routingActive"], false);
    let names: Vec<&str> = a.body["slots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["slot"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "system_one",
            "retrieval",
            "fast_worker",
            "code_rag",
            "creative",
            "sota_local",
            "image_gen",
            "design_3d",
            "cloud_frontier"
        ]
    );
    for (slot, source, model) in [
        ("fast_worker", "seeded", json!("model-a")),
        ("sota_local", "seeded", json!("model-b")),
        ("code_rag", "seeded", json!("model-c")),
        ("creative", "unset", Value::Null),
        ("system_one", "unset", Value::Null),
        ("retrieval", "unset", Value::Null),
        ("cloud_frontier", "unset", Value::Null),
    ] {
        let r = row(&a.body, slot);
        assert_eq!(r["source"], source, "{slot}");
        assert_eq!(r["modelId"], model, "{slot}");
    }
    let fw = row(&a.body, "fast_worker");
    assert_eq!(fw["providerId"], "default");
    assert_eq!(fw["driver"], "noevia-engine");
    assert_eq!(fw["enabled"], true);
    // The catalogue was never polled: unknown, not missing.
    assert_eq!(fw["modelKnown"], Value::Null);
    assert_eq!(fw["problems"], json!([]));
    assert_eq!(fw["policy"]["devicePin"], "gpu1");
    assert_eq!(fw["policy"]["residency"], "resident");
    assert_eq!(
        row(&a.body, "sota_local")["policy"]["plannerDelegateSlot"],
        "fast_worker"
    );
}

#[tokio::test]
async fn member_redaction_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true, false).await;
    // A private (administrator-only) row on creative: its model is hidden from members.
    let created = send(
        f.addr,
        "POST",
        "/api/providers",
        ADMIN,
        r#"{"label":"Private box","baseUrl":"http://127.0.0.1:9/v1","driver":"openai-compatible"}"#,
    )
    .await;
    assert_eq!(created.status, 200, "{}", created.body);
    let private_id = created.body["id"].as_str().unwrap().to_owned();
    let w = put(
        &f,
        SLOTS,
        json!({"generation": 0, "slots": {"creative": {"providerId": private_id, "modelId": "model-p"}}}),
    )
    .await;
    assert_eq!(w.status, 200, "{}", w.body);
    let m = get(&f, SLOTS, MEMBER).await;
    assert_eq!(m.status, 200);
    let engine = json!({"kind": "local", "label": "Noevia engine"});
    let unset = |slot: &str, residency: &str| json!({"slot": slot, "enabled": false, "answeredBy": null, "modelId": null, "residency": residency});
    assert_eq!(
        m.body,
        json!({"slots": [
            unset("system_one", "resident"),
            unset("retrieval", "resident"),
            {"slot": "fast_worker", "enabled": true, "answeredBy": engine, "modelId": "model-a", "residency": "resident"},
            {"slot": "code_rag", "enabled": true, "answeredBy": engine, "modelId": "model-c", "residency": "resident"},
            {"slot": "creative", "enabled": true, "answeredBy": {"kind": "local", "label": "OpenAI-compatible"}, "modelId": null, "residency": "on_demand"},
            {"slot": "sota_local", "enabled": true, "answeredBy": engine, "modelId": "model-b", "residency": "on_demand"},
            unset("image_gen", "job_only"),
            unset("design_3d", "job_only"),
            unset("cloud_frontier", "on_demand"),
        ]})
    );
    let text = m.body.to_string();
    for hidden in [
        "providerId",
        "policy",
        "problems",
        "generation",
        "devicePin",
        "prov-",
        A,
    ] {
        assert!(!text.contains(hidden), "member view leaks {hidden}");
    }
    let s = get(&f, STATUS, MEMBER).await;
    assert_eq!(s.status, 200);
    assert_eq!(s.body.as_object().unwrap().len(), 1);
    for r in s.body["slots"].as_array().unwrap() {
        let keys: Vec<&String> = r.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["slot", "state"]);
    }
}

#[tokio::test]
async fn writes_are_cas_and_resets_return_to_the_seed() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true, false).await;
    let a = put(
        &f,
        SLOTS,
        json!({"generation": 0, "slots": {"code_rag": {"policy": {"maxSwapWaitMs": 5000}}}}),
    )
    .await;
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!(a.body["generation"], 1);
    assert_eq!(row(&a.body, "code_rag")["source"], "stored");
    assert_eq!(row(&a.body, "code_rag")["policy"]["maxSwapWaitMs"], 5000);
    let stored: Value = serde_json::from_slice(&std::fs::read(file_of(&f)).unwrap()).unwrap();
    assert_eq!(stored["version"], 1);
    assert_eq!(stored["generation"], 1);
    assert_eq!(stored["updatedBy"], A);
    assert_eq!(stored["slots"].as_object().unwrap().len(), 1);

    let stale = put(&f, SLOTS, json!({"generation": 0, "slots": {}})).await;
    assert_eq!(stale.status, 409);
    assert_eq!(
        stale.body,
        json!({"error": "slots changed", "code": "stale_generation", "generation": 1})
    );
    let missing = put(&f, SLOTS, json!({"slots": {}})).await;
    assert_eq!(
        (missing.status, &missing.body["code"]),
        (400, &json!("generation_required"))
    );

    let one = put(
        &f,
        "/api/providers/slots/fast_worker",
        json!({"generation": 1, "enabled": false}),
    )
    .await;
    assert_eq!(one.status, 200, "{}", one.body);
    assert_eq!(one.body["generation"], 2);
    assert_eq!(row(&one.body, "fast_worker")["enabled"], false);

    let no_gen = delete(&f, "/api/providers/slots/fast_worker").await;
    assert_eq!(
        (no_gen.status, &no_gen.body["code"]),
        (400, &json!("generation_required"))
    );
    let reset = delete(&f, "/api/providers/slots/fast_worker?generation=2").await;
    assert_eq!(reset.status, 200, "{}", reset.body);
    assert_eq!(reset.body["generation"], 3);
    assert_eq!(row(&reset.body, "fast_worker")["source"], "seeded");
    assert_eq!(row(&reset.body, "fast_worker")["enabled"], true);
    let stale_reset = delete(&f, "/api/providers/slots/fast_worker?generation=2").await;
    assert_eq!(stale_reset.status, 409);

    let unconfirmed = delete(&f, "/api/providers/slots?generation=3").await;
    assert_eq!(
        (unconfirmed.status, &unconfirmed.body["code"]),
        (400, &json!("confirm_required"))
    );
    assert!(file_of(&f).exists());
    let all = delete(&f, "/api/providers/slots?generation=3&confirm=all").await;
    assert_eq!(all.status, 200, "{}", all.body);
    assert_eq!(all.body["generation"], 0);
    assert!(!file_of(&f).exists());
    assert_eq!(row(&all.body, "code_rag")["source"], "seeded");
}

#[tokio::test]
async fn two_racing_writers_one_gets_409() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true, false).await;
    for round in 0..5u64 {
        let body_a = json!({"generation": round, "slots": {"creative": {"policy": {"minComplexityThreshold": 10}}}});
        let body_b = json!({"generation": round, "slots": {"creative": {"policy": {"minComplexityThreshold": 20}}}});
        let (a, b) = tokio::join!(put(&f, SLOTS, body_a), put(&f, SLOTS, body_b));
        let mut statuses = [a.status, b.status];
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 409], "round {round}");
        let loser = if a.status == 409 { &a } else { &b };
        assert_eq!(loser.body["code"], "stale_generation");
        assert_eq!(loser.body["generation"], round + 1);
        let winner = if a.status == 200 { &a } else { &b };
        let now = get(&f, SLOTS, ADMIN).await;
        assert_eq!(now.body["generation"], round + 1);
        assert_eq!(
            row(&now.body, "creative")["policy"]["minComplexityThreshold"],
            row(&winner.body, "creative")["policy"]["minComplexityThreshold"]
        );
    }
    // No staged file is left behind.
    let leftovers: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(FILE) && n != FILE)
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[tokio::test]
async fn reads_never_write() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true, false).await;
    let roles = dir.path().join("users").join(A).join("auto-roles.json");
    let roles_before = std::fs::metadata(&roles).unwrap().modified().unwrap();
    // Absent file: every read answers from the seed and nothing is created.
    for cookie in [ADMIN, MEMBER] {
        assert_eq!(get(&f, SLOTS, cookie).await.status, 200);
        assert_eq!(get(&f, STATUS, cookie).await.status, 200);
    }
    assert!(!file_of(&f).exists());
    let w = put(
        &f,
        SLOTS,
        json!({"generation": 0, "slots": {"creative": {"policy": {"minComplexityThreshold": 50}}}}),
    )
    .await;
    assert_eq!(w.status, 200);
    let before = std::fs::metadata(file_of(&f)).unwrap().modified().unwrap();
    let bytes = std::fs::read(file_of(&f)).unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    for cookie in [ADMIN, MEMBER] {
        assert_eq!(get(&f, SLOTS, cookie).await.status, 200);
        assert_eq!(get(&f, STATUS, cookie).await.status, 200);
    }
    assert_eq!(
        std::fs::metadata(file_of(&f)).unwrap().modified().unwrap(),
        before
    );
    assert_eq!(std::fs::read(file_of(&f)).unwrap(), bytes);
    assert_eq!(
        std::fs::metadata(&roles).unwrap().modified().unwrap(),
        roles_before
    );
    // A refused write writes nothing either.
    let refused = put(
        &f,
        SLOTS,
        json!({"generation": 1, "slots": {"fast_worker": {"policy": {"devicePin": "npu"}}}}),
    )
    .await;
    assert_eq!(refused.status, 400);
    assert_eq!(
        std::fs::metadata(file_of(&f)).unwrap().modified().unwrap(),
        before
    );
}

#[tokio::test]
async fn refusals_over_http() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true, false).await;
    let cases = [
        (
            SLOTS,
            json!({"generation": 0, "slots": {"bogus": {}}}),
            "unknown_slot",
            "",
        ),
        (
            "/api/providers/slots/bogus",
            json!({"generation": 0}),
            "unknown_slot",
            "",
        ),
        (
            SLOTS,
            json!({"generation": 0, "slots": {"fast_worker": {"providerId": "prov-nope", "modelId": "model-a"}}}),
            "unknown_provider",
            "providerId",
        ),
        (
            "/api/providers/slots/code_rag",
            json!({"generation": 0, "policy": {"devicePin": "gpu1"}}),
            "device_conflict",
            "policy.devicePin",
        ),
        (
            "/api/providers/slots/creative",
            json!({"generation": 0, "policy": {"idleTtlSeconds": 5}}),
            "ttl_range",
            "policy.idleTtlSeconds",
        ),
        (
            "/api/providers/slots/fast_worker",
            json!({"generation": 0, "policy": {"residency": "job_only"}}),
            "residency_not_allowed",
            "policy.residency",
        ),
    ];
    for (path, body, code, field) in cases {
        let a = put(&f, path, body.clone()).await;
        assert_eq!(a.status, 400, "{path} {body}");
        assert_eq!(a.body["code"], code, "{path} {body}");
        if !field.is_empty() {
            assert_eq!(a.body["field"], field, "{path} {body}");
        }
    }
    let invalid = send(f.addr, "PUT", SLOTS, ADMIN, "{not json").await;
    assert_eq!(
        (invalid.status, &invalid.body["code"]),
        (400, &json!("invalid_body"))
    );
    let big = format!(
        r#"{{"generation":0,"slots":{{}},"pad":"{}"}}"#,
        "x".repeat(70 * 1024)
    );
    let too_large = send(f.addr, "PUT", SLOTS, ADMIN, &big).await;
    assert_eq!(too_large.status, 413);
    assert_eq!(too_large.body["code"], "body_too_large");
    assert!(!file_of(&f).exists(), "a refusal wrote the file");
}

#[tokio::test]
async fn a_damaged_file_is_never_overwritten_except_by_a_confirmed_reset() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true, false).await;
    std::fs::write(file_of(&f), b"{ damaged").unwrap();
    let r = get(&f, SLOTS, ADMIN).await;
    assert_eq!((r.status, &r.body["code"]), (500, &json!("slots_damaged")));
    let w = put(&f, SLOTS, json!({"generation": 0, "slots": {}})).await;
    assert_eq!((w.status, &w.body["code"]), (500, &json!("slots_damaged")));
    assert_eq!(std::fs::read(file_of(&f)).unwrap(), b"{ damaged");
    let reset = delete(&f, "/api/providers/slots?generation=0&confirm=all").await;
    assert_eq!(reset.status, 200, "{}", reset.body);
    assert!(!file_of(&f).exists());
}

#[tokio::test]
async fn status_reports_configured_state_without_probing() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let f = front(dir.path(), true, false).await;
    let s = get(&f, STATUS, ADMIN).await;
    assert_eq!(s.status, 200);
    assert!(s.body["checkedAt"].as_u64().unwrap() > 0);
    // No engine facts read in this process: no devices, nothing marked unavailable for a lane.
    assert_eq!(s.body["devices"], json!([]));
    let state = |slot: &str| row(&s.body, slot)["state"].as_str().unwrap().to_owned();
    assert_eq!(state("fast_worker"), "resident");
    assert_eq!(state("sota_local"), "idle_unloaded");
    assert_eq!(state("creative"), "unset");
    assert_eq!(row(&s.body, "code_rag")["lane"], "gpu0");
    assert_eq!(row(&s.body, "code_rag")["busyWith"], Value::Null);
}
