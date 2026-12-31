//! End-to-end tests for Builder H11b (noevia Rust server half of Fault-2 Triple Wall):
//!   (a) Pre-`fork_door` principal + Diary-taint gate blocks Diary-tainted requests/sessions
//!       with hard `403 diary_tainted_external_refused` BEFORE reaching `fork_door::serve_door`.
//!   (b) Explicit Diary route table matches `routes::DIARY_ROUTES`, `legacy_proxy.rs`, and
//!       `server_diary::Route::from_path`, and fails closed on unknown `/api/diary/foo`.
//!   (c) Sticky `used_diary` propagation in `chat_prepare::modes` and `chat_provider` preserves
//!       Diary taint across mode/provider switches and chat resume and refuses cloud dispatch.
//!
//! Synthetic temp fixtures only; zero real Diary reads or external network calls.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use chat_prepare::modes::{Modes, ModesTurn, Reply, Seam, Step};
use http_body_util::BodyExt;
use js_json::{wtf16, JValue};
use noevia_server::{
    chat_graph, fork_door, hermes_diary_bridge, identity, legacy_proxy, routes, serve, App,
};
use serde_json::Value;
use server_auth::js::digest;
use server_store::{db_path, rusqlite::Connection};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tower::ServiceExt;

const MAIN_HOST: &str = "noevia.example.test";
const MAIN_ORIGIN: &str = "https://noevia.example.test";
const DOOR_HOST: &str = "fork.example.test";
const DOOR_ORIGIN: &str = "https://fork.example.test";
const OWNER_ID: &str = "00000000-0000-4000-8000-000000000001";
const MEMBER_ID: &str = "00000000-0000-4000-8000-000000000003";
const RIGHT_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nsynthetic-h11b-key\n";
const RIGHT_HOST: &str =
    "fork-door ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAISyntheticForkDoorHostKey00000000000000\n";

fn write_mode(dir: &Path, name: &str, text: &str, mode: u32) -> String {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
    p.display().to_string()
}

fn install_fake_ssh(bin_dir: &Path, seen_file: &Path) {
    let seen_s = seen_file.display().to_string();
    let script = format!(
        r#"#!/usr/bin/env python3
import sys
while True:
    raw = b""
    while b"\r\n\r\n" not in raw:
        chunk = sys.stdin.buffer.read1(4096)
        if not chunk:
            sys.exit(0)
        raw += chunk
    with open("{seen_s}", "a") as f:
        f.write(raw.decode("latin1").split("\r\n", 1)[0] + "\n")
    sys.stdout.buffer.write(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nfork")
    sys.stdout.buffer.flush()
"#
    );
    write_mode(bin_dir, "ssh", &script, 0o755);
}

fn seed_user_and_session(
    db: &Connection,
    uid: &str,
    username: &str,
    role: &str,
    session_token: &str,
    csrf_token: &str,
    now_ms: i64,
) {
    let norm = username.to_ascii_lowercase();
    db.execute(
        "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) \
         VALUES(?1,?2,?3,?2,?4,'unused',?5,?6,?6)",
        (uid, username, norm, role, format!("wa-{uid}"), now_ms),
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip) \
         VALUES(?1,?2,?3,?4,?4,?5,'test-ua','127.0.0.1')",
        (
            digest(session_token),
            uid,
            digest(csrf_token),
            now_ms,
            now_ms + 3_600_000,
        ),
    )
    .unwrap();
}

struct TestFixture {
    app: Arc<App>,
    data_dir: PathBuf,
    _dir: tempfile::TempDir,
}

fn boot_fixture(bin_dir: Option<&Path>, extra: &[(&str, &str)]) -> TestFixture {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let web = dir.path().join("web");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&web).unwrap();
    std::fs::write(web.join("index.html"), "<!doctype html><title>App</title>\n").unwrap();

    let key_file = write_mode(dir.path(), "fork.key", RIGHT_KEY, 0o400);
    let host_file = write_mode(dir.path(), "fork.host", RIGHT_HOST, 0o444);
    let path_env = bin_dir.map_or_else(
        || "/usr/bin:/bin".into(),
        |b| format!("{}:/usr/bin:/bin", b.display()),
    );

    let mut env: HashMap<String, String> = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM".into(), "http://127.0.0.1:9".into()),
        ("UI_DATA_DIR".into(), data.display().to_string()),
        ("NOEVIA_WEB_DIST".into(), web.display().to_string()),
        ("NOEVIA_FRONT_ONLY".into(), "1".into()),
        ("PUBLIC_ORIGIN".into(), MAIN_ORIGIN.into()),
        ("PATH".into(), path_env),
        (fork_door::ENABLE_ENV.into(), "1".into()),
        (fork_door::ACCOUNT_ENV.into(), OWNER_ID.into()),
        (fork_door::HOST_ENV.into(), DOOR_HOST.into()),
        (fork_door::ORIGIN_ENV.into(), DOOR_ORIGIN.into()),
        (fork_door::MAIN_ORIGIN_ENV.into(), MAIN_ORIGIN.into()),
        (fork_door::SSH_ENV.into(), "forkbridge@127.0.0.1:22".into()),
        (fork_door::KEY_FILE_ENV.into(), key_file),
        (fork_door::HOST_KEY_FILE_ENV.into(), host_file),
    ]);
    for (k, v) in extra {
        env.insert((*k).into(), (*v).into());
    }
    let boot_ctx = boot_schema::Context::from_lookup(|k: &str| env.get(k).cloned());
    boot_schema::ensure(&data, &boot_ctx, &mut |buf| {
        use rand_core::RngCore;
        rand_core::OsRng.fill_bytes(buf);
    })
    .unwrap();
    let db = Connection::open(db_path(&data)).unwrap();
    let now_ms = identity::now_ms();
    seed_user_and_session(
        &db,
        OWNER_ID,
        "owner",
        "admin",
        "owner-sess",
        "owner-csrf",
        now_ms,
    );
    seed_user_and_session(
        &db,
        MEMBER_ID,
        "member",
        "member",
        "member-sess",
        "member-csrf",
        now_ms,
    );
    drop(db);
    let config = noevia_server::config::Config::from_lookup(|k| env.get(k).cloned()).unwrap();
    let app = App::new(config);
    TestFixture {
        app,
        data_dir: data,
        _dir: dir,
    }
}

fn home_peer() -> SocketAddr {
    "127.0.0.1:50000".parse().unwrap()
}

async fn send(app: &Arc<App>, mut req: Request<Body>) -> axum::response::Response {
    req.extensions_mut().insert(axum::extract::ConnectInfo(serve::Conn {
        peer: home_peer(),
        local: Some("127.0.0.1:3000".parse().unwrap()),
    }));
    noevia_server::router(Arc::clone(app))
        .oneshot(req)
        .await
        .unwrap()
}

fn extract_cookie(res: &axum::response::Response, name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    for v in res.headers().get_all(header::SET_COOKIE) {
        if let Ok(s) = v.to_str() {
            if let Some(rest) = s.strip_prefix(&prefix) {
                return rest.split(';').next().map(str::to_owned);
            }
        }
    }
    None
}

async fn body_json(res: axum::response::Response) -> (StatusCode, Value) {
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

async fn mint_door_cookie(app: &Arc<App>, sess: &str, csrf: &str) -> String {
    let start = send(
        app,
        Request::builder()
            .method(Method::GET)
            .uri(fork_door::START_PATH)
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "none")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(start.status(), StatusCode::SEE_OTHER);
    let loc = start
        .headers()
        .get(header::LOCATION)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let prefix = format!("{MAIN_ORIGIN}{}?", fork_door::CONTINUE_HASH_PATH);
    let nonce_hash = loc
        .strip_prefix(&prefix)
        .unwrap()
        .strip_prefix("n=")
        .unwrap()
        .to_owned();
    let nonce_cookie = extract_cookie(&start, fork_door::NONCE_COOKIE).unwrap();

    let ticket_res = send(
        app,
        Request::builder()
            .method(Method::POST)
            .uri(fork_door::TICKET_PATH)
            .header(header::HOST, MAIN_HOST)
            .header(header::ORIGIN, MAIN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-csrf-token", csrf)
            .header(
                header::COOKIE,
                format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}"),
            )
            .body(Body::from(
                serde_json::json!({ "nonce_hash": nonce_hash }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    let (ticket_status, ticket_json) = body_json(ticket_res).await;
    assert_eq!(ticket_status, StatusCode::OK);
    let ticket = ticket_json["ticket"].as_str().unwrap().to_owned();

    let ex_res = send(
        app,
        Request::builder()
            .method(Method::POST)
            .uri(fork_door::EXCHANGE_PATH)
            .header(header::HOST, DOOR_HOST)
            .header(header::ORIGIN, MAIN_ORIGIN)
            .header("sec-fetch-site", "same-site")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(
                header::COOKIE,
                format!("{}={nonce_cookie}", fork_door::NONCE_COOKIE),
            )
            .body(Body::from(format!("ticket={ticket}")))
            .unwrap(),
    )
    .await;
    assert_eq!(ex_res.status(), StatusCode::OK);
    extract_cookie(&ex_res, fork_door::DOOR_COOKIE).unwrap()
}

fn assert_tainted_403(status: StatusCode, json: &Value, label: &str) {
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "{label}: expected 403, got {status} body={json}"
    );
    assert_eq!(
        json["code"].as_str(),
        Some("diary_tainted_external_refused"),
        "{label}: expected diary_tainted_external_refused, got {json}"
    );
}

/// Deliverable 1: Pre-`fork_door` principal + Diary-taint gate blocks Diary-tainted requests and
/// live Door sessions with `403 diary_tainted_external_refused` BEFORE `fork_door::serve_door`.
#[tokio::test]
async fn pre_fork_door_taint_gate_blocks_before_serve_door() {
    let bin = tempfile::tempdir().unwrap();
    let seen_file = bin.path().join("ssh-seen.txt");
    install_fake_ssh(bin.path(), &seen_file);

    let f = boot_fixture(Some(bin.path()), &[]);
    let door_cookie = mint_door_cookie(&f.app, "owner-sess", "owner-csrf").await;
    let cookie_hdr = format!("{}={door_cookie}", fork_door::DOOR_COOKIE);

    // Control: untainted owner reaches `fork_door::serve_door` and the fake SSH upstream.
    let ok_res = send(
        &f.app,
        Request::builder()
            .method(Method::GET)
            .uri("/")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .header(header::COOKIE, &cookie_hdr)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(ok_res.status(), StatusCode::OK, "untainted control must pass");
    let before_taint_seen = std::fs::read_to_string(&seen_file).unwrap_or_default();
    assert!(
        before_taint_seen.contains("GET / HTTP/1.1"),
        "untainted control must reach fake ssh upstream"
    );

    // Mark OWNER_ID whole-account Diary-tainted.
    let now = identity::now_ms();
    f.app
        .hermes_diary_bridge
        .test_set_tenant_taint_times_for_verification(
            &f.data_dir,
            OWNER_ID,
            now,
            now + 3_600_000,
        );

    // 1. Live Door session hitting `/` or `/api/threads` MUST return 403 BEFORE `serve_door`.
    for (label, uri) in [
        ("tainted door root", "/"),
        ("tainted door api", "/api/threads"),
    ] {
        let res = send(
            &f.app,
            Request::builder()
                .method(Method::GET)
                .uri(uri)
                .header(header::HOST, DOOR_HOST)
                .header("sec-fetch-site", "same-origin")
                .header("sec-fetch-mode", "navigate")
                .header("sec-fetch-dest", "document")
                .header(header::COOKIE, &cookie_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let (status, json) = body_json(res).await;
        assert_tainted_403(status, &json, label);
    }

    // 2. WebSocket upgrade on Door host with live session MUST return 403 BEFORE `serve_door`.
    let ws_res = send(
        &f.app,
        Request::builder()
            .method(Method::GET)
            .uri("/ws")
            .header(header::HOST, DOOR_HOST)
            .header(header::ORIGIN, DOOR_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONNECTION, "Upgrade")
            .header(header::UPGRADE, "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .header(header::COOKIE, &cookie_hdr)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let (ws_status, ws_json) = body_json(ws_res).await;
    assert_tainted_403(ws_status, &ws_json, "tainted door websocket");

    // 2b. Malformed lineage header on Door host with live session MUST also return 403.
    let bad_lin_res = send(
        &f.app,
        Request::builder()
            .method(Method::GET)
            .uri("/api/threads")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header(hermes_diary_bridge::HERMES_SESSION_ID_HEADER, "bad lineage value!")
            .header(header::COOKIE, &cookie_hdr)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let (bl_status, bl_json) = body_json(bad_lin_res).await;
    assert_tainted_403(bl_status, &bl_json, "tainted door malformed lineage header");

    // 3. Handover endpoints (`/_door/start`, `/_door/exchange`, and main-host `/api/continue/ticket`)
    //    and unauthenticated Door-host requests MUST return 403 while tainted.
    let start_res = send(
        &f.app,
        Request::builder()
            .method(Method::GET)
            .uri(fork_door::START_PATH)
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "none")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let (start_status, start_json) = body_json(start_res).await;
    assert_tainted_403(start_status, &start_json, "tainted door start");

    let unauth_res = send(
        &f.app,
        Request::builder()
            .method(Method::GET)
            .uri("/")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "none")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let (unauth_status, unauth_json) = body_json(unauth_res).await;
    assert_tainted_403(unauth_status, &unauth_json, "tainted door unauthenticated");

    // Even if an untainted third-party member attaches their main cookie on the Door host,
    // it MUST NOT mask the door-owner taint.
    let member_cookie_res = send(
        &f.app,
        Request::builder()
            .method(Method::GET)
            .uri("/")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .header(
                header::COOKIE,
                format!(
                    "__Host-noevia_session=member-sess; __Host-noevia_csrf=member-csrf; {cookie_hdr}"
                ),
            )
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let (mc_status, mc_json) = body_json(member_cookie_res).await;
    assert_tainted_403(mc_status, &mc_json, "member cookie cannot mask tainted door owner");

    let ticket_res = send(
        &f.app,
        Request::builder()
            .method(Method::POST)
            .uri(fork_door::TICKET_PATH)
            .header(header::HOST, MAIN_HOST)
            .header(header::ORIGIN, MAIN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-csrf-token", "owner-csrf")
            .header(
                header::COOKIE,
                "__Host-noevia_session=owner-sess; __Host-noevia_csrf=owner-csrf",
            )
            .body(Body::from(r#"{"nonce_hash":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#))
            .unwrap(),
    )
    .await;
    let (tk_status, tk_json) = body_json(ticket_res).await;
    assert_tainted_403(tk_status, &tk_json, "tainted main-host ticket");

    // Zero new SSH/upstream hits occurred after taint was activated.
    let after_taint_seen = std::fs::read_to_string(&seen_file).unwrap_or_default();
    assert_eq!(
        after_taint_seen, before_taint_seen,
        "tainted requests must NEVER reach fork_door::serve_door / SSH upstream"
    );
}

/// Deliverable 2: Explicit Diary route table matches `routes::DIARY_ROUTES`, `legacy_proxy.rs`,
/// and `server_diary::Route::from_path`, fails closed on unregistered `/api/diary/foo`, and
/// refuses unknown/non-conditional Diary routes with `403` through the live router when tainted.
#[tokio::test]
async fn explicit_diary_route_table_parity_and_rejects_unknown_foo() {
    // 1. Exact parity with `routes::DIARY_ROUTES` and `TAINTED_CONDITIONAL_EGRESS_GATED_ROUTES`.
    assert_eq!(
        legacy_proxy::verify_diary_route_table_parity(routes::DIARY_ROUTES),
        Ok(())
    );

    // 2. Unregistered `/api/diary/foo` fails the parity check cleanly (fail closed).
    let mut extended = routes::DIARY_ROUTES.to_vec();
    extended.push("/api/diary/foo");
    let parity_err = legacy_proxy::verify_diary_route_table_parity(&extended)
        .expect_err("unregistered /api/diary/foo must fail route-table parity");
    assert!(
        parity_err.contains("/api/diary/foo"),
        "parity failure must identify /api/diary/foo: {parity_err}"
    );

    // 3. Explicit conditional lookup admits ONLY the 5 canonical read-only routes backed by
    //    `server_diary::Route::from_path`, and rejects `/api/diary/foo` and subpath/case variants.
    for ok in [
        "/api/diary/today",
        "/api/diary/source",
        "/api/diary/files",
        "/api/diary/on-this-day",
        "/api/diary/storage-status",
    ] {
        assert!(legacy_proxy::is_explicit_conditional_diary_route(ok), "{ok}");
        assert!(server_diary::Route::from_path(ok).is_some(), "{ok}");
    }
    for denied in [
        "/api/diary/foo",
        "/api/diary/today/sub",
        "/api/diary/today/",
        "/API/DIARY/TODAY",
        "/api/diary/storage-import",
        "/api/diary/entries/edit",
        "/api/diary/exchanges",
        "/api/diary/context",
    ] {
        assert!(
            !legacy_proxy::is_explicit_conditional_diary_route(denied),
            "must reject {denied}"
        );
        assert!(
            !legacy_proxy::is_canonical_tainted_path_allowed(denied, true),
            "must deny {denied}"
        );
    }

    // 4. Live router refuses `/api/diary/foo`, `/api/diary/today/sneaky`, and write routes with
    //    `403 diary_tainted_external_refused` when OWNER_ID is tainted.
    let f = boot_fixture(None, &[]);
    let now = identity::now_ms();
    f.app
        .hermes_diary_bridge
        .test_set_tenant_taint_times_for_verification(
            &f.data_dir,
            OWNER_ID,
            now,
            now + 3_600_000,
        );

    for (method, path) in [
        (Method::GET, "/api/diary/foo"),
        (Method::POST, "/api/diary/foo"),
        (Method::GET, "/api/diary/today/sneaky"),
        (Method::POST, "/api/diary/storage-import"),
        (Method::POST, "/api/diary/entries/edit"),
        (Method::GET, "/api/diary/exchanges"),
    ] {
        let res = send(
            &f.app,
            Request::builder()
                .method(method.clone())
                .uri(path)
                .header(header::HOST, MAIN_HOST)
                .header(header::ORIGIN, MAIN_ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", "owner-csrf")
                .header(
                    header::COOKIE,
                    "__Host-noevia_session=owner-sess; __Host-noevia_csrf=owner-csrf",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let (status, json) = body_json(res).await;
        assert_tainted_403(status, &json, &format!("{method} {path}"));
    }
}

/// Deliverable 3: Sticky `used_diary` propagation in `modes.rs` and `chat_provider.rs` survives
/// transcript/archive truncation, chat resume with empty client history, `allowCloud: true` hints,
/// and mode/provider switches without ever allowing cloud dispatch.
#[tokio::test]
async fn sticky_used_diary_propagates_across_modes_and_chat_provider() {
    let f = boot_fixture(None, &[]);
    server_projects::store::ensure_user_dir(&f.data_dir, OWNER_ID).unwrap();
    let user_dir = f.data_dir.join("users").join(OWNER_ID);

    // Seed a synthetic non-Diary-space chat that invoked a Diary tool in an archived turn,
    // trigger sticky mark persistence via `chat_graph::used_diary`, then delete the archive
    // so ONLY the durable sticky disk mark remains (simulating resume after history truncation).
    let tainted_chat = "chat-resumed-after-diary";
    let clean_chat = "chat-never-touched-diary";
    let archive_path = user_dir.join(format!("history-{tainted_chat}.archive.jsonl"));
    std::fs::write(
        &archive_path,
        "{\"role\":\"assistant\",\"content\":\"\",\"toolCalls\":[{\"name\":\"diary_search\"}]}\n",
    )
    .unwrap();
    assert!(chat_graph::used_diary(&f.data_dir, OWNER_ID, tainted_chat));
    std::fs::remove_file(&archive_path).unwrap();
    assert!(
        chat_graph::used_diary(&f.data_dir, OWNER_ID, tainted_chat),
        "sticky Diary mark must remain true after archive deletion"
    );
    assert!(
        !chat_graph::used_diary(&f.data_dir, OWNER_ID, clean_chat),
        "clean control chat must remain untainted"
    );

    // Part A: `chat_prepare::modes::Modes` with server-derived `used_diary` keeps the resumed
    // chat strictly local even in `cloud` and `hybrid` modes with empty client history and a
    // stored `allowCloud: true, forceLocal: false` hint.
    let provider =
        wtf16::parse(r#"{"id":"qa-cloud","baseUrl":"https://api.example.invalid/v1"}"#).unwrap();
    let roles = wtf16::parse(r#"{"fast":"local-fast","smart":"local-smart"}"#).unwrap();
    let empty_hist = JValue::Arr(Vec::new());
    let chat_list = wtf16::parse(&format!(
        r#"[{{"id":"{tainted_chat}","allowCloud":true,"forceLocal":false}},{{"id":"{clean_chat}","allowCloud":true,"forceLocal":false}}]"#
    ))
    .unwrap();

    let eval_mode = |mode: &str, chat_id: &str| {
        let settings = wtf16::parse(&format!(
            r#"{{"mode":"{mode}","whenSensitive":"ask","cloud":{{"providerId":"qa-cloud","smart":"cloud-smart","fast":"cloud-fast"}}}}"#
        ))
        .unwrap();
        let cid_val = JValue::from(chat_id);
        let space_val = JValue::from("free");
        let used_diary = chat_graph::used_diary(&f.data_dir, OWNER_ID, chat_id);
        let turn = ModesTurn {
            wants_auto: true,
            project: &JValue::Null,
            list_project: false,
            chat_id: &cid_val,
            space_id: &space_val,
            message: "Resume after mode switch",
            attachments: Some(&[]),
            history: &empty_hist,
            compact_only: false,
            default_provider_id: "default",
            diary_project_id: "cowork-diary-extras",
            user: true,
            open_choice: false,
            used_diary,
        };
        let mut m = Modes::new(turn);
        let mut reply = Reply::Start;
        for _ in 0..40 {
            let step = m.step(reply);
            reply = match step {
                Step::Ask(Seam::Enabled) => Reply::Value(Ok(JValue::Bool(true))),
                Step::Ask(Seam::Settings) => Reply::Value(Ok(settings.clone())),
                Step::Ask(Seam::ChatList(_)) => Reply::Value(Ok(chat_list.clone())),
                Step::Ask(Seam::Provider(_)) => Reply::Value(Ok(provider.clone())),
                Step::Ask(Seam::AutoRoles) => Reply::Value(Ok(roles.clone())),
                Step::Ask(Seam::PreRule(_)) => Reply::Value(Ok(JValue::Null)),
                Step::Ask(Seam::Sensitivity) => {
                    Reply::Value(Ok(JValue::obj([("flagged", JValue::Bool(false))])))
                }
                Step::Ask(Seam::Log(_)) | Step::Ask(Seam::Line(_)) => Reply::Done,
                Step::Ask(Seam::Aborted) => Reply::Value(Ok(JValue::Bool(false))),
                Step::Done(Ok(decided)) => return decided.target.expect("route target"),
                other => panic!("unexpected mode step for {chat_id} ({mode}): {other:?}"),
            };
        }
        panic!("mode evaluation did not terminate");
    };

    for mode in ["cloud", "hybrid"] {
        let tainted_target = eval_mode(mode, tainted_chat);
        assert_eq!(
            tainted_target.route, "local",
            "tainted chat must remain local when switching to mode={mode}"
        );
        assert!(tainted_target.row.is_none());
    }
    let clean_target = eval_mode("cloud", clean_chat);
    assert_eq!(
        clean_target.route, "cloud",
        "untainted control chat may route to cloud"
    );

    // Part B: `chat_provider::setup` refuses cloud/external provider dispatch for the resumed
    // sticky-tainted chat (`Setup::Refused`), whereas the clean control chat passes `plan()`.
    #[cfg(feature = "rust-storage-reads")]
    {
        use noevia_server::chat_provider;

        std::fs::write(
            user_dir.join("providers.json"),
            r#"{"providers":[{"id":"qa-cloud","label":"QA Cloud","baseUrl":"http://127.0.0.1:11434/v1","apiKey":""}]}"#,
        )
        .unwrap();

        let creds = server_auth::Creds::from_headers(
            "POST",
            [
                ("host", MAIN_HOST.as_bytes()),
                (
                    "cookie",
                    b"__Host-noevia_session=owner-sess; __Host-noevia_csrf=owner-csrf".as_slice(),
                ),
                ("x-csrf-token", b"owner-csrf".as_slice()),
                ("origin", MAIN_ORIGIN.as_bytes()),
                ("sec-fetch-site", b"same-origin".as_slice()),
            ],
        );
        let authn = f
            .app
            .identity
            .gate_blocking(&creds, "/api/chat", identity::now_ms())
            .unwrap();

        let mk_frame = |chat_id: &str| {
            let v = js_json::parse(&format!(
                r#"{{"type":"prepared","v":1,"startedAt":1,"model":"qa-model","effort":"default",
"provider":{{"id":"qa-cloud","label":"QA Cloud","localEngine":false,"capabilities":null}},
"upstreamUrl":"http://127.0.0.1:11434/v1/chat/completions","limitScope":"qa","messages":[],
"tools":[],"routes":[],"writes":[],"public":[],"automaticOnlyWrites":[],
"managerEnabled":false,"modelLease":false,
"runtimeLimit":{{"tokens":32768,"source":"Default for hosted providers"}},
"chat":{{"id":"{chat_id}","key":"{chat_id}","grantScope":"chat","grantHolder":null,"recentWrites":[],
"title":{{"chatId":"{chat_id}","firstMessage":"QA","enabled":false}}}},
"turn":{{"message":"QA","streamIdleMs":0}}}}"#
            ))
            .unwrap();
            chat_turn::prepared::Prepared::read(&v).unwrap()
        };

        let tainted_setup = chat_provider::setup(
            &f.app,
            true,
            false,
            &f.data_dir,
            &authn,
            &mk_frame(tainted_chat),
        )
        .await;
        assert!(
            matches!(tainted_setup, chat_provider::Setup::Refused),
            "sticky Diary-tainted chat MUST be refused at chat_provider::setup before any client/network step"
        );

        // Control: clean chat passes `plan()` and reaches `row_client` address validation
        // (`AddressRefused` for loopback 127.0.0.1, NOT `Setup::Refused`!).
        let clean_setup = chat_provider::setup(
            &f.app,
            true,
            false,
            &f.data_dir,
            &authn,
            &mk_frame(clean_chat),
        )
        .await;
        assert!(
            matches!(clean_setup, chat_provider::Setup::AddressRefused(_)),
            "clean control chat should pass plan() and reach address validation rather than diary refusal"
        );
    }
}
