//! Integration tests for `noevia_server::fork_door`. Covers:
//! - switch off = byte-for-byte existing behaviour (incl. HTML `form-action 'self'`)
//! - `form-action` on/off and `/api/features` `"continue":{"origin":"..."}` (owner only, no `exchange_url`)
//! - signed-out policy (`NOEVIA_FORK_DOOR_SIGNED_OUT`, default `start`): ONLY a top-level `GET /` with no query is sent `303` to `/_door/start`, everything else is the neutral `404`; `not_there` answers `GET /` like an unknown path (status, headers, body, size)
//! - neutral `/#/continue?n=<sha256>` handover + `__Host-fork_nonce` (`Path=/`, `Max-Age=300`)
//! - Origin `null` / missing / duplicate, other admin, member, replay, concurrent exchange, double start
//! - odd Hosts (case, trailing dot, default port, duplicate, missing, absolute-form, internal health)
//! - `tunnel` per-client + total rate limits and backoff across rotating `X-Forwarded-For`
//! - Rule A allow list (drops Refresh/Clear-Site-Data/Link/NEL/Report-To; `Connection` cannot drop CSP)
//! - T3 sandbox CSP on file, HTML, and SVG preserved verbatim beside door CSP
//! - immutable hashed `/assets/*` vs `no-store` for `/api/assets/*` & project files, `101` on HTTP refused
//! - end-to-end WebSocket (JSON text echo, binary `0x82` rejected, bad Origin refused, sign-out cut)
//! - hanging DB / stalled reader / stalled writer cut by independent watcher
//! - explicit sign-out & `disable_all` immediate cuts
//! - `POST`/`DELETE /api/auth/door-session` (`204`, `401` gone-already, 6 s retry backoff `"Starting…"`)
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unnecessary_to_owned,
    clippy::useless_format
)]

use axum::body::Body;
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use http_body_util::BodyExt;
use noevia_server::{fork_door, reply, serve, App};
use server_auth::js::digest;
use server_store::{db_path, rusqlite::Connection};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const MAIN_HOST: &str = "noevia.example.test";
const MAIN_ORIGIN: &str = "https://noevia.example.test";
const DOOR_HOST: &str = "fork.example.test";
const DOOR_ORIGIN: &str = "https://fork.example.test";
const OWNER_ID: &str = "00000000-0000-4000-8000-000000000001";
const OTHER_ADMIN_ID: &str = "00000000-0000-4000-8000-000000000002";
const MEMBER_ID: &str = "00000000-0000-4000-8000-000000000003";
const RIGHT_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nsynthetic-fork-key\n";
const RIGHT_HOST: &str =
    "fork-door ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAISyntheticForkDoorHostKey00000000000000\n";

fn write_mode(dir: &Path, name: &str, text: &str, mode: u32) -> String {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
    p.display().to_string()
}

fn install_fake_ssh(bin_dir: &Path, python_body: &str) {
    let script = format!("#!/usr/bin/env python3\n{python_body}\n");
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
        (digest(session_token), uid, digest(csrf_token), now_ms, now_ms + 3_600_000),
    )
    .unwrap();
}

struct Fixture {
    app: Arc<App>,
    _dir: tempfile::TempDir,
}

fn fixture(enabled: bool, bin_dir: Option<&Path>, extra: &[(&str, &str)]) -> Fixture {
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
    ]);
    if enabled {
        env.insert(fork_door::ENABLE_ENV.into(), "1".into());
        env.insert(fork_door::ACCOUNT_ENV.into(), OWNER_ID.into());
        env.insert(fork_door::HOST_ENV.into(), DOOR_HOST.into());
        env.insert(fork_door::ORIGIN_ENV.into(), DOOR_ORIGIN.into());
        env.insert(fork_door::MAIN_ORIGIN_ENV.into(), MAIN_ORIGIN.into());
        env.insert(fork_door::SSH_ENV.into(), "forkbridge@127.0.0.1:22".into());
        env.insert(fork_door::KEY_FILE_ENV.into(), key_file);
        env.insert(fork_door::HOST_KEY_FILE_ENV.into(), host_file);
    }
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
    let now_ms = noevia_server::identity::now_ms();
    seed_user_and_session(&db, OWNER_ID, "owner", "admin", "owner-sess", "owner-csrf", now_ms);
    seed_user_and_session(&db, OTHER_ADMIN_ID, "admin2", "admin", "admin2-sess", "admin2-csrf", now_ms);
    seed_user_and_session(&db, MEMBER_ID, "member", "member", "member-sess", "member-csrf", now_ms);
    drop(db);
    let config = noevia_server::config::Config::from_lookup(|k| env.get(k).cloned()).unwrap();
    let app = App::new(config);
    Fixture { app, _dir: dir }
}

fn home_peer() -> SocketAddr {
    "127.0.0.1:50000".parse().unwrap()
}

async fn send(app: &Arc<App>, peer: SocketAddr, mut req: Request<Body>) -> axum::response::Response {
    req.extensions_mut().insert(axum::extract::ConnectInfo(serve::Conn {
        peer,
        local: Some("127.0.0.1:3000".parse().unwrap()),
    }));
    noevia_server::router(Arc::clone(app)).oneshot(req).await.unwrap()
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

async fn start_handover(app: &Arc<App>, fetch_site: &str) -> (String, String) {
    let res = send(
        app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri(fork_door::START_PATH)
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", fetch_site)
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let loc = res
        .headers()
        .get(header::LOCATION)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let prefix = format!("{MAIN_ORIGIN}{}?", fork_door::CONTINUE_HASH_PATH);
    let rest = loc.strip_prefix(&prefix).unwrap();
    let nonce_hash = rest.strip_prefix("n=").unwrap().to_owned();
    let raw_set = res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|v| v.to_str().ok().filter(|s| s.starts_with(fork_door::NONCE_COOKIE)))
        .unwrap();
    assert!(raw_set.contains("Path=/;"));
    assert!(raw_set.contains("Max-Age=300"));
    assert!(raw_set.contains("HttpOnly"));
    assert!(raw_set.contains("Secure"));
    assert!(raw_set.contains("SameSite=Strict"));
    let nonce_cookie = extract_cookie(&res, fork_door::NONCE_COOKIE).unwrap();
    assert!(!loc.contains(&nonce_cookie));
    assert!(!loc.to_ascii_lowercase().contains("fork"));
    assert_eq!(nonce_hash.len(), 43);
    (nonce_cookie, nonce_hash)
}

async fn mint_ticket_raw(
    app: &Arc<App>,
    sess: &str,
    csrf: &str,
    nonce_hash: &str,
) -> axum::response::Response {
    send(
        app,
        home_peer(),
        Request::builder()
            .method(Method::POST)
            .uri(fork_door::TICKET_PATH)
            .header(header::HOST, MAIN_HOST)
            .header(header::ORIGIN, MAIN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-csrf-token", csrf)
            .header(header::COOKIE, format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}"))
            .body(Body::from(serde_json::json!({ "nonce_hash": nonce_hash }).to_string()))
            .unwrap(),
    )
    .await
}

async fn mint_ticket(app: &Arc<App>, sess: &str, csrf: &str, nonce_hash: &str) -> String {
    let res = mint_ticket_raw(app, sess, csrf, nonce_hash).await;
    assert_eq!(res.status(), StatusCode::OK);
    let json: serde_json::Value =
        serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(json.get("exchange_url").is_none());
    json["ticket"].as_str().unwrap().to_owned()
}

async fn exchange_ticket(
    app: &Arc<App>,
    ticket: &str,
    nonce_cookie: Option<&str>,
    origin: Option<&str>,
) -> axum::response::Response {
    let mut b = Request::builder()
        .method(Method::POST)
        .uri(fork_door::EXCHANGE_PATH)
        .header(header::HOST, DOOR_HOST)
        .header("sec-fetch-site", "same-site")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Some(o) = origin {
        b = b.header(header::ORIGIN, o);
    }
    if let Some(c) = nonce_cookie {
        b = b.header(header::COOKIE, format!("{}={c}", fork_door::NONCE_COOKIE));
    }
    send(app, home_peer(), b.body(Body::from(format!("ticket={ticket}"))).unwrap()).await
}

async fn mint_and_exchange(app: &Arc<App>, sess: &str, csrf: &str) -> String {
    let (nonce_cookie, nonce_hash) = start_handover(app, "none").await;
    let ticket = mint_ticket(app, sess, csrf, &nonce_hash).await;
    let ex_res = exchange_ticket(app, &ticket, Some(&nonce_cookie), Some(MAIN_ORIGIN)).await;
    assert_eq!(ex_res.status(), StatusCode::OK);
    assert!(ex_res.headers().get(header::LOCATION).is_none());
    extract_cookie(&ex_res, fork_door::DOOR_COOKIE).unwrap()
}

#[tokio::test]
async fn switch_off_leaves_main_door_and_html_csp_unchanged() {
    let f_off = fixture(false, None, &[]);
    let r = send(
        &f_off.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri("/api/ready")
            .header(header::HOST, DOOR_HOST)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_ne!(r.status(), StatusCode::NOT_FOUND);
    let html = send(
        &f_off.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri("/")
            .header(header::HOST, MAIN_HOST)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(html.headers().get(header::CONTENT_SECURITY_POLICY).unwrap(), reply::CSP);
}

#[tokio::test]
async fn html_form_action_and_features_fork_origin_when_on() {
    let f = fixture(
        true,
        None,
        &[("NOEVIA_START_ID", "11111111111111111111111111111111")],
    );
    // Register native feature context so GET /api/features answers 200 instead of 503.
    {
        use server_account::feature_context::{
            source_fingerprint, startup, BootFacts, BrowserFact, Cancellation, ChoiceReason,
            ContextSource, Control, Registration, Reply, Snapshot, Uuid,
        };
        let layer = f.app.feature_context.clone().unwrap();
        let controller = layer.controller();
        let writer = f.app.writes.writer().unwrap();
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
            env: f.app.config.feature_context_env,
            restart: [false, false],
            browser: BrowserFact::Available,
            code: false,
            trust_proxy: false,
        };
        let cancel = Cancellation::default();
        let control = Control {
            request: Uuid::new_v4(),
            deadline: Instant::now() + Duration::from_secs(5),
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
                    startup::initialize(tx, &facts, noevia_server::identity::now_ms())
                })
                .unwrap(),
            Reply::Ready(_)
        ));
    }
    let html = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri("/")
            .header(header::HOST, MAIN_HOST)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let csp = html
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(csp.contains(&format!("form-action 'self' {DOOR_ORIGIN}")));
    assert!(!csp.contains('*'));

    // `/api/features` exposes `continue.origin` ONLY to the one allowed owner account.
    for (sess, csrf, expect_continue) in [
        ("owner-sess", "owner-csrf", true),
        ("admin2-sess", "admin2-csrf", false),
        ("member-sess", "member-csrf", false),
    ] {
        let feat = send(
            &f.app,
            home_peer(),
            Request::builder()
                .method(Method::GET)
                .uri("/api/features")
                .header(header::HOST, MAIN_HOST)
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(feat.status(), StatusCode::OK);
        let body = feat.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&body);
        assert_eq!(
            text.contains(&format!(r#""continue":{{"origin":"{DOOR_ORIGIN}"}}"#)),
            expect_continue,
            "{sess}: {text}"
        );
    }
}

#[tokio::test]
async fn start_rejects_embedded_fetched_and_null_origin() {
    let f = fixture(true, None, &[]);
    // Verify a valid cross-site top-level navigation succeeds before refused calls trip per-peer backoff.
    let _ = start_handover(&f.app, "cross-site").await;
    for (mode, dest, origin) in [
        ("navigate", "iframe", None),
        ("cors", "empty", None),
        ("no-cors", "image", None),
        ("", "", None),
        ("navigate", "document", Some("null")),
        ("navigate", "document", Some("https://evil.example")),
    ] {
        let mut b = Request::builder()
            .method(Method::GET)
            .uri(fork_door::START_PATH)
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "cross-site");
        if !mode.is_empty() {
            b = b.header("sec-fetch-mode", mode);
        }
        if !dest.is_empty() {
            b = b.header("sec-fetch-dest", dest);
        }
        if let Some(o) = origin {
            b = b.header(header::ORIGIN, o);
        }
        let res = send(&f.app, home_peer(), b.body(Body::empty()).unwrap()).await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{mode}/{dest}/{origin:?}");
    }
}

#[tokio::test]
async fn start_is_stateless_with_one_use_nonce() {
    let f = fixture(
        true,
        None,
        &[
            (fork_door::ROUTE_MODE_ENV, "tunnel"),
            (fork_door::TRUSTED_PROXY_ENV, "127.0.0.1"),
            (fork_door::CLIENT_IP_HEADER_ENV, "x-forwarded-for"),
        ],
    );
    // 1 & 2 & 3: one nonce cookie only, empty body, query refused, fixed main_origin even with spoofed headers.
    let q_res = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri(format!("{}?next=https://evil.example", fork_door::START_PATH))
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "cross-site")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(q_res.status(), StatusCode::NOT_FOUND);

    let ok_res = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri(fork_door::START_PATH)
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "cross-site")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .header("x-forwarded-for", "198.51.100.11")
            .header("x-caller-echo", "secret-caller-marker")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(ok_res.status(), StatusCode::SEE_OTHER);
    assert_eq!(ok_res.headers().get_all(header::SET_COOKIE).iter().count(), 1);
    let loc = ok_res.headers().get(header::LOCATION).unwrap().to_str().unwrap().to_owned();
    assert!(loc.starts_with(&format!("{MAIN_ORIGIN}{}?", fork_door::CONTINUE_HASH_PATH)));
    assert!(!loc.contains("secret-caller-marker"));
    assert!(ok_res.into_body().collect().await.unwrap().to_bytes().is_empty());

    // 4: per-address limit trips at 30/min on one IP.
    let mut per_ip_limited = false;
    for _ in 0..35 {
        let r = send(
            &f.app,
            home_peer(),
            Request::builder()
                .method(Method::GET)
                .uri(fork_door::START_PATH)
                .header(header::HOST, DOOR_HOST)
                .header("sec-fetch-site", "none")
                .header("sec-fetch-mode", "navigate")
                .header("sec-fetch-dest", "document")
                .header("x-forwarded-for", "198.51.100.42")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        if r.status() == StatusCode::NOT_FOUND {
            per_ip_limited = true;
            break;
        }
    }
    assert!(per_ip_limited, "expected per-address start limit");

    // Nonce is ONE-USE: spent at a FAILED exchange AND spent by every new start (server-side).
    let f2 = fixture(true, None, &[]);
    let (nonce_f, hash_f) = start_handover(&f2.app, "none").await;
    let valid_ticket = mint_ticket(&f2.app, "owner-sess", "owner-csrf", &hash_f).await;
    let failed_ex = exchange_ticket(&f2.app, &valid_ticket, Some(&nonce_f), Some("null")).await;
    assert_eq!(failed_ex.status(), StatusCode::NOT_FOUND);
    // Rule 2: 404 refusals emit NO Set-Cookie (identical to unknown paths); nonce is spent server-side.
    assert!(
        failed_ex.headers().get(header::SET_COOKIE).is_none(),
        "404 exchange must not leak Set-Cookie"
    );
    // Replaying that spent nonce cookie with a valid ticket MUST fail.
    assert_eq!(
        exchange_ticket(&f2.app, &valid_ticket, Some(&nonce_f), Some(MAIN_ORIGIN)).await.status(),
        StatusCode::NOT_FOUND
    );

    // Starting again in the browser replaces the cookie so the older tab fails cleanly on mismatch.
    let (old_n, old_h) = start_handover(&f2.app, "none").await;
    let (new_n, _new_h) = start_handover(&f2.app, "none").await;
    let old_t = mint_ticket(&f2.app, "owner-sess", "owner-csrf", &old_h).await;
    assert_eq!(
        exchange_ticket(&f2.app, &old_t, Some(&new_n), Some(MAIN_ORIGIN)).await.status(),
        StatusCode::NOT_FOUND
    );
    // And trying to mint a new ticket for the spent nonce hash within 5 minutes is refused.
    assert_eq!(
        mint_ticket_raw(&f2.app, "owner-sess", "owner-csrf", &old_h).await.status(),
        StatusCode::BAD_REQUEST
    );
    let _ = old_n;
}

#[tokio::test]
async fn handover_faults_roles_null_origin_replay_concurrent_and_double_start() {
    let f = fixture(true, None, &[]);
    let (nonce_a, hash_a) = start_handover(&f.app, "none").await;
    let (nonce_b, hash_b) = start_handover(&f.app, "none").await;

    // Another admin and a member are refused at ticket mint.
    assert_eq!(
        mint_ticket_raw(&f.app, "admin2-sess", "admin2-csrf", &hash_a).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        mint_ticket_raw(&f.app, "member-sess", "member-csrf", &hash_a).await.status(),
        StatusCode::NOT_FOUND
    );

    let ticket_a = mint_ticket(&f.app, "owner-sess", "owner-csrf", &hash_a).await;
    // Origin: null, missing Origin, wrong nonce, missing cookie all refused.
    assert_eq!(
        exchange_ticket(&f.app, &ticket_a, Some(&nonce_a), Some("null")).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        exchange_ticket(&f.app, &ticket_a, Some(&nonce_a), None).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        exchange_ticket(&f.app, &ticket_a, Some(&nonce_b), Some(MAIN_ORIGIN)).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        exchange_ticket(&f.app, &ticket_a, None, Some(MAIN_ORIGIN)).await.status(),
        StatusCode::NOT_FOUND
    );

    // Concurrent exchange of one ticket: exactly one succeeds (atomic consume).
    let (nc, nh) = start_handover(&f.app, "none").await;
    let tk = mint_ticket(&f.app, "owner-sess", "owner-csrf", &nh).await;
    let (r1, r2) = tokio::join!(
        exchange_ticket(&f.app, &tk, Some(&nc), Some(MAIN_ORIGIN)),
        exchange_ticket(&f.app, &tk, Some(&nc), Some(MAIN_ORIGIN)),
    );
    let statuses = [r1.status(), r2.status()];
    assert_eq!(statuses.iter().filter(|s| **s == StatusCode::OK).count(), 1);
    assert_eq!(statuses.iter().filter(|s| **s == StatusCode::NOT_FOUND).count(), 1);
    // Replay fails.
    assert_eq!(
        exchange_ticket(&f.app, &tk, Some(&nc), Some(MAIN_ORIGIN)).await.status(),
        StatusCode::NOT_FOUND
    );

    // Double start: newer wins, older fails cleanly, starting again succeeds.
    let (_old_c, old_h) = start_handover(&f.app, "none").await;
    let (new_c, new_h) = start_handover(&f.app, "none").await;
    let old_t = mint_ticket(&f.app, "owner-sess", "owner-csrf", &old_h).await;
    assert_eq!(
        exchange_ticket(&f.app, &old_t, Some(&new_c), Some(MAIN_ORIGIN)).await.status(),
        StatusCode::NOT_FOUND
    );
    let new_t = mint_ticket(&f.app, "owner-sess", "owner-csrf", &new_h).await;
    assert_eq!(
        exchange_ticket(&f.app, &new_t, Some(&new_c), Some(MAIN_ORIGIN)).await.status(),
        StatusCode::OK
    );
    let _ = hash_b;
}

type Hdr<'a> = [(&'a str, &'a str)];

const PAGE: &[(&str, &str)] = &[
    ("sec-fetch-site", "none"),
    ("sec-fetch-mode", "navigate"),
    ("sec-fetch-dest", "document"),
];

async fn door(
    app: &Arc<App>,
    method: Method,
    uri: &str,
    headers: &Hdr<'_>,
) -> axum::response::Response {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, DOOR_HOST);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    send(app, home_peer(), b.body(Body::empty()).unwrap()).await
}

async fn parts_of(res: axum::response::Response) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let (parts, body) = res.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes().to_vec();
    (parts.status, parts.headers, bytes)
}

/// The served bare 404: `not_found_response()` plus the length the server adds.
async fn assert_bare_not_found(res: axum::response::Response, what: &str) {
    let head = what.starts_with("HEAD ");
    let (status, mut headers, body) = parts_of(res).await;
    if let Some(len) = headers.remove(header::CONTENT_LENGTH) {
        assert!(
            len == "10" || (head && len == "0"),
            "{what}: length {len:?}"
        );
    }
    let (want_status, want_headers, want_body) = parts_of(fork_door::not_found_response()).await;
    assert_eq!((status, headers), (want_status, want_headers), "{what}");
    // A HEAD answer carries no body.
    assert!(
        body == want_body || (head && body.is_empty()),
        "{what}: body {body:?}"
    );
}

async fn assert_sent_to_sign_in(res: axum::response::Response, what: &str) {
    let (status, headers, body) = parts_of(res).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{what}");
    assert_eq!(
        headers.get(header::LOCATION).unwrap(),
        "/_door/start",
        "{what}"
    );
    assert!(headers.get(header::SET_COOKIE).is_none(), "{what}");
    assert_eq!(
        headers.get(header::CACHE_CONTROL).unwrap(),
        "no-store",
        "{what}"
    );
    assert!(body.is_empty(), "{what}");
}

#[tokio::test]
async fn signed_out_bare_address_is_sent_to_sign_in_by_default() {
    for extra in [&[][..], &[(fork_door::SIGNED_OUT_ENV, "start")][..]] {
        let f = fixture(true, None, extra);
        assert_sent_to_sign_in(door(&f.app, Method::GET, "/", PAGE).await, "typed address").await;
        // The door's own page, with and without its own Origin.
        let own = [
            ("sec-fetch-site", "same-origin"),
            ("sec-fetch-mode", "navigate"),
            ("sec-fetch-dest", "document"),
            ("origin", DOOR_ORIGIN),
        ];
        assert_sent_to_sign_in(door(&f.app, Method::GET, "/", &own).await, "own origin").await;
        // Absolute-form spelling of the same request: the target stays relative and fixed.
        let abs = format!("https://{DOOR_HOST}/");
        assert_sent_to_sign_in(door(&f.app, Method::GET, &abs, PAGE).await, "absolute form").await;
        // A door cookie that is no session (unknown, malformed, doubled) is signed out.
        for cookie in [
            format!("{}={}", fork_door::DOOR_COOKIE, "A".repeat(43)),
            format!("{}=nonsense", fork_door::DOOR_COOKIE),
            format!("{0}=a; {0}=b", fork_door::DOOR_COOKIE),
        ] {
            let mut h = PAGE.to_vec();
            h.push(("cookie", cookie.as_str()));
            assert_sent_to_sign_in(door(&f.app, Method::GET, "/", &h).await, &cookie).await;
        }
        // What the redirect leads to accepts the same kind of request.
        let start = door(&f.app, Method::GET, fork_door::START_PATH, PAGE).await;
        assert_eq!(start.status(), StatusCode::SEE_OTHER);
        assert!(start
            .headers()
            .get(header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with(MAIN_ORIGIN));
    }
}

#[tokio::test]
async fn signed_out_everything_else_stays_the_bare_not_found() {
    // A fresh door per case, so no earlier refusal's backoff can stand in for the rule.
    async fn refused(method: Method, uri: &str, headers: &Hdr<'_>) {
        let f = fixture(true, None, &[]);
        let res = door(&f.app, method.clone(), uri, headers).await;
        assert_bare_not_found(res, &format!("{method} {uri} {headers:?}")).await;
    }
    for method in [
        Method::HEAD,
        Method::POST,
        Method::PUT,
        Method::PATCH,
        Method::DELETE,
        Method::OPTIONS,
        Method::TRACE,
    ] {
        refused(method, "/", PAGE).await;
    }
    for uri in [
        "/?",
        "/?a=1",
        "/?next=https%3A%2F%2Fevil.example",
        "/index.html",
        "/home",
        "/api/ready",
        "//",
        "///",
        "/.",
        "/./",
        "/..",
        "/../",
        "/%2e",
        "/%2E/",
        "/%2e%2e",
        "/%2f",
        "/%2F",
        "/%5c",
        "/%00",
        "/%252f",
        "/%20",
        "/;",
        "//evil.example",
    ] {
        refused(Method::GET, uri, PAGE).await;
    }
    let abs_query = format!("https://{DOOR_HOST}/?a=1");
    refused(Method::GET, &abs_query, PAGE).await;
    for (site, mode, dest) in [
        ("same-origin", "cors", "empty"),
        ("same-origin", "no-cors", "script"),
        ("same-origin", "no-cors", "image"),
        ("same-origin", "navigate", "iframe"),
        ("same-origin", "navigate", "empty"),
        ("none", "cors", "document"),
        ("cross-site", "navigate", "document"),
        ("same-site", "navigate", "document"),
    ] {
        refused(
            Method::GET,
            "/",
            &[
                ("sec-fetch-site", site),
                ("sec-fetch-mode", mode),
                ("sec-fetch-dest", dest),
            ],
        )
        .await;
    }
    refused(Method::GET, "/", &[]).await;
    refused(Method::GET, "/", &[("sec-fetch-site", "none")]).await;
    for extra in [
        ("origin", "null"),
        ("origin", "https://evil.example"),
        ("origin", MAIN_ORIGIN),
        ("sec-fetch-mode", "navigate"),
        ("sec-fetch-dest", "document"),
        ("upgrade", "websocket"),
    ] {
        let mut h = PAGE.to_vec();
        h.push(extra);
        refused(Method::GET, "/", &h).await;
    }
}

#[tokio::test]
async fn signed_out_not_there_keeps_the_bare_address_like_an_unknown_path() {
    let f = fixture(true, None, &[(fork_door::SIGNED_OUT_ENV, "not_there")]);
    for _ in 0..5 {
        assert_bare_not_found(door(&f.app, Method::GET, "/", PAGE).await, "root").await;
        assert_bare_not_found(
            door(&f.app, Method::GET, "/definitely-does-not-exist", PAGE).await,
            "unknown",
        )
        .await;
    }
}

#[tokio::test]
async fn signed_out_redirect_is_limited_per_address_in_total_and_by_backoff() {
    // Per address: 60 a minute, then the bare not found.
    let f = fixture(true, None, &[]);
    for i in 0..60 {
        assert_sent_to_sign_in(
            door(&f.app, Method::GET, "/", PAGE).await,
            &format!("request {i}"),
        )
        .await;
    }
    assert_bare_not_found(door(&f.app, Method::GET, "/", PAGE).await, "61st").await;

    // Backoff: three refused signed-out requests from an address hold its redirect back.
    let f = fixture(true, None, &[]);
    for uri in ["/a", "/b", "/c"] {
        assert_bare_not_found(door(&f.app, Method::GET, uri, PAGE).await, uri).await;
    }
    assert_bare_not_found(door(&f.app, Method::GET, "/", PAGE).await, "held back").await;

    // In total: 300 a minute however many addresses ask.
    let ft = fixture(
        true,
        None,
        &[
            (fork_door::ROUTE_MODE_ENV, "tunnel"),
            (fork_door::TRUSTED_PROXY_ENV, "127.0.0.1"),
            (fork_door::CLIENT_IP_HEADER_ENV, "x-forwarded-for"),
        ],
    );
    let mut sent = 0;
    for i in 0..400usize {
        let ip = format!("198.51.{}.{}", i / 200, i % 200);
        let mut h = PAGE.to_vec();
        h.push(("x-forwarded-for", ip.as_str()));
        let res = door(&ft.app, Method::GET, "/", &h).await;
        if res.status() == StatusCode::SEE_OTHER {
            sent += 1;
        } else {
            assert_bare_not_found(res, "over the total").await;
        }
    }
    // The window is a fixed minute; a turn inside the loop may allow up to a second batch.
    assert!((300..400).contains(&sent), "sent={sent}");
}

#[tokio::test]
async fn signed_in_bare_address_is_proxied_and_an_ended_session_is_signed_out() {
    let bin = tempfile::tempdir().unwrap();
    let seen_file = bin.path().join("seen.txt");
    let seen_s = seen_file.display().to_string();
    install_fake_ssh(
        bin.path(),
        &format!(
            r#"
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
        ),
    );
    let f = fixture(true, Some(bin.path()), &[]);
    let dc = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;
    let cookie = format!("{}={dc}", fork_door::DOOR_COOKIE);
    let mut h = PAGE.to_vec();
    h.push(("cookie", cookie.as_str()));

    for uri in ["/", "/?a=1"] {
        let (status, headers, body) = parts_of(door(&f.app, Method::GET, uri, &h).await).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert!(headers.get(header::LOCATION).is_none(), "{uri}");
        assert_eq!(body, b"fork", "{uri}");
    }
    assert_eq!(
        std::fs::read_to_string(&seen_file).unwrap(),
        "GET / HTTP/1.1\nGET /?a=1 HTTP/1.1\n"
    );

    // Known here but revoked: the bare address goes to sign-in, the rest stays not found.
    let sess = f
        .app
        .fork_door
        .as_ref()
        .unwrap()
        .sessions
        .lock()
        .unwrap()
        .values()
        .next()
        .cloned()
        .unwrap();
    sess.revoked
        .store(true, std::sync::atomic::Ordering::Release);
    assert_sent_to_sign_in(door(&f.app, Method::GET, "/", &h).await, "revoked").await;
    assert_bare_not_found(
        door(&f.app, Method::GET, "/other", &h).await,
        "revoked other",
    )
    .await;
    assert_bare_not_found(
        door(&f.app, Method::GET, "/?a=1", &h).await,
        "revoked query",
    )
    .await;
    sess.revoked
        .store(false, std::sync::atomic::Ordering::Release);

    // The main sign-in is gone from the database: the same, and the session is cut.
    let db = Connection::open(db_path(&f._dir.path().join("data"))).unwrap();
    db.execute(
        "DELETE FROM sessions WHERE id_hash=?1",
        [digest("owner-sess")],
    )
    .unwrap();
    drop(db);
    assert_sent_to_sign_in(
        door(&f.app, Method::GET, "/", &h).await,
        "main sign-in ended",
    )
    .await;
    assert!(f
        .app
        .fork_door
        .as_ref()
        .unwrap()
        .sessions
        .lock()
        .unwrap()
        .is_empty());
    // The cut session's cookie is now simply unknown.
    assert_sent_to_sign_in(door(&f.app, Method::GET, "/", &h).await, "after the cut").await;
    assert_eq!(
        std::fs::read_to_string(&seen_file).unwrap().lines().count(),
        2,
        "nothing more was proxied"
    );
}

#[tokio::test]
async fn door_off_leaves_the_bare_address_alone() {
    let off = fixture(false, None, &[]);
    let res = door(&off.app, Method::GET, "/", PAGE).await;
    assert_ne!(res.status(), StatusCode::SEE_OTHER);
    assert!(res.headers().get(header::LOCATION).is_none());
}

#[tokio::test]
async fn host_separation_odd_hosts_and_tunnel_total_limit() {
    let f = fixture(true, None, &[]);
    // Health check by address & container by name still reach Noevia routes.
    for h in ["127.0.0.1:3000", "web:3000"] {
        let r = send(
            &f.app,
            home_peer(),
            Request::builder()
                .method(Method::GET)
                .uri("/api/ready")
                .header(header::HOST, h)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_ne!(r.status(), StatusCode::NOT_FOUND, "{h}");
    }
    // Duplicate Host, missing Host -> 404 (never fall through).
    let mut dup = Request::builder().uri("/api/ready").body(Body::empty()).unwrap();
    dup.headers_mut().append(header::HOST, HeaderValue::from_static(MAIN_HOST));
    dup.headers_mut().append(header::HOST, HeaderValue::from_static(DOOR_HOST));
    assert_eq!(send(&f.app, home_peer(), dup).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        send(
            &f.app,
            home_peer(),
            Request::builder().uri("/api/ready").body(Body::empty()).unwrap()
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );

    // Tunnel mode: rotating X-Forwarded-For hits the 3,000/min machine cap on start.
    let ft = fixture(
        true,
        None,
        &[
            (fork_door::ROUTE_MODE_ENV, "tunnel"),
            (fork_door::TRUSTED_PROXY_ENV, "127.0.0.1"),
            (fork_door::CLIENT_IP_HEADER_ENV, "x-forwarded-for"),
        ],
    );
    let mut saw_404 = false;
    let mut ok_starts = 0usize;
    for i in 0..5_000usize {
        let a = (i / 250) % 200;
        let b = i % 250;
        let r = send(
            &ft.app,
            home_peer(),
            Request::builder()
                .method(Method::GET)
                .uri(fork_door::START_PATH)
                .header(header::HOST, DOOR_HOST)
                .header("sec-fetch-site", "none")
                .header("sec-fetch-mode", "navigate")
                .header("sec-fetch-dest", "document")
                .header("x-forwarded-for", format!("198.51.{a}.{b}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        if r.status() == StatusCode::SEE_OTHER {
            ok_starts += 1;
        } else if r.status() == StatusCode::NOT_FOUND {
            saw_404 = true;
        }
    }
    assert!(saw_404 && ok_starts <= 3_000, "ok_starts={ok_starts}");

    // 5,000 wrong exchanges from many addresses MUST NOT block a real handover with a valid ticket.
    let f_flood = fixture(
        true,
        None,
        &[
            (fork_door::ROUTE_MODE_ENV, "tunnel"),
            (fork_door::TRUSTED_PROXY_ENV, "127.0.0.1"),
            (fork_door::CLIENT_IP_HEADER_ENV, "x-forwarded-for"),
        ],
    );
    let (owner_nonce, owner_hash) = start_handover(&f_flood.app, "none").await;
    let owner_ticket = mint_ticket(&f_flood.app, "owner-sess", "owner-csrf", &owner_hash).await;
    for i in 0..5_000usize {
        let a = (i / 250) % 200;
        let b = i % 250;
        let bad = send(
            &f_flood.app,
            home_peer(),
            Request::builder()
                .method(Method::POST)
                .uri(fork_door::EXCHANGE_PATH)
                .header(header::HOST, DOOR_HOST)
                .header(header::ORIGIN, MAIN_ORIGIN)
                .header("sec-fetch-site", "same-site")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("x-forwarded-for", format!("198.51.{a}.{b}"))
                .header(header::COOKIE, format!("{}={owner_nonce}", fork_door::NONCE_COOKIE))
                .body(Body::from("ticket=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"))
                .unwrap(),
        )
        .await;
        assert_eq!(bad.status(), StatusCode::NOT_FOUND);
    }
    // Owner's real ticket still succeeds immediately after 5,000 stranger failures.
    let real_ex = exchange_ticket(&f_flood.app, &owner_ticket, Some(&owner_nonce), Some(MAIN_ORIGIN)).await;
    assert_eq!(real_ex.status(), StatusCode::OK);
}

#[tokio::test]
async fn pool_reuse_rule_a_sandbox_csp_t3_cookie_vault_and_asset_cache() {
    let bin = tempfile::tempdir().unwrap();
    let count_file = bin.path().join("ssh_count.txt");
    let count_str = count_file.display().to_string();
    install_fake_ssh(
        bin.path(),
        &format!(
            r#"
import sys
with open("{count_str}", "a") as cf:
    cf.write("1\n")
while True:
    raw = b""
    while b"\r\n\r\n" not in raw:
        chunk = sys.stdin.buffer.read1(4096)
        if not chunk:
            sys.exit(0)
        raw += chunk
    head = raw.decode("latin1")
    line = head.split("\r\n", 1)[0]
    if "/agent-file" in line:
        resp = b"HTTP/1.1 200 OK\r\nContent-Security-Policy: default-src 'none'; sandbox\r\nX-Frame-Options: DENY\r\nRefresh: 0;url=https://evil.example\r\nClear-Site-Data: \"*\"\r\nLink: <https://evil.example>; rel=preload\r\nNEL: {{}}\r\nReport-To: {{}}\r\nConnection: content-security-policy\r\nContent-Length: 4\r\n\r\nfile"
    elif "/pair" in line:
        resp = b"HTTP/1.1 200 OK\r\nSet-Cookie: t3_session_0123456789ab=t3tok; Path=/; HttpOnly\r\nContent-Length: 2\r\n\r\nok"
    elif "/bad-cookie" in line:
        resp = b"HTTP/1.1 200 OK\r\nSet-Cookie: cowork_session=evil; Domain=.example.test; Path=/\r\nContent-Length: 2\r\n\r\nok"
    elif "/http-101" in line:
        resp = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: upgrade\r\n\r\n"
    elif "/assets/app-Ab12Cd34.js" in line:
        resp = b"HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nCache-Control: public, max-age=31536000, immutable\r\nContent-Length: 2\r\n\r\njs"
    elif "/api/assets/tok/app-Ab12Cd34.js" in line:
        resp = b"HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nCache-Control: public, max-age=31536000, immutable\r\nContent-Length: 2\r\n\r\njs"
    elif "/redirect-out" in line:
        resp = b"HTTP/1.1 302 Found\r\nLocation: https://evil.example/x\r\nContent-Length: 0\r\n\r\n"
    elif "/redirect-rel" in line:
        resp = b"HTTP/1.1 302 Found\r\nLocation: /home\r\nContent-Length: 0\r\n\r\n"
    else:
        body = b"GOT_T3" if "t3_session_0123456789ab=t3tok" in head and "cowork_" not in head and "__host-noevia_" not in head.lower() else b"NO_T3"
        resp = b"HTTP/1.1 200 OK\r\nContent-Length: " + str(len(body)).encode() + b"\r\n\r\n" + body
    sys.stdout.buffer.write(resp)
    sys.stdout.buffer.flush()
"#
        ),
    );
    let f = fixture(true, Some(bin.path()), &[(fork_door::CSP_FRAMES_ENV, "self")]);
    let dc = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;

    let get = |uri: &'static str, extra_cookie: &'static str| {
        let app = Arc::clone(&f.app);
        let dc = dc.clone();
        async move {
            let res = send(
                &app,
                home_peer(),
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .header(header::HOST, DOOR_HOST)
                    .header("sec-fetch-site", "same-origin")
                    .header(
                        header::COOKIE,
                        if extra_cookie.is_empty() {
                            format!("{}={dc}", fork_door::DOOR_COOKIE)
                        } else {
                            format!("{}={dc}; {extra_cookie}", fork_door::DOOR_COOKIE)
                        },
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            let (parts, body) = res.into_parts();
            let bytes = body.collect().await.unwrap().to_bytes();
            (parts, bytes)
        }
    };

    let (af, _) = get("/agent-file", "").await;
    assert_eq!(af.status, StatusCode::OK);
    let csps: Vec<&str> = af
        .headers
        .get_all(header::CONTENT_SECURITY_POLICY)
        .iter()
        .map(|v| v.to_str().unwrap())
        .collect();
    assert!(csps.contains(&"default-src 'none'; sandbox"));
    assert_eq!(csps.len(), 2);
    assert_eq!(af.headers.get(header::X_FRAME_OPTIONS).unwrap(), "DENY");
    for dropped in ["refresh", "clear-site-data", "link", "nel", "report-to"] {
        assert!(af.headers.get(dropped).is_none(), "leaked {dropped}");
    }

    assert!(get("/pair", "").await.0.headers.get(header::SET_COOKIE).is_none());
    assert_eq!(
        get("/check", "__Host-noevia_session=s1; cowork_session=s2")
            .await
            .1
            .as_ref(),
        b"GOT_T3"
    );
    assert_eq!(
        get("/assets/app-Ab12Cd34.js", "").await.0.headers.get(header::CACHE_CONTROL).unwrap(),
        "private, max-age=31536000, immutable"
    );
    assert_eq!(
        get("/api/assets/tok/app-Ab12Cd34.js", "").await.0.headers.get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(get("/redirect-rel", "").await.0.status, StatusCode::FOUND);
    // All 6 clean requests above must reuse a single pooled SSH connection.
    assert_eq!(
        std::fs::read_to_string(&count_file).unwrap().lines().count(),
        1
    );
    // Refused upstream responses return 502 and intentionally drop the tainted connection.
    assert_eq!(get("/redirect-out", "").await.0.status, StatusCode::BAD_GATEWAY);
    assert_eq!(get("/bad-cookie", "").await.0.status, StatusCode::BAD_GATEWAY);
    assert_eq!(get("/http-101", "").await.0.status, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn websocket_upgrade_origin_check_and_end_to_end_guard() {
    let bin = tempfile::tempdir().unwrap();
    install_fake_ssh(
        bin.path(),
        r#"
import sys
raw = b""
while b"\r\n\r\n" not in raw:
    chunk = sys.stdin.buffer.read1(4096)
    if not chunk:
        sys.exit(0)
    raw += chunk
sys.stdout.buffer.write(
    b"HTTP/1.1 101 Switching Protocols\r\n"
    b"Upgrade: websocket\r\n"
    b"Connection: Upgrade\r\n"
    b"Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n"
)
sys.stdout.buffer.flush()
while True:
    chunk = sys.stdin.buffer.read1(4096)
    if not chunk:
        break
    sys.stdout.buffer.write(chunk)
    sys.stdout.buffer.flush()
"#,
    );
    let f = fixture(true, Some(bin.path()), &[]);
    let dc = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;

    // Missing Origin or Origin: null refused on WS upgrade.
    for bad_origin in [None, Some("null"), Some("https://evil.example")] {
        let mut b = Request::builder()
            .method(Method::GET)
            .uri("/ws")
            .header(header::HOST, DOOR_HOST)
            .header(header::UPGRADE, "websocket")
            .header(header::CONNECTION, "upgrade")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE));
        if let Some(o) = bad_origin {
            b = b.header(header::ORIGIN, o);
        }
        assert_eq!(
            send(&f.app, home_peer(), b.body(Body::empty()).unwrap()).await.status(),
            StatusCode::NOT_FOUND
        );
    }

    // Real TCP listener test for WS upgrade 101 + binary refusal.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Arc::clone(&f.app);
    let srv = tokio::spawn(async move {
        axum::serve(
            listener,
            noevia_server::router(app).into_make_service_with_connect_info::<serve::Conn>(),
        )
        .await
        .unwrap();
    });
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "GET /ws HTTP/1.1\r\nHost: {DOOR_HOST}\r\nOrigin: {DOOR_ORIGIN}\r\n\
         Sec-Fetch-Site: same-origin\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Cookie: {}={dc}\r\n\r\n",
        fork_door::DOOR_COOKIE
    );
    tcp.write_all(req.as_bytes()).await.unwrap();
    let mut buf = vec![0u8; 1024];
    let n = tcp.read(&mut buf).await.unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 101"));
    // Send a masked text frame "hi" -> echoed back.
    tcp.write_all(&[0x81, 0x82, 0, 0, 0, 0, b'h', b'i']).await.unwrap();
    let n2 = tcp.read(&mut buf).await.unwrap();
    assert!(n2 > 0);
    // Send a masked binary frame (0x82) -> door must close the socket.
    tcp.write_all(&[0x82, 0x81, 0, 0, 0, 0, 0x42]).await.unwrap();
    let n3 = tokio::time::timeout(Duration::from_millis(500), tcp.read(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n3, 0);
    srv.abort();
}

#[tokio::test]
async fn ws_origin_ok_allows_absent_sec_fetch_site_only_on_strict_ws_handshake() {
    let bin = tempfile::tempdir().unwrap();
    install_fake_ssh(
        bin.path(),
        r#"
import sys
raw = b""
while b"\r\n\r\n" not in raw:
    chunk = sys.stdin.buffer.read1(4096)
    if not chunk:
        sys.exit(0)
    raw += chunk
sys.stdout.buffer.write(
    b"HTTP/1.1 101 Switching Protocols\r\n"
    b"Upgrade: websocket\r\n"
    b"Connection: Upgrade\r\n"
    b"Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n"
)
sys.stdout.buffer.flush()
while True:
    chunk = sys.stdin.buffer.read1(4096)
    if not chunk:
        break
    sys.stdout.buffer.write(chunk)
    sys.stdout.buffer.flush()
"#,
    );
    let f = fixture(true, Some(bin.path()), &[]);
    let dc = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;
    let base_ws = |method: Method| {
        Request::builder()
            .method(method)
            .uri("/ws")
            .header(header::HOST, DOOR_HOST)
            .header(header::UPGRADE, "websocket")
            .header(header::CONNECTION, "keep-alive, Upgrade")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
    };

    // 1. Sec-Fetch-Site absent + bad Origin variants -> 404.
    let other_port = format!("{DOOR_ORIGIN}:8443");
    let wrong_scheme = DOOR_ORIGIN.replacen("https://", "http://", 1);
    for bad in [None, Some("null"), Some(MAIN_ORIGIN), Some(other_port.as_str()), Some(wrong_scheme.as_str())] {
        let mut b = base_ws(Method::GET);
        if let Some(o) = bad {
            b = b.header(header::ORIGIN, o);
        }
        let r = send(&f.app, home_peer(), b.body(Body::empty()).unwrap()).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "bad origin {bad:?}");
        assert!(r.headers().get(header::SET_COOKIE).is_none());
    }
    let dup_origin = base_ws(Method::GET)
        .header(header::ORIGIN, DOOR_ORIGIN)
        .header(header::ORIGIN, DOOR_ORIGIN)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), dup_origin).await.status(), StatusCode::NOT_FOUND);

    // 2. Right Origin + disallowed/duplicate/unreadable Sec-Fetch-Site -> 404.
    for bad_sfs in ["same-site", "cross-site", "none", "SAME-ORIGIN", "other"] {
        let req = base_ws(Method::GET)
            .header(header::ORIGIN, DOOR_ORIGIN)
            .header("sec-fetch-site", bad_sfs)
            .body(Body::empty())
            .unwrap();
        let r = send(&f.app, home_peer(), req).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "bad sec-fetch-site {bad_sfs}");
    }
    let dup_sfs = base_ws(Method::GET)
        .header(header::ORIGIN, DOOR_ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), dup_sfs).await.status(), StatusCode::NOT_FOUND);
    let raw_sfs = base_ws(Method::GET)
        .header(header::ORIGIN, DOOR_ORIGIN)
        .header("sec-fetch-site", header::HeaderValue::from_bytes(b"same-\xfforigin").unwrap())
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), raw_sfs).await.status(), StatusCode::NOT_FOUND);

    // 3. Bad handshakes (even with right Origin and absent Sec-Fetch-Site) -> 404.
    let no_conn = Request::builder()
        .method(Method::GET)
        .uri("/ws")
        .header(header::HOST, DOOR_HOST)
        .header(header::ORIGIN, DOOR_ORIGIN)
        .header(header::UPGRADE, "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), no_conn).await.status(), StatusCode::NOT_FOUND);
    let bad_conn_tok = Request::builder()
        .method(Method::GET)
        .uri("/ws")
        .header(header::HOST, DOOR_HOST)
        .header(header::ORIGIN, DOOR_ORIGIN)
        .header(header::UPGRADE, "websocket")
        .header(header::CONNECTION, "keep-alive-upgrade")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), bad_conn_tok).await.status(), StatusCode::NOT_FOUND);
    let bad_ver = Request::builder()
        .method(Method::GET)
        .uri("/ws")
        .header(header::HOST, DOOR_HOST)
        .header(header::ORIGIN, DOOR_ORIGIN)
        .header(header::UPGRADE, "websocket")
        .header(header::CONNECTION, "upgrade")
        .header("sec-websocket-version", "12")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), bad_ver).await.status(), StatusCode::NOT_FOUND);
    let empty_key = Request::builder()
        .method(Method::GET)
        .uri("/ws")
        .header(header::HOST, DOOR_HOST)
        .header(header::ORIGIN, DOOR_ORIGIN)
        .header(header::UPGRADE, "websocket")
        .header(header::CONNECTION, "upgrade")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "")
        .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), empty_key).await.status(), StatusCode::NOT_FOUND);
    let post_ws = base_ws(Method::POST)
        .header(header::ORIGIN, DOOR_ORIGIN)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), post_ws).await.status(), StatusCode::NOT_FOUND);

    // 4. Host or X-Forwarded-Host naming sibling changes nothing -> 404.
    let sib_host = Request::builder()
        .method(Method::GET)
        .uri("/ws")
        .header(header::HOST, MAIN_HOST)
        .header(header::ORIGIN, MAIN_ORIGIN)
        .header(header::UPGRADE, "websocket")
        .header(header::CONNECTION, "Upgrade")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), sib_host).await.status(), StatusCode::NOT_FOUND);
    let xfh_sib = base_ws(Method::GET)
        .header(header::ORIGIN, MAIN_ORIGIN)
        .header("x-forwarded-host", MAIN_HOST)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), xfh_sib).await.status(), StatusCode::NOT_FOUND);

    // 5. Normal GET and POST without Sec-Fetch-Site stay 404 even with right Origin + valid cookie.
    for (m, nav) in [(Method::GET, false), (Method::GET, true), (Method::POST, false)] {
        let mut b = Request::builder()
            .method(m)
            .uri("/")
            .header(header::HOST, DOOR_HOST)
            .header(header::ORIGIN, DOOR_ORIGIN)
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE));
        if nav {
            b = b.header("sec-fetch-mode", "navigate").header("sec-fetch-dest", "document");
        }
        assert_eq!(send(&f.app, home_peer(), b.body(Body::empty()).unwrap()).await.status(), StatusCode::NOT_FOUND);
    }

    // 6. Right handshake WITHOUT cookie -> 404 (never 101).
    let no_cookie = Request::builder()
        .method(Method::GET)
        .uri("/ws")
        .header(header::HOST, DOOR_HOST)
        .header(header::ORIGIN, DOOR_ORIGIN)
        .header(header::UPGRADE, "websocket")
        .header(header::CONNECTION, "keep-alive, Upgrade")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), no_cookie).await.status(), StatusCode::NOT_FOUND);

    // 7. End-to-end TCP: Sec-Fetch-Site absent + right Origin (uppercase host) + list-token Connection + valid cookie -> 101!
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Arc::clone(&f.app);
    let srv = tokio::spawn(async move {
        axum::serve(
            listener,
            noevia_server::router(app).into_make_service_with_connect_info::<serve::Conn>(),
        )
        .await
        .unwrap();
    });
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let upper_origin = DOOR_ORIGIN.replace(DOOR_HOST, &DOOR_HOST.to_ascii_uppercase());
    let req = format!(
        "GET /ws HTTP/1.1\r\nHost: {DOOR_HOST}\r\nOrigin: {upper_origin}\r\n\
         Upgrade: websocket\r\nConnection: keep-alive, Upgrade\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Cookie: {}={dc}\r\n\r\n",
        fork_door::DOOR_COOKIE
    );
    tcp.write_all(req.as_bytes()).await.unwrap();
    let mut buf = vec![0u8; 1024];
    let n = tcp.read(&mut buf).await.unwrap();
    assert!(
        String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 101"),
        "expected 101 without Sec-Fetch-Site, got: {:?}",
        String::from_utf8_lossy(&buf[..n])
    );
    srv.abort();

    // 8. Right handshake WITH revoked cookie -> 404 (never 101).
    fork_door::after_sign_out(&f.app, digest("owner-sess"));
    let revoked = base_ws(Method::GET)
        .header(header::ORIGIN, DOOR_ORIGIN)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), revoked).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn down_upstream_explicit_signout_and_disable_cut() {
    let bin = tempfile::tempdir().unwrap();
    install_fake_ssh(
        bin.path(),
        r#"
import sys, time
raw = b""
while b"\r\n\r\n" not in raw:
    chunk = sys.stdin.buffer.read1(4096)
    if not chunk:
        sys.exit(1)
    raw += chunk
sys.stdout.buffer.write(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
sys.stdout.buffer.flush()
for _ in range(200):
    msg = b"data: tick\n\n"
    sys.stdout.buffer.write(f"{len(msg):x}\r\n".encode() + msg + b"\r\n")
    sys.stdout.buffer.flush()
    time.sleep(0.05)
"#,
    );
    let f = fixture(
        true,
        Some(bin.path()),
        &[
            (fork_door::RECHECK_MS_ENV, "80"),
            (fork_door::CUT_MS_ENV, "300"),
        ],
    );
    let dc = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;

    let res = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri("/events")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let mut body = res.into_body();
    assert!(body.frame().await.is_some());
    let start = Instant::now();
    fork_door::after_sign_out(&f.app, digest("owner-sess"));
    assert!(
        tokio::time::timeout(Duration::from_millis(250), async {
            while body.frame().await.is_some() {}
        })
        .await
        .is_ok(),
        "explicit sign-out did not cut immediately ({:?})",
        start.elapsed()
    );

    // `disable_all` cuts new traffic and active streams immediately.
    let state = f.app.fork_door.as_ref().unwrap();
    state.disable_all(f.app.config.fork_door.as_ref());
    let after_disable = send(
        &f.app,
        home_peer(),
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
    assert_eq!(after_disable.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn door_auth_204_delete_signout_and_401_6s_retry_starting() {
    let bin = tempfile::tempdir().unwrap();
    let log_file = bin.path().join("auth_log.txt");
    let log_str = log_file.display().to_string();
    install_fake_ssh(
        bin.path(),
        &format!(
            r#"
import sys
while True:
    raw = b""
    while b"\r\n\r\n" not in raw:
        chunk = sys.stdin.buffer.read1(4096)
        if not chunk:
            sys.exit(0)
        raw += chunk
    head, rest = raw.split(b"\r\n\r\n", 1)
    head_s = head.decode("latin1")
    line = head_s.split("\r\n", 1)[0]
    cl = 0
    for hl in head_s.split("\r\n")[1:]:
        if hl.lower().startswith("content-length:"):
            cl = int(hl.split(":", 1)[1].strip())
    while len(rest) < cl:
        rest += sys.stdin.buffer.read1(4096)
    with open("{log_str}", "a") as lf:
        lf.write(line + "\n")
    if line.startswith("POST /api/auth/door-session"):
        if cl == 0:
            resp = b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n"
        else:
            resp = b"HTTP/1.1 204 No Content\r\nSet-Cookie: t3_session_0123456789ab=t3a; Path=/; HttpOnly\r\n\r\n"
    elif line.startswith("DELETE /api/auth/door-session"):
        resp = b"HTTP/1.1 204 No Content\r\n\r\n"
    elif line.startswith("GET /ok "):
        resp = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"
    else:
        resp = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n"
    sys.stdout.buffer.write(resp)
    sys.stdout.buffer.flush()
"#
        ),
    );
    let key_dir = tempfile::tempdir().unwrap();
    let sign_key_path = key_dir.path().join("ed25519.key");
    let _pub_b64 = fork_door::generate_signing_key_file(&sign_key_path).unwrap();
    let sign_key_str = sign_key_path.display().to_string();
    let f = fixture(
        true,
        Some(bin.path()),
        &[
            (fork_door::SIGNING_KEY_FILE_ENV, &sign_key_str),
            (fork_door::AUD_ENV, "noevia-fork"),
        ],
    );
    let dc_ok = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;

    // Session A: obtains cookie (204), serves 200 /ok, then explicit sign-out calls DELETE /api/auth/door-session.
    let ok_res = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri("/ok")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={dc_ok}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(ok_res.status(), StatusCode::OK);
    let _ = ok_res.into_body().collect().await.unwrap();
    fork_door::after_sign_out(&f.app, digest("owner-sess"));
    tokio::time::sleep(Duration::from_millis(150)).await;
    let log_after_ok = std::fs::read_to_string(&log_file).unwrap();
    assert!(
        log_after_ok.lines().any(|l| l.starts_with("DELETE /api/auth/door-session")),
        "expected DELETE /api/auth/door-session on sign-out: {log_after_ok}"
    );

    // Session B: fresh sign-in obtains cookie (204), then hits 401 from /data -> clears vault,
    // returns 503 "Starting…" with Retry-After: 6, and stays in cooldown.
    let db = Connection::open(db_path(&f._dir.path().join("data"))).unwrap();
    let now_ms = noevia_server::identity::now_ms();
    db.execute(
        "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip) \
         VALUES(?1,?2,?3,?4,?4,?5,'test-ua','127.0.0.1')",
        (digest("owner-sess-b"), OWNER_ID, digest("owner-csrf-b"), now_ms, now_ms + 3_600_000),
    ).unwrap();
    drop(db);
    let _ = std::fs::write(&log_file, "");
    let dc = mint_and_exchange(&f.app, "owner-sess-b", "owner-csrf-b").await;
    let r1 = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri("/data")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(r1.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(r1.headers().get(header::RETRY_AFTER).unwrap(), "6");
    let b1 = r1.into_body().collect().await.unwrap().to_bytes();
    assert!(String::from_utf8_lossy(&b1).contains("Starting"));

    // Second request immediately stays in 6 s cooldown and does NOT send a second POST assertion.
    let r2 = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri("/data")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(r2.status(), StatusCode::SERVICE_UNAVAILABLE);
    let log = std::fs::read_to_string(&log_file).unwrap();
    let posts = log.lines().filter(|l| l.starts_with("POST /api/auth/door-session")).count();
    assert_eq!(posts, 1, "expected 6 s cooldown to prevent immediate second POST: {log}");
}

#[tokio::test]
async fn unauth_ticket_and_logout_return_neutral_404_without_oracle_or_lockout() {
    let f = fixture(true, None, &[]);
    // Stranger floods /api/continue/ticket with wrong Content-Type (30 calls > owner's 20/min).
    for _ in 0..30 {
        let r = send(
            &f.app,
            home_peer(),
            Request::builder()
                .method(Method::POST)
                .uri(fork_door::TICKET_PATH)
                .header(header::HOST, MAIN_HOST)
                .header(header::ORIGIN, MAIN_ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header(header::CONTENT_TYPE, "text/plain")
                .body(Body::from("not-json"))
                .unwrap(),
        )
        .await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "must not leak 415/429 to strangers");
        assert!(r.headers().get(header::SET_COOKIE).is_none());
    }
    // Owner still mints a ticket immediately (stranger flood never touched owner's bucket).
    let (_nc, nh) = start_handover(&f.app, "none").await;
    let _tk = mint_ticket(&f.app, "owner-sess", "owner-csrf", &nh).await;

    // Signed-out POST /_door/logout (both no cookie and unknown canonical cookie) returns bare 404 with NO Set-Cookie.
    for hdr_cookie in [None, Some(format!("{}=AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE", fork_door::DOOR_COOKIE))] {
        let mut req_b = Request::builder()
            .method(Method::POST)
            .uri(fork_door::LOGOUT_PATH)
            .header(header::HOST, DOOR_HOST)
            .header(header::ORIGIN, DOOR_ORIGIN)
            .header("sec-fetch-site", "same-origin");
        if let Some(c) = hdr_cookie {
            req_b = req_b.header(header::COOKIE, c);
        }
        let lo = send(&f.app, home_peer(), req_b.body(Body::empty()).unwrap()).await;
        assert_eq!(lo.status(), StatusCode::NOT_FOUND);
        assert!(lo.headers().get(header::SET_COOKIE).is_none());
    }
}

#[tokio::test]
async fn sse_streams_multiple_frames_and_client_drop_ends_ssh_cleanly() {
    let bin = tempfile::tempdir().unwrap();
    let pid_file = bin.path().join("ssh_pid.txt");
    let pid_s = pid_file.display().to_string();
    install_fake_ssh(
        bin.path(),
        &format!(
            r#"
import os, sys, time
with open("{pid_s}", "w") as f:
    f.write(str(os.getpid()))
raw = b""
while b"\r\n\r\n" not in raw:
    chunk = sys.stdin.buffer.read1(4096)
    if not chunk:
        sys.exit(0)
    raw += chunk
sys.stdout.buffer.write(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
sys.stdout.buffer.flush()
for i in range(4):
    msg = f"data: tick-{{i}}\n\n".encode()
    sys.stdout.buffer.write(f"{{len(msg):x}}\r\n".encode() + msg + b"\r\n")
    sys.stdout.buffer.flush()
    time.sleep(0.03)
# Wait silently after 4th frame (tests client-drop waking tx.closed() -> SIGKILL via kill_on_drop).
time.sleep(10)
"#
        ),
    );
    let f = fixture(true, Some(bin.path()), &[]);
    let dc = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;
    let res = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri("/events")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let mut body = res.into_body();
    let mut seen = String::new();
    for _ in 0..4 {
        let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
            .await
            .expect("SSE killed prematurely")
            .expect("SSE ended early")
            .unwrap();
        if let Ok(d) = frame.into_data() {
            seen.push_str(&String::from_utf8_lossy(&d));
        }
    }
    assert!(seen.contains("tick-0") && seen.contains("tick-3"), "got: {seen}");
    // Dropping client body ends pump cleanly AND kills fake SSH child (dead or zombie in /proc).
    let pid: u32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    drop(body);
    let mut exited = false;
    for _ in 0..25 {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(_) => { exited = true; break; }
            Ok(stat) if stat.split_whitespace().nth(2) == Some("Z") => { exited = true; break; }
            Ok(_) => {}
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    assert!(exited, "dropping SSE client did not terminate fake SSH child pid={pid} within 2s");
    assert_eq!(f.app.fork_door.as_ref().unwrap().sessions.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn ws_voice_allows_binary_frames_and_ws_401_retries_starting() {
    let bin = tempfile::tempdir().unwrap();
    install_fake_ssh(
        bin.path(),
        r#"
import sys
while True:
    raw = b""
    while b"\r\n\r\n" not in raw:
        chunk = sys.stdin.buffer.read1(4096)
        if not chunk:
            sys.exit(0)
        raw += chunk
    line = raw.decode("latin1").split("\r\n", 1)[0]
    if line.startswith("POST /api/auth/door-session"):
        cl = 0
        for hl in raw.decode("latin1").split("\r\n")[1:]:
            if hl.lower().startswith("content-length:"):
                cl = int(hl.split(":", 1)[1].strip())
        rest = raw.split(b"\r\n\r\n", 1)[1]
        while len(rest) < cl:
            rest += sys.stdin.buffer.read1(4096)
        sys.stdout.buffer.write(b"HTTP/1.1 204 No Content\r\nSet-Cookie: t3_session_0123456789ab=v1; Path=/; HttpOnly\r\n\r\n")
        sys.stdout.buffer.flush()
    elif "/ws?case=401" in line:
        sys.stdout.buffer.write(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n")
        sys.stdout.buffer.flush()
    else:
        sys.stdout.buffer.write(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
            b"Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n"
        )
        sys.stdout.buffer.flush()
        while True:
            chunk = sys.stdin.buffer.read1(4096)
            if not chunk:
                break
            sys.stdout.buffer.write(chunk)
            sys.stdout.buffer.flush()
"#,
    );
    let key_dir = tempfile::tempdir().unwrap();
    let sign_key_path = key_dir.path().join("ed25519.key");
    let _pub = fork_door::generate_signing_key_file(&sign_key_path).unwrap();
    let key_str = sign_key_path.display().to_string();
    let f = fixture(
        true,
        Some(bin.path()),
        &[(fork_door::SIGNING_KEY_FILE_ENV, &key_str), (fork_door::AUD_ENV, "noevia-fork")],
    );
    let dc = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Arc::clone(&f.app);
    let srv = tokio::spawn(async move {
        axum::serve(listener, noevia_server::router(app).into_make_service_with_connect_info::<serve::Conn>())
            .await
            .unwrap();
    });
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // 1. Binary frame on /ws/voice is echoed (allowed).
    let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {DOOR_HOST}\r\nOrigin: {DOOR_ORIGIN}\r\n\
         Sec-Fetch-Site: same-origin\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Cookie: {}={dc}\r\n\r\n",
        fork_door::VOICE_WS_PATH, fork_door::DOOR_COOKIE
    );
    tcp.write_all(req.as_bytes()).await.unwrap();
    let mut buf = vec![0u8; 1024];
    let n = tcp.read(&mut buf).await.unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 101"));
    tcp.write_all(&[0x82, 0x82, 0, 0, 0, 0, 0x01, 0x02]).await.unwrap();
    let n2 = tokio::time::timeout(Duration::from_millis(500), tcp.read(&mut buf)).await.unwrap().unwrap();
    assert!(n2 > 0, "binary frame on /ws/voice must be forwarded");

    // 2. WS 401 returns 503 "Starting…" with Retry-After: 6 and clears vaulted cookie.
    let mut tcp2 = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req2 = format!(
        "GET /ws?case=401 HTTP/1.1\r\nHost: {DOOR_HOST}\r\nOrigin: {DOOR_ORIGIN}\r\n\
         Sec-Fetch-Site: same-origin\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Cookie: {}={dc}\r\n\r\n",
        fork_door::DOOR_COOKIE
    );
    tcp2.write_all(req2.as_bytes()).await.unwrap();
    let n3 = tcp2.read(&mut buf).await.unwrap();
    let head = String::from_utf8_lossy(&buf[..n3]);
    assert!(head.starts_with("HTTP/1.1 503"), "got: {head}");
    assert!(head.to_ascii_lowercase().contains("retry-after: 6"), "got: {head}");
    srv.abort();
}

#[tokio::test]
async fn cut_kills_before_slow_t3_delete_which_times_out_in_3s() {
    let bin = tempfile::tempdir().unwrap();
    let del_start = bin.path().join("del_start.txt");
    let del_pid = bin.path().join("del_pid.txt");
    let del_start_s = del_start.display().to_string();
    let del_pid_s = del_pid.display().to_string();
    install_fake_ssh(
        bin.path(),
        &format!(
            r#"
import os, sys, time
while True:
    raw = b""
    while b"\r\n\r\n" not in raw:
        chunk = sys.stdin.buffer.read1(4096)
        if not chunk:
            sys.exit(0)
        raw += chunk
    line = raw.decode("latin1").split("\r\n", 1)[0]
    if line.startswith("POST /api/auth/door-session"):
        cl = 0
        for hl in raw.decode("latin1").split("\r\n")[1:]:
            if hl.lower().startswith("content-length:"):
                cl = int(hl.split(":", 1)[1].strip())
        rest = raw.split(b"\r\n\r\n", 1)[1]
        while len(rest) < cl:
            rest += sys.stdin.buffer.read1(4096)
        sys.stdout.buffer.write(b"HTTP/1.1 204 No Content\r\nSet-Cookie: t3_session_0123456789ab=slow; Path=/; HttpOnly\r\n\r\n")
        sys.stdout.buffer.flush()
    elif line.startswith("DELETE /api/auth/door-session"):
        with open("{del_pid_s}", "w") as f:
            f.write(str(os.getpid()))
        with open("{del_start_s}", "w") as f:
            f.write("started\n")
        time.sleep(10)
    else:
        sys.stdout.buffer.write(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
        sys.stdout.buffer.flush()
        for _ in range(200):
            msg = b"data: tick\n\n"
            sys.stdout.buffer.write(f"{{len(msg):x}}\r\n".encode() + msg + b"\r\n")
            sys.stdout.buffer.flush()
            time.sleep(0.05)
"#
        ),
    );
    let key_dir = tempfile::tempdir().unwrap();
    let sign_key_path = key_dir.path().join("ed25519.key");
    let _pub = fork_door::generate_signing_key_file(&sign_key_path).unwrap();
    let key_str = sign_key_path.display().to_string();
    let f = fixture(
        true,
        Some(bin.path()),
        &[(fork_door::SIGNING_KEY_FILE_ENV, &key_str), (fork_door::AUD_ENV, "noevia-fork")],
    );
    let dc = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;
    let res = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri("/events")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let mut body = res.into_body();
    assert!(body.frame().await.is_some());
    let t0 = Instant::now();
    fork_door::after_sign_out(&f.app, digest("owner-sess"));
    assert!(
        tokio::time::timeout(Duration::from_millis(250), async {
            while body.frame().await.is_some() {}
        })
        .await
        .is_ok(),
        "slow T3 DELETE delayed cut ({:?})",
        t0.elapsed()
    );
    // Verify the slow DELETE actually ran and its fake SSH PID was killed by the 3 s timeout (not 10 s).
    let mut started = false;
    for _ in 0..20 {
        if del_start.exists() { started = true; break; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(started, "DELETE /api/auth/door-session was never sent");
    let pid: u32 = std::fs::read_to_string(&del_pid).unwrap().trim().parse().unwrap();
    let mut killed = false;
    for _ in 0..45 {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(_) => { killed = true; break; }
            Ok(stat) if stat.split_whitespace().nth(2) == Some("Z") => { killed = true; break; }
            Ok(_) => {}
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(killed, "slow DELETE fake SSH pid={pid} was not killed by 3 s timeout");
    assert!(t0.elapsed() < Duration::from_secs(6));
}

#[tokio::test]
async fn per_request_db_check_uri_strip_413_close_and_late_vault() {
    let bin = tempfile::tempdir().unwrap();
    let seen_file = bin.path().join("seen_req.txt");
    let seen_s = seen_file.display().to_string();
    let del_file = bin.path().join("late_del.txt");
    let del_s = del_file.display().to_string();
    install_fake_ssh(
        bin.path(),
        &format!(
            r#"
import sys, time
count = 0
while True:
    raw = b""
    while b"\r\n\r\n" not in raw:
        chunk = sys.stdin.buffer.read1(4096)
        if not chunk:
            sys.exit(0)
        raw += chunk
    line = raw.decode("latin1").split("\r\n", 1)[0]
    if line.startswith("POST /api/auth/door-session"):
        cl = 0
        for hl in raw.decode("latin1").split("\r\n")[1:]:
            if hl.lower().startswith("content-length:"):
                cl = int(hl.split(":", 1)[1].strip())
        rest = raw.split(b"\r\n\r\n", 1)[1]
        while len(rest) < cl:
            rest += sys.stdin.buffer.read1(4096)
        sys.stdout.buffer.write(b"HTTP/1.1 204 No Content\r\nSet-Cookie: t3_session_0123456789ab=late1; Path=/; HttpOnly\r\n\r\n")
        sys.stdout.buffer.flush()
    elif line.startswith("DELETE /api/auth/door-session"):
        with open("{del_s}", "a") as f:
            f.write("del\n")
        sys.stdout.buffer.write(b"HTTP/1.1 204 No Content\r\n\r\n")
        sys.stdout.buffer.flush()
    elif "/close-me" in line:
        count += 1
        with open("{seen_s}", "a") as f:
            f.write(f"close-{{count}}:{{line}}\n")
        sys.stdout.buffer.write(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\nok")
        sys.stdout.buffer.flush()
        # Stay open so the test catches missing upstream_says_close() (not masked by EOF).
    elif "/hold-sse" in line:
        sys.stdout.buffer.write(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n")
        sys.stdout.buffer.flush()
        sys.stdout.buffer.write(b"a\r\ndata: hi\n\n\r\n")
        sys.stdout.buffer.flush()
        time.sleep(5)
    else:
        with open("{seen_s}", "a") as f:
            f.write(line + "\n")
        sys.stdout.buffer.write(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
        sys.stdout.buffer.flush()
"#
        ),
    );
    let key_dir = tempfile::tempdir().unwrap();
    let sign_key_path = key_dir.path().join("ed25519.key");
    let _pub = fork_door::generate_signing_key_file(&sign_key_path).unwrap();
    let key_str = sign_key_path.display().to_string();
    let f = fixture(
        true,
        Some(bin.path()),
        &[(fork_door::SIGNING_KEY_FILE_ENV, &key_str), (fork_door::AUD_ENV, "noevia-fork")],
    );
    let dc = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;

    // 1. Absolute-form URI is stripped to path_and_query before reaching T3.
    let abs_ok = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri(format!("https://{DOOR_HOST}/stripped?a=1"))
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(abs_ok.status(), StatusCode::OK);
    let seen = std::fs::read_to_string(&seen_file).unwrap();
    assert!(seen.contains("GET /stripped?a=1 HTTP/1.1"), "got: {seen}");
    assert!(!seen.contains("https://"), "absolute URI leaked to T3: {seen}");

    // 2. Strict door-host path rejection: //, %2e, /api/continue/foo, and ALL /api/auth/door-* -> 404 (even signed in!).
    for bad in [
        "/a//b", "/a%2eb", "/api/continue/x",
        "/api/auth/door-session", "/api/auth/door-question/q-1", "/api/auth/door-approval",
        "/API/AUTH/DOOR-future", "/api/auth/door-%73ession",
    ] {
        let r = send(
            &f.app,
            home_peer(),
            Request::builder()
                .method(Method::GET)
                .uri(bad)
                .header(header::HOST, DOOR_HOST)
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "bad/internal path {bad} must 404");
    }
    let seen_after_blocked = std::fs::read_to_string(&seen_file).unwrap();
    assert!(!seen_after_blocked.to_ascii_lowercase().contains("/api/auth/door-"), "internal door path leaked to T3: {seen_after_blocked}");

    // 2b. Duplicate or non-numeric Content-Length -> 404 (never forwarded).
    let dup_cl = send(
        &f.app, home_peer(),
        Request::builder().method(Method::POST).uri("/upload-dup")
            .header(header::HOST, DOOR_HOST).header(header::ORIGIN, DOOR_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_LENGTH, "1")
            .header(header::CONTENT_LENGTH, "1")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
            .body(Body::empty()).unwrap(),
    ).await;
    assert_eq!(dup_cl.status(), StatusCode::NOT_FOUND);

    // 3. >50 MB Content-Length upload returns 413 and does NOT mark T3 down.
    let big = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::POST)
            .uri("/upload")
            .header(header::HOST, DOOR_HOST)
            .header(header::ORIGIN, DOOR_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_LENGTH, (51 * 1024 * 1024).to_string())
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(big.status() == StatusCode::PAYLOAD_TOO_LARGE);
    // Must NOT have opened SSH for the rejected 51 MB upload.
    assert!(!std::fs::read_to_string(&seen_file).unwrap_or_default().contains("/upload"));

    // 4. Connection: close response is NOT pooled for reuse.
    // Start from an empty pool: how many lines the requests above left there depends on timing.
    let sess = f.app.fork_door.as_ref().unwrap().sessions.lock().unwrap().values().next().cloned().unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    while sess.live.take_idle_registered().is_some() {}
    let c1 = send(
        &f.app, home_peer(),
        Request::builder().method(Method::GET).uri("/close-me")
            .header(header::HOST, DOOR_HOST).header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
            .body(Body::empty()).unwrap(),
    ).await;
    assert_eq!(c1.status(), StatusCode::OK);
    let _ = c1.into_body().collect().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(sess.live.take_idle_registered().is_none(), "Connection: close line must not be pooled");

    // 5. HTTP_MAX_OPEN permit stays held while SSE body is still open, released on drop.
    let before = f.app.fork_door.as_ref().unwrap().http_slots.available_permits();
    let sse = send(
        &f.app, home_peer(),
        Request::builder().method(Method::GET).uri("/hold-sse")
            .header(header::HOST, DOOR_HOST).header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
            .body(Body::empty()).unwrap(),
    ).await;
    assert_eq!(sse.status(), StatusCode::OK);
    let mut sse_body = sse.into_body();
    assert!(sse_body.frame().await.is_some());
    assert_eq!(f.app.fork_door.as_ref().unwrap().http_slots.available_permits(), before - 1);
    drop(sse_body);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(f.app.fork_door.as_ref().unwrap().http_slots.available_permits(), before);

    // 6. Per-request DB check cuts immediately when DB row is deleted (no 15 s wait!).
    let db = Connection::open(db_path(&f._dir.path().join("data"))).unwrap();
    db.execute("DELETE FROM sessions WHERE id_hash=?1", [digest("owner-sess")]).unwrap();
    drop(db);
    let after_del = send(
        &f.app, home_peer(),
        Request::builder().method(Method::GET).uri("/after-db-del")
            .header(header::HOST, DOOR_HOST).header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
            .body(Body::empty()).unwrap(),
    ).await;
    assert_eq!(after_del.status(), StatusCode::NOT_FOUND);
    assert!(f.app.fork_door.as_ref().unwrap().sessions.lock().unwrap().is_empty());

    // 7. Race: after_sign_out records main_session_id_hash in revoked_mains. Re-insert a ticket
    //    after after_sign_out (simulating consume_ticket_at + DB check finishing right before
    //    after_sign_out drained tickets) so ONLY revoked_mains blocks serve_exchange.
    let db = Connection::open(db_path(&f._dir.path().join("data"))).unwrap();
    let now_ms = noevia_server::identity::now_ms();
    db.execute(
        "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip) \
         VALUES(?1,?2,?3,?4,?4,?5,'test-ua','127.0.0.1')",
        (digest("race-sess"), OWNER_ID, digest("race-csrf"), now_ms, now_ms + 3_600_000),
    ).unwrap();
    let race_epoch: i64 = db.query_row(
        "SELECT credential_epoch FROM users WHERE id=?1",
        [OWNER_ID],
        |r| r.get(0),
    ).unwrap();
    drop(db);
    let (nc, nh) = start_handover(&f.app, "none").await;
    fork_door::after_sign_out(&f.app, digest("race-sess"));
    let nh_bytes = fork_door::decode_canonical_b64url_32(&nh).unwrap();
    let ticket = f.app.fork_door.as_ref().unwrap().mint_ticket_at(
        digest("race-sess"),
        Some(race_epoch),
        OWNER_ID.into(),
        DOOR_ORIGIN.into(),
        nh_bytes,
        noevia_server::identity::now_ms(),
    ).unwrap();
    let late = send(
        &f.app, home_peer(),
        Request::builder().method(Method::POST).uri(fork_door::EXCHANGE_PATH)
            .header(header::HOST, DOOR_HOST).header(header::ORIGIN, MAIN_ORIGIN)
            .header("sec-fetch-site", "same-site")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, format!("{}={nc}", fork_door::NONCE_COOKIE))
            .body(Body::from(format!("ticket={}", ticket.as_str()))).unwrap(),
    ).await;
    assert_eq!(late.status(), StatusCode::NOT_FOUND);
    assert!(f.app.fork_door.as_ref().unwrap().sessions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn late_t3_cookie_after_cut_is_never_stored_and_sends_delete() {
    let bin = tempfile::tempdir().unwrap();
    let del_file = bin.path().join("late_del.txt");
    let del_s = del_file.display().to_string();
    install_fake_ssh(
        bin.path(),
        &format!(
            r#"
import sys, time
while True:
    raw = b""
    while b"\r\n\r\n" not in raw:
        chunk = sys.stdin.buffer.read1(4096)
        if not chunk:
            sys.exit(0)
        raw += chunk
    line = raw.decode("latin1").split("\r\n", 1)[0]
    if line.startswith("POST /api/auth/door-session"):
        cl = 0
        for hl in raw.decode("latin1").split("\r\n")[1:]:
            if hl.lower().startswith("content-length:"):
                cl = int(hl.split(":", 1)[1].strip())
        rest = raw.split(b"\r\n\r\n", 1)[1]
        while len(rest) < cl:
            rest += sys.stdin.buffer.read1(4096)
        time.sleep(0.25)
        sys.stdout.buffer.write(b"HTTP/1.1 204 No Content\r\nSet-Cookie: t3_session_0123456789ab=late; Path=/; HttpOnly\r\n\r\n")
        sys.stdout.buffer.flush()
    elif line.startswith("DELETE /api/auth/door-session"):
        with open("{del_s}", "a") as f:
            f.write("deleted\n")
        sys.stdout.buffer.write(b"HTTP/1.1 204 No Content\r\n\r\n")
        sys.stdout.buffer.flush()
    else:
        sys.stdout.buffer.write(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
        sys.stdout.buffer.flush()
"#
        ),
    );
    let key_dir = tempfile::tempdir().unwrap();
    let sign_key_path = key_dir.path().join("ed25519.key");
    let _pub = fork_door::generate_signing_key_file(&sign_key_path).unwrap();
    let key_str = sign_key_path.display().to_string();
    let f = fixture(
        true,
        Some(bin.path()),
        &[(fork_door::SIGNING_KEY_FILE_ENV, &key_str), (fork_door::AUD_ENV, "noevia-fork")],
    );
    let _dc = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;
    let sess = f.app.fork_door.as_ref().unwrap().sessions.lock().unwrap().values().next().cloned().unwrap();
    let settings = f.app.config.fork_door.clone().unwrap();
    // Sign-out completes BEFORE the late T3 Set-Cookie arrives (exercises if_open == None -> DELETE).
    fork_door::after_sign_out(&f.app, digest("owner-sess"));
    let stored = fork_door::vault_or_delete_t3_cookie(
        &settings,
        &sess,
        "t3_session_0123456789ab".into(),
        "late".into(),
    );
    assert!(!stored, "cut session must never vault a late T3 cookie");
    assert!(sess.vaulted_cookie_pairs().is_empty(), "cut session must never vault a late T3 cookie");
    let mut del_arrived = false;
    for _ in 0..30 {
        if del_file.exists() { del_arrived = true; break; }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    assert!(del_arrived, "late T3 cookie after cut did not trigger DELETE /api/auth/door-session");
}

#[tokio::test]
async fn ws_non_101_paths_key_body_and_accept_strictly_refused() {
    let bin = tempfile::tempdir().unwrap();
    let seen_file = bin.path().join("seen_ws.txt");
    let seen_s = seen_file.display().to_string();
    install_fake_ssh(
        bin.path(),
        &format!(
            r#"
import os, sys
pid = os.getpid()
while True:
    raw = b""
    while b"\r\n\r\n" not in raw:
        chunk = sys.stdin.buffer.read1(4096)
        if not chunk:
            sys.exit(0)
        raw += chunk
    head, rest = raw.split(b"\r\n\r\n", 1)
    line = head.decode("latin1").split("\r\n", 1)[0]
    with open("{seen_s}", "a") as f:
        f.write(f"{{pid}}:{{line}}\n")
    if "case=200" in line:
        body = b"secret-page-body"
        sys.stdout.buffer.write(
            f"HTTP/1.1 200 OK\r\nSet-Cookie: t3_session_0123456789ab=leaked; Path=/\r\nContent-Type: text/plain\r\nContent-Length: {{len(body)}}\r\n\r\n".encode("ascii") + body
        )
        sys.stdout.buffer.flush()
    elif "case=302" in line:
        body = b"redirect-body"
        sys.stdout.buffer.write(
            f"HTTP/1.1 302 Found\r\nLocation: /other\r\nContent-Length: {{len(body)}}\r\n\r\n".encode("ascii") + body
        )
        sys.stdout.buffer.flush()
    elif "case=401" in line:
        body = b"unauth-body"
        sys.stdout.buffer.write(
            f"HTTP/1.1 401 Unauthorized\r\nContent-Length: {{len(body)}}\r\n\r\n".encode("ascii") + body
        )
        sys.stdout.buffer.flush()
    elif "case=500" in line:
        body = b"err-body"
        sys.stdout.buffer.write(
            f"HTTP/1.1 500 Internal Server Error\r\nContent-Length: {{len(body)}}\r\n\r\n".encode("ascii") + body
        )
        sys.stdout.buffer.flush()
    elif "case=bad_accept" in line:
        sys.stdout.buffer.write(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
            b"Sec-WebSocket-Accept: AAAAAAAAAAAAAAAAAAAAAAAAAAA=\r\n\r\n"
        )
        sys.stdout.buffer.flush()
    elif "case=bad_upgrade" in line:
        sys.stdout.buffer.write(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: h2c\r\nConnection: Upgrade\r\n"
            b"Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n"
        )
        sys.stdout.buffer.flush()
    elif "case=bad_conn" in line:
        sys.stdout.buffer.write(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: keep-alive\r\n"
            b"Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n"
        )
        sys.stdout.buffer.flush()
    elif "case=ok" in line:
        sys.stdout.buffer.write(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
            b"Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n"
        )
        sys.stdout.buffer.flush()
        while True:
            chunk = sys.stdin.buffer.read1(4096)
            if not chunk:
                break
            sys.stdout.buffer.write(chunk)
            sys.stdout.buffer.flush()
    else:
        body = b"normal-http-ok"
        sys.stdout.buffer.write(
            f"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {{len(body)}}\r\n\r\n".encode("ascii") + body
        )
        sys.stdout.buffer.flush()
"#
        ),
    );
    let f = fixture(true, Some(bin.path()), &[]);
    let dc = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;
    let ws_key = "dGhlIHNhbXBsZSBub25jZQ==";
    let req_ws = |uri: &str, key: &str| {
        Request::builder()
            .method(Method::GET)
            .uri(uri)
            .header(header::HOST, DOOR_HOST)
            .header(header::ORIGIN, DOOR_ORIGIN)
            .header(header::UPGRADE, "websocket")
            .header(header::CONNECTION, "keep-alive, Upgrade")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", key)
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
    };

    // 1. Upgrade on non-WS paths never reaches upstream (bare 404).
    for path in ["/", "/api/environment/shell", "/ws/other", "/ws/"] {
        let r = send(&f.app, home_peer(), req_ws(path, ws_key).body(Body::empty()).unwrap()).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "path {path}");
        assert!(r.headers().get(header::SET_COOKIE).is_none());
    }
    // 2. Body in handshake (Content-Length != 0 or Transfer-Encoding) never reaches upstream.
    let cl_req = req_ws("/ws?case=ok", ws_key)
        .header(header::CONTENT_LENGTH, "4")
        .body(Body::from("body"))
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), cl_req).await.status(), StatusCode::NOT_FOUND);
    let te_req = req_ws("/ws?case=ok", ws_key)
        .header(header::TRANSFER_ENCODING, "chunked")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, home_peer(), te_req).await.status(), StatusCode::NOT_FOUND);

    // 3. Short / invalid / non-canonical Sec-WebSocket-Key never reaches upstream.
    for bad_key in ["k1", "short==", "dGhlIHNhbXBsZSBub25jZR==", "dGhlIHNhbXBsZSBub25jZQ="] {
        let r = send(&f.app, home_peer(), req_ws("/ws?case=ok", bad_key).body(Body::empty()).unwrap()).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "bad key {bad_key}");
    }
    assert!(!seen_file.exists(), "refused WS paths/bodies/keys must never reach upstream");

    // 4. Non-101 upstream responses (200, 302, 401, 500) become bare 404 without body or cookie,
    //    and are NOT returned to the idle pool.
    for case in ["200", "302", "401", "500"] {
        let r = send(&f.app, home_peer(), req_ws(&format!("/ws?case={case}"), ws_key).body(Body::empty()).unwrap()).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "non-101 case={case}");
        assert!(r.headers().get(header::SET_COOKIE).is_none(), "no cookie leak on case={case}");
        let body = r.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&body[..], b"Not found\n", "no upstream body leak on case={case}");
    }
    let log_non101 = std::fs::read_to_string(&seen_file).unwrap();
    let non101_pids: std::collections::HashSet<&str> = log_non101
        .lines()
        .filter_map(|l| l.split_once(':').map(|(p, _)| p))
        .collect();
    assert_eq!(non101_pids.len(), 4, "each non-101 must close its SSH pipe cleanly: {log_non101}");
    // Follow-up normal HTTP GET / must spawn a NEW SSH PID (never reuse a non-101 pipe).
    let http_ok = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri("/")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .header(header::COOKIE, format!("{}={dc}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(http_ok.status(), StatusCode::OK);
    let _ = http_ok.into_body().collect().await.unwrap();
    let log_after_http = std::fs::read_to_string(&seen_file).unwrap();
    let http_pid = log_after_http
        .lines()
        .rev()
        .find(|l| l.contains("GET / "))
        .and_then(|l| l.split_once(':').map(|(p, _)| p))
        .unwrap();
    assert!(
        !non101_pids.contains(http_pid),
        "non-101 upstream pipe must never be pooled/reused by HTTP: {log_after_http}"
    );

    // 5. Invalid 101 replies (wrong Accept, wrong Upgrade, missing Connection: upgrade) -> bare 404.
    for case in ["bad_accept", "bad_upgrade", "bad_conn"] {
        let r = send(&f.app, home_peer(), req_ws(&format!("/ws?case={case}"), ws_key).body(Body::empty()).unwrap()).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "bad 101 case={case}");
        assert!(r.headers().get(header::SET_COOKIE).is_none());
    }

    // 6. Real TCP /ws?case=ok succeeds with 101 in BOTH header variants (WebKit & Chromium).
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Arc::clone(&f.app);
    let srv = tokio::spawn(async move {
        axum::serve(
            listener,
            noevia_server::router(app).into_make_service_with_connect_info::<serve::Conn>(),
        )
        .await
        .unwrap();
    });
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    for (label, sfs_line, conn_line) in [
        ("webkit", "Sec-Fetch-Site: same-origin\r\n", "Connection: Upgrade\r\n"),
        ("chromium", "", "Connection: keep-alive, Upgrade\r\n"),
    ] {
        let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "GET /ws?case=ok HTTP/1.1\r\nHost: {DOOR_HOST}\r\nOrigin: {DOOR_ORIGIN}\r\n\
             {sfs_line}Upgrade: websocket\r\n{conn_line}\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {ws_key}\r\n\
             Cookie: {}={dc}\r\n\r\n",
            fork_door::DOOR_COOKIE
        );
        tcp.write_all(req.as_bytes()).await.unwrap();
        let mut buf = vec![0u8; 1024];
        let n = tcp.read(&mut buf).await.unwrap();
        let head = String::from_utf8_lossy(&buf[..n]);
        assert!(head.starts_with("HTTP/1.1 101"), "{label} expected 101, got: {head}");
        assert!(head.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "{label} accept mismatch: {head}");
    }
    srv.abort();
}

#[tokio::test]
async fn exchange_page_same_origin_chain_blocks_same_site_root_and_single_use_ticket() {
    let bin = tempfile::tempdir().unwrap();
    let seen_file = bin.path().join("seen_root.txt");
    let seen_s = seen_file.display().to_string();
    install_fake_ssh(
        bin.path(),
        &format!(
            r#"
import sys
while True:
    raw = b""
    while b"\r\n\r\n" not in raw:
        chunk = sys.stdin.buffer.read1(4096)
        if not chunk:
            sys.exit(0)
        raw += chunk
    line = raw.decode("latin1").split("\r\n", 1)[0]
    with open("{seen_s}", "a") as f:
        f.write(line + "\n")
    body = b"door-root-ok"
    sys.stdout.buffer.write(
        f"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {{len(body)}}\r\n\r\n".encode("ascii") + body
    )
    sys.stdout.buffer.flush()
"#
        ),
    );
    let f = fixture(true, Some(bin.path()), &[]);

    // 1. Real browser start (top-level navigation from Noevia / external link).
    let (nonce_cookie, nonce_hash) = start_handover(&f.app, "cross-site").await;
    // 2. Owner mints single-use ticket on main_origin.
    let ticket = mint_ticket(&f.app, "owner-sess", "owner-csrf", &nonce_hash).await;
    // 3. Browser submits form POST /_door/exchange from main_origin -> Sec-Fetch-Site: same-site.
    let canary = "canary-secret-echo-xyz";
    let ex_res = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::POST)
            .uri(fork_door::EXCHANGE_PATH)
            .header(header::HOST, DOOR_HOST)
            .header(header::ORIGIN, MAIN_ORIGIN)
            .header("sec-fetch-site", "same-site")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, format!("{}={nonce_cookie}", fork_door::NONCE_COOKIE))
            .header("x-caller-echo", canary)
            .body(Body::from(format!("ticket={ticket}")))
            .unwrap(),
    )
    .await;
    assert_eq!(ex_res.status(), StatusCode::OK);
    assert!(ex_res.headers().get(header::LOCATION).is_none());
    assert_eq!(
        ex_res.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(
        ex_res.headers().get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        ex_res.headers().get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    assert_eq!(
        ex_res.headers().get(header::CONTENT_SECURITY_POLICY).and_then(|v| v.to_str().ok()),
        Some("default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
    );
    assert_eq!(
        ex_res.headers().get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        ex_res.headers().get(header::X_CONTENT_TYPE_OPTIONS).and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    let door_set = ex_res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|v| v.to_str().ok().filter(|s| s.starts_with(fork_door::DOOR_COOKIE)))
        .unwrap();
    assert!(door_set.contains("Path=/;"));
    assert!(door_set.contains("HttpOnly"));
    assert!(door_set.contains("Secure"));
    assert!(door_set.contains("SameSite=Strict"));
    let nonce_clear = ex_res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|v| v.to_str().ok().filter(|s| s.starts_with(fork_door::NONCE_COOKIE)))
        .unwrap();
    assert!(nonce_clear.contains("Max-Age=0"));
    let door_cookie = extract_cookie(&ex_res, fork_door::DOOR_COOKIE).unwrap();
    let body_bytes = ex_res.into_body().collect().await.unwrap().to_bytes();
    let html = std::str::from_utf8(&body_bytes).unwrap();
    assert_eq!(html, fork_door::EXCHANGE_CONTINUE_HTML);
    assert!(html.contains("<meta http-equiv=\"refresh\" content=\"0;url=/\">"));
    assert!(html.contains("<meta name=\"referrer\" content=\"no-referrer\">"));
    assert!(html.contains("<a href=\"/\">"));
    assert!(!html.to_ascii_lowercase().contains("<script"));
    assert!(!html.contains(canary));
    assert!(!html.contains(&ticket));
    assert!(!html.contains(&nonce_cookie));
    assert!(!html.contains(&door_cookie));
    assert!(!html.to_ascii_lowercase().contains("fork"));

    // 4. Plain GET / with Sec-Fetch-Site: same-site (and cross-site) stays 404 EVEN WITH valid cookie.
    for bad_site in ["same-site", "cross-site"] {
        let denied = send(
            &f.app,
            home_peer(),
            Request::builder()
                .method(Method::GET)
                .uri("/")
                .header(header::HOST, DOOR_HOST)
                .header("sec-fetch-site", bad_site)
                .header("sec-fetch-mode", "navigate")
                .header("sec-fetch-dest", "document")
                .header(header::COOKIE, format!("{}={door_cookie}", fork_door::DOOR_COOKIE))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(denied.status(), StatusCode::NOT_FOUND);
        assert!(denied.headers().get(header::SET_COOKIE).is_none());
    }
    assert!(!seen_file.exists(), "same-site/cross-site GET / must never reach upstream");

    // 5. Follow-up GET / initiated by the door's 200 page carries Sec-Fetch-Site: same-origin -> 200 OK.
    let ok_root = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri("/")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .header(header::COOKIE, format!("{}={door_cookie}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(ok_root.status(), StatusCode::OK);
    let root_body = ok_root.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&root_body[..], b"door-root-ok");
    assert!(seen_file.exists());

    // 6. Without a valid ticket, with a bogus ticket, or with a used ticket: bare 404,
    //    never the 200 continue page, never a Set-Cookie.
    let no_ticket = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::POST)
            .uri(fork_door::EXCHANGE_PATH)
            .header(header::HOST, DOOR_HOST)
            .header(header::ORIGIN, MAIN_ORIGIN)
            .header("sec-fetch-site", "same-site")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, format!("{}={nonce_cookie}", fork_door::NONCE_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let bogus = exchange_ticket(
        &f.app,
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        Some(&nonce_cookie),
        Some(MAIN_ORIGIN),
    )
    .await;
    let replay = exchange_ticket(&f.app, &ticket, Some(&nonce_cookie), Some(MAIN_ORIGIN)).await;
    for (label, res) in [("missing_ticket", no_ticket), ("bogus_ticket", bogus), ("used_ticket", replay)] {
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{label} must return 404");
        assert!(res.headers().get(header::SET_COOKIE).is_none(), "{label} must not set cookies");
        let b = res.into_body().collect().await.unwrap().to_bytes();
        let text = std::str::from_utf8(&b).unwrap_or("");
        assert!(!text.contains("http-equiv") && !text.contains("Continuing"), "{label} must not return the 200 continue page");
    }
}

async fn post_main(
    app: &Arc<App>,
    path: &str,
    origin: &str,
    fetch_site: &str,
    cookie: &str,
    csrf: &str,
    body: serde_json::Value,
) -> axum::response::Response {
    send(
        app,
        home_peer(),
        Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::HOST, MAIN_HOST)
            .header(header::ORIGIN, origin)
            .header("sec-fetch-site", fetch_site)
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-csrf-token", csrf)
            .header(header::COOKIE, cookie)
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

fn set_cookies(res: &axum::response::Response) -> Vec<String> {
    res.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok().map(str::to_owned))
        .collect()
}

const HOST_LOCKED_OWNER: &str = "__Host-noevia_session=owner-sess; __Host-noevia_csrf=owner-csrf";
const LEGACY_OWNER: &str = "cowork_session=owner-sess; cowork_csrf=owner-csrf";

/// The door reads the sign-in the same way the rest of the main host does: `__Host-noevia_*` first,
/// and the real sign-out route cuts the door session at once.
#[tokio::test]
async fn host_locked_sign_in_cookies_open_the_door_and_real_sign_out_cuts_it() {
    let f = fixture(true, None, &[]);
    let (nonce_cookie, nonce_hash) = start_handover(&f.app, "none").await;
    let body = serde_json::json!({ "nonce_hash": nonce_hash });

    // A present new-name cookie never falls back to the legacy one, and a duplicate is refused.
    for bad in [
        "__Host-noevia_session=stale; cowork_session=owner-sess; __Host-noevia_csrf=owner-csrf",
        "__Host-noevia_session=owner-sess; __Host-noevia_session=owner-sess; __Host-noevia_csrf=owner-csrf",
    ] {
        let r = post_main(&f.app, fork_door::TICKET_PATH, MAIN_ORIGIN, "same-origin", bad, "owner-csrf", body.clone()).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "{bad}");
        // Nothing is set; an old name that came along is only cleared, as on any address.
        let cookies = set_cookies(&r);
        assert!(cookies.iter().all(|c| c.starts_with("cowork_") && c.contains("Max-Age=0")), "{bad}: {cookies:?}");
    }

    let minted = post_main(&f.app, fork_door::TICKET_PATH, MAIN_ORIGIN, "same-origin", HOST_LOCKED_OWNER, "owner-csrf", body).await;
    assert_eq!(minted.status(), StatusCode::OK);
    let json: serde_json::Value =
        serde_json::from_slice(&minted.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let ticket = json["ticket"].as_str().unwrap().to_owned();
    let ex = exchange_ticket(&f.app, &ticket, Some(&nonce_cookie), Some(MAIN_ORIGIN)).await;
    assert_eq!(ex.status(), StatusCode::OK);
    let door = extract_cookie(&ex, fork_door::DOOR_COOKIE).unwrap();

    let out = post_main(&f.app, fork_door::SIGN_OUT_PATH, MAIN_ORIGIN, "same-origin", HOST_LOCKED_OWNER, "owner-csrf", serde_json::json!({})).await;
    assert_eq!(out.status(), StatusCode::OK);

    // Gone at once (the periodic re-check is 15 s away): the door logout no longer knows the cookie.
    let after = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::POST)
            .uri(fork_door::LOGOUT_PATH)
            .header(header::HOST, DOOR_HOST)
            .header(header::ORIGIN, DOOR_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={door}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(after.status(), StatusCode::NOT_FOUND);
    assert!(set_cookies(&after).is_empty());
}

/// With the old cookie names switched off the door accepts only the `__Host-` names. The main host
/// clears the old names on any answer, a refused ticket included, exactly as on an unknown address.
#[tokio::test]
async fn old_cookie_names_off_refuses_legacy_sign_in_at_the_ticket() {
    let f = fixture(true, None, &[("NOEVIA_OLD_COOKIE_NAMES", "0")]);
    let (_nonce_cookie, nonce_hash) = start_handover(&f.app, "none").await;
    let body = serde_json::json!({ "nonce_hash": nonce_hash });

    let refused = post_main(&f.app, fork_door::TICKET_PATH, MAIN_ORIGIN, "same-origin", LEGACY_OWNER, "owner-csrf", body.clone()).await;
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    let cleared = set_cookies(&refused);
    assert!(
        cleared.iter().all(|c| c.starts_with("cowork_") && c.contains("Max-Age=0")),
        "{cleared:?}"
    );
    let unknown = post_main(&f.app, "/api/no-such-address", MAIN_ORIGIN, "same-origin", LEGACY_OWNER, "owner-csrf", body.clone()).await;
    assert_eq!(cleared, set_cookies(&unknown));

    let minted = post_main(&f.app, fork_door::TICKET_PATH, MAIN_ORIGIN, "same-origin", HOST_LOCKED_OWNER, "owner-csrf", body).await;
    assert_eq!(minted.status(), StatusCode::OK);
}

/// A foreign page is stopped by the main host's own `/api/` origin gate before the door is asked, with
/// the same answer as for an address that does not exist.
#[tokio::test]
async fn foreign_origin_ticket_is_refused_like_any_other_api_address() {
    let f = fixture(true, None, &[]);
    for cookie in ["", HOST_LOCKED_OWNER] {
        let mut answers = Vec::new();
        for path in [fork_door::TICKET_PATH, "/api/no-such-address"] {
            let r = post_main(&f.app, path, "https://evil.example.test", "cross-site", cookie, "owner-csrf", serde_json::json!({})).await;
            let status = r.status();
            assert!(set_cookies(&r).is_empty());
            answers.push((status, r.into_body().collect().await.unwrap().to_bytes()));
        }
        assert_eq!(answers[0], answers[1]);
        assert_eq!(answers[0].0, StatusCode::FORBIDDEN);
    }
}

// ===========================================================================
// Desktop App PKCE Exchange (Half B — DX1 to DX6)
// ===========================================================================

fn seed_passkey_and_build_cose(
    data_dir: &Path,
    uid: &str,
    cred_id: &[u8; 16],
) -> (p256::ecdsa::SigningKey, String) {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    let sk = p256::ecdsa::SigningKey::random(&mut rand_core::OsRng);
    let pt = sk.verifying_key().to_encoded_point(false);
    // Minimal canonical CBOR COSE EC2 P-256 public key map: {1:2, 3:-7, -1:1, -2:x, -3:y}.
    let mut cose = Vec::with_capacity(77);
    cose.extend_from_slice(&[0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20]);
    cose.extend_from_slice(pt.x().unwrap());
    cose.extend_from_slice(&[0x22, 0x58, 0x20]);
    cose.extend_from_slice(pt.y().unwrap());
    let id_b64 = URL_SAFE_NO_PAD.encode(cred_id);
    let db = Connection::open(db_path(data_dir)).unwrap();
    let now_ms = noevia_server::identity::now_ms();
    db.execute(
        "INSERT INTO passkeys(id,user_id,name,public_key,webauthn_user_id,counter,device_type,backed_up,transports,created_at,rp_id) \
         VALUES(?1,?2,'Synthetic Key',?3,?4,0,'singleDevice',0,'[\"internal\"]',?5,?6)",
        (&id_b64, uid, &cose, format!("wa-{uid}"), now_ms, MAIN_HOST),
    )
    .unwrap();
    (sk, id_b64)
}

async fn perform_passkey_login(
    app: &Arc<App>,
    username: &str,
    sk: &p256::ecdsa::SigningKey,
    cred_id_b64: &str,
    flags_byte: u8,
    counter: u32,
) -> (StatusCode, Option<(String, String)>) {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    use p256::ecdsa::signature::Signer;
    use sha2::{Digest, Sha256};

    let opt_res = send(
        app,
        home_peer(),
        Request::builder()
            .method(Method::POST)
            .uri("/api/auth/login/passkey/options")
            .header(header::HOST, MAIN_HOST)
            .header(header::ORIGIN, MAIN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::json!({ "username": username }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(opt_res.status(), StatusCode::OK);
    let opt_bytes = opt_res.into_body().collect().await.unwrap().to_bytes();
    let opt_json: serde_json::Value = serde_json::from_slice(&opt_bytes).unwrap();
    let challenge = opt_json["options"]["challenge"].as_str().unwrap();
    let challenge_token = opt_json["challengeToken"].as_str().unwrap();

    let mut auth_data = Sha256::digest(MAIN_HOST.as_bytes()).to_vec();
    auth_data.push(flags_byte);
    auth_data.extend_from_slice(&counter.to_be_bytes());
    let cdj_raw = format!(
        r#"{{"type":"webauthn.get","challenge":"{challenge}","origin":"{MAIN_ORIGIN}"}}"#
    );
    let cdj_b64 = URL_SAFE_NO_PAD.encode(cdj_raw.as_bytes());
    let mut signed_msg = auth_data.clone();
    signed_msg.extend_from_slice(&Sha256::digest(cdj_raw.as_bytes()));
    let sig: p256::ecdsa::Signature = sk.sign(&signed_msg);

    let verify_body = serde_json::json!({
        "challengeToken": challenge_token,
        "response": {
            "id": cred_id_b64,
            "rawId": cred_id_b64,
            "type": "public-key",
            "response": {
                "clientDataJSON": cdj_b64,
                "authenticatorData": URL_SAFE_NO_PAD.encode(&auth_data),
                "signature": URL_SAFE_NO_PAD.encode(sig.to_der().as_bytes()),
            }
        }
    });
    let ver_res = send(
        app,
        home_peer(),
        Request::builder()
            .method(Method::POST)
            .uri(fork_door::PASSKEY_VERIFY_PATH)
            .header(header::HOST, MAIN_HOST)
            .header(header::ORIGIN, MAIN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(verify_body.to_string()))
            .unwrap(),
    )
    .await;
    let status = ver_res.status();
    if status != StatusCode::OK {
        return (status, None);
    }
    let sess = extract_cookie(&ver_res, "__Host-noevia_session")
        .or_else(|| extract_cookie(&ver_res, "cowork_session"))
        .expect("session cookie");
    let csrf = extract_cookie(&ver_res, "__Host-noevia_csrf")
        .or_else(|| extract_cookie(&ver_res, "cowork_csrf"))
        .expect("csrf cookie");
    (status, Some((sess, csrf)))
}

fn pkce_pair(seed: u8) -> (String, String) {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    let verifier = URL_SAFE_NO_PAD.encode([seed; 32]);
    let challenge = URL_SAFE_NO_PAD.encode(fork_door::sha256_bytes(&verifier));
    (verifier, challenge)
}

fn extract_hidden_input(html: &str, name: &str) -> Option<String> {
    let needle = format!("name=\"{name}\" value=\"");
    let rest = html.split_once(&needle)?.1;
    Some(rest.split_once('"')?.0.to_owned())
}

async fn post_desktop_ticket_form(
    app: &Arc<App>,
    sess: &str,
    csrf: &str,
    challenge: &str,
    method: &str,
    port: u16,
    state: &str,
) -> axum::response::Response {
    let body = format!(
        "code_challenge={challenge}&code_challenge_method={method}&port={port}&state={state}&csrf_token={csrf}"
    );
    send(
        app,
        home_peer(),
        Request::builder()
            .method(Method::POST)
            .uri(fork_door::DESKTOP_TICKET_PATH)
            .header(header::HOST, MAIN_HOST)
            .header(header::ORIGIN, MAIN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}"))
            .body(Body::from(body))
            .unwrap(),
    )
    .await
}

async fn post_desktop_exchange(
    app: &Arc<App>,
    peer: SocketAddr,
    ticket: &str,
    verifier: &str,
) -> axum::response::Response {
    send(
        app,
        peer,
        Request::builder()
            .method(Method::POST)
            .uri(fork_door::DESKTOP_EXCHANGE_PATH)
            .header(header::HOST, DOOR_HOST)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json")
            .body(Body::from(
                serde_json::json!({ "ticket": ticket, "code_verifier": verifier }).to_string(),
            ))
            .unwrap(),
    )
    .await
}

#[tokio::test]
async fn desktop_exchange_dx1_pkce_s256_and_wrong_verifier() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    let f = fixture(true, None, &[]);
    let (sk, cred_id) = seed_passkey_and_build_cose(&f._dir.path().join("data"), OWNER_ID, &[1u8; 16]);
    let (st, pair) = perform_passkey_login(&f.app, "owner", &sk, &cred_id, 0x05, 1).await;
    assert_eq!(st, StatusCode::OK);
    let (sess, csrf) = pair.unwrap();
    let (verifier, challenge) = pkce_pair(41);
    let state_b64 = URL_SAFE_NO_PAD.encode([55u8; 32]);

    // 1. Reject `plain` challenge method at mint step.
    let plain_res = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge, "plain", 45123, &state_b64).await;
    assert_eq!(plain_res.status(), StatusCode::BAD_REQUEST, "DX1: plain must be rejected");

    // 2. Valid S256 mint returns HTML form with ticket.
    let ok_mint = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge, "S256", 45123, &state_b64).await;
    assert_eq!(ok_mint.status(), StatusCode::OK);
    let html = String::from_utf8(ok_mint.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    let ticket = extract_hidden_input(&html, "ticket").expect("hidden ticket input");
    assert_eq!(extract_hidden_input(&html, "state").as_deref(), Some(state_b64.as_str()));

    // 3. Wrong code_verifier returns bare 404 (no Set-Cookie) AND burns the ticket.
    let (wrong_verifier, _) = pkce_pair(99);
    let bad_ex = post_desktop_exchange(&f.app, home_peer(), &ticket, &wrong_verifier).await;
    assert_eq!(bad_ex.status(), StatusCode::NOT_FOUND);
    assert!(bad_ex.headers().get(header::SET_COOKIE).is_none());
    let retry_right = post_desktop_exchange(&f.app, home_peer(), &ticket, &verifier).await;
    assert_eq!(retry_right.status(), StatusCode::NOT_FOUND, "burned ticket must not work after wrong verifier");

    // 4. Fresh mint + matching code_verifier succeeds with 200 and __Host-fork_door cookie.
    let mint2 = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge, "S256", 45123, &state_b64).await;
    assert_eq!(mint2.status(), StatusCode::OK);
    let html2 = String::from_utf8(mint2.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    let ticket2 = extract_hidden_input(&html2, "ticket").unwrap();
    let good_ex = post_desktop_exchange(&f.app, home_peer(), &ticket2, &verifier).await;
    assert_eq!(good_ex.status(), StatusCode::OK);
    assert!(extract_cookie(&good_ex, fork_door::DOOR_COOKIE).is_some());
}

#[tokio::test]
async fn desktop_exchange_dx2_single_use_concurrent_supersede_and_purpose() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    let f = fixture(true, None, &[]);
    let (sk, cred_id) = seed_passkey_and_build_cose(&f._dir.path().join("data"), OWNER_ID, &[2u8; 16]);
    let (st, pair) = perform_passkey_login(&f.app, "owner", &sk, &cred_id, 0x05, 1).await;
    assert_eq!(st, StatusCode::OK);
    let (sess, csrf) = pair.unwrap();
    let (verifier, challenge) = pkce_pair(42);
    let state_b64 = URL_SAFE_NO_PAD.encode([66u8; 32]);

    // 1. Replay: used once succeeds, second attempt returns bare 404.
    let m1 = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge, "S256", 45124, &state_b64).await;
    let html1 = String::from_utf8(m1.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    let t1 = extract_hidden_input(&html1, "ticket").unwrap();
    let r1 = post_desktop_exchange(&f.app, home_peer(), &t1, &verifier).await;
    assert_eq!(r1.status(), StatusCode::OK);
    let r1_replay = post_desktop_exchange(&f.app, home_peer(), &t1, &verifier).await;
    assert_eq!(r1_replay.status(), StatusCode::NOT_FOUND);
    assert!(r1_replay.headers().get(header::SET_COOKIE).is_none());

    // 2. Concurrent double exchange: exactly ONE wins, the other gets bare 404.
    let m2 = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge, "S256", 45125, &state_b64).await;
    let html2 = String::from_utf8(m2.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    let t2 = extract_hidden_input(&html2, "ticket").unwrap();
    let (ca, cb) = tokio::join!(
        post_desktop_exchange(&f.app, home_peer(), &t2, &verifier),
        post_desktop_exchange(&f.app, home_peer(), &t2, &verifier),
    );
    let statuses = [ca.status(), cb.status()];
    assert_eq!(statuses.iter().filter(|s| **s == StatusCode::OK).count(), 1, "exactly 1 winner: {statuses:?}");
    assert_eq!(statuses.iter().filter(|s| **s == StatusCode::NOT_FOUND).count(), 1);

    // 3. Two at once: starting a new desktop sign-in invalidates the prior pending ticket.
    let ma = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge, "S256", 45126, &state_b64).await;
    let ta = extract_hidden_input(&String::from_utf8(ma.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap(), "ticket").unwrap();
    let (verifier_b, challenge_b) = pkce_pair(43);
    let mb = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge_b, "S256", 45127, &state_b64).await;
    let tb = extract_hidden_input(&String::from_utf8(mb.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap(), "ticket").unwrap();
    let ra = post_desktop_exchange(&f.app, home_peer(), &ta, &verifier).await;
    assert_eq!(ra.status(), StatusCode::NOT_FOUND, "prior pending ticket must be invalidated");
    let rb = post_desktop_exchange(&f.app, home_peer(), &tb, &verifier_b).await;
    assert_eq!(rb.status(), StatusCode::OK, "newer pending ticket must succeed");

    // 4. Domain separation: browser ticket rejected at desktop exchange, desktop ticket rejected at browser exchange.
    let (nonce_cookie, nonce_hash) = start_handover(&f.app, "none").await;
    let browser_tk = mint_ticket(&f.app, &sess, &csrf, &nonce_hash).await;
    let cross1 = post_desktop_exchange(&f.app, home_peer(), &browser_tk, &verifier).await;
    assert_eq!(cross1.status(), StatusCode::NOT_FOUND);
    let mc = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge, "S256", 45128, &state_b64).await;
    let tc = extract_hidden_input(&String::from_utf8(mc.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap(), "ticket").unwrap();
    let cross2 = exchange_ticket(&f.app, &tc, Some(&nonce_cookie), Some(MAIN_ORIGIN)).await;
    assert_eq!(cross2.status(), StatusCode::NOT_FOUND);

    // 5. Desktop ticket route on door host is blocked with bare 404.
    let wrong_host = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::POST)
            .uri(fork_door::DESKTOP_TICKET_PATH)
            .header(header::HOST, DOOR_HOST)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(wrong_host.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn desktop_exchange_dx3_no_leak_404_oracle_and_lockout() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    let f = fixture(true, None, &[]);
    let (sk, cred_id) = seed_passkey_and_build_cose(&f._dir.path().join("data"), OWNER_ID, &[3u8; 16]);
    let (st, pair) = perform_passkey_login(&f.app, "owner", &sk, &cred_id, 0x05, 1).await;
    assert_eq!(st, StatusCode::OK);
    let (sess, csrf) = pair.unwrap();
    let (verifier, challenge) = pkce_pair(44);
    let state_b64 = URL_SAFE_NO_PAD.encode([77u8; 32]);

    // 1. Handoff page headers: Referrer-Policy: no-referrer, Cache-Control: no-store, strict CSP, no Location.
    let mint = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge, "S256", 45200, &state_b64).await;
    assert_eq!(mint.status(), StatusCode::OK);
    assert!(mint.headers().get(header::LOCATION).is_none());
    assert_eq!(mint.headers().get(header::REFERRER_POLICY).unwrap(), "no-referrer");
    assert_eq!(mint.headers().get(header::CACHE_CONTROL).unwrap(), "no-store");
    assert_eq!(mint.headers().get(header::X_FRAME_OPTIONS).unwrap(), "DENY");
    assert_eq!(mint.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(), "nosniff");
    let csp = mint.headers().get(header::CONTENT_SECURITY_POLICY).unwrap().to_str().unwrap();
    assert!(csp.contains("form-action http://127.0.0.1:45200"));
    assert!(!csp.contains("'unsafe-inline'"));
    let html = String::from_utf8(mint.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    let ticket = extract_hidden_input(&html, "ticket").unwrap();
    assert!(html.contains("action=\"http://127.0.0.1:45200/callback\""));
    assert!(!html.contains(&format!("/callback?")));

    // 2. Main page `/` CSP is NOT weakened (still form-action 'self' https://fork.example.test).
    let main_html = send(
        &f.app,
        home_peer(),
        Request::builder().method(Method::GET).uri("/").header(header::HOST, MAIN_HOST).body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(
        main_html.headers().get(header::CONTENT_SECURITY_POLICY).unwrap(),
        &reply::csp_with_form_action(DOOR_ORIGIN)
    );

    // 3. Reference bare 404 from unknown path on door host.
    let ref_404 = send(
        &f.app,
        home_peer(),
        Request::builder().method(Method::GET).uri("/no-such-path").header(header::HOST, DOOR_HOST).body(Body::empty()).unwrap(),
    )
    .await;
    let ref_status = ref_404.status();
    let ref_ct = ref_404.headers().get(header::CONTENT_TYPE).cloned();
    let ref_body = ref_404.into_body().collect().await.unwrap().to_bytes();

    // 4. Every invalid exchange shape returns byte-for-byte identical bare 404 (no oracle, no Set-Cookie).
    let bad_reqs = vec![
        Request::builder().method(Method::GET).uri(fork_door::DESKTOP_EXCHANGE_PATH).header(header::HOST, DOOR_HOST).body(Body::empty()).unwrap(),
        Request::builder().method(Method::POST).uri(format!("{}?ticket={ticket}", fork_door::DESKTOP_EXCHANGE_PATH)).header(header::HOST, DOOR_HOST).header(header::CONTENT_TYPE, "application/json").body(Body::from(serde_json::json!({"ticket": ticket, "code_verifier": verifier}).to_string())).unwrap(),
        // Reject browser-initiated call carrying Origin or Sec-Fetch-Site.
        Request::builder().method(Method::POST).uri(fork_door::DESKTOP_EXCHANGE_PATH).header(header::HOST, DOOR_HOST).header(header::ORIGIN, MAIN_ORIGIN).header(header::CONTENT_TYPE, "application/json").body(Body::from(serde_json::json!({"ticket": ticket, "code_verifier": verifier}).to_string())).unwrap(),
        Request::builder().method(Method::POST).uri(fork_door::DESKTOP_EXCHANGE_PATH).header(header::HOST, DOOR_HOST).header("sec-fetch-site", "cross-site").header(header::CONTENT_TYPE, "application/json").body(Body::from(serde_json::json!({"ticket": ticket, "code_verifier": verifier}).to_string())).unwrap(),
        // Wrong Content-Type, unknown JSON field, oversized body (>1024 bytes).
        Request::builder().method(Method::POST).uri(fork_door::DESKTOP_EXCHANGE_PATH).header(header::HOST, DOOR_HOST).header(header::CONTENT_TYPE, "text/plain").body(Body::from("x")).unwrap(),
        Request::builder().method(Method::POST).uri(fork_door::DESKTOP_EXCHANGE_PATH).header(header::HOST, DOOR_HOST).header(header::CONTENT_TYPE, "application/json").body(Body::from(serde_json::json!({"ticket": ticket, "code_verifier": verifier, "extra": 1}).to_string())).unwrap(),
        Request::builder().method(Method::POST).uri(fork_door::DESKTOP_EXCHANGE_PATH).header(header::HOST, DOOR_HOST).header(header::CONTENT_TYPE, "application/json").body(Body::from("x".repeat(1200))).unwrap(),
    ];
    for (i, req) in bad_reqs.into_iter().enumerate() {
        // Use distinct loopback peer per shape check so lockout doesn't mask shape validation.
        let peer: SocketAddr = format!("127.0.0.{}:50000", 10 + i).parse().unwrap();
        let res = send(&f.app, peer, req).await;
        assert_eq!(res.status(), ref_status, "case {i}");
        assert_eq!(res.headers().get(header::CONTENT_TYPE), ref_ct.as_ref(), "case {i}");
        assert!(res.headers().get(header::SET_COOKIE).is_none(), "case {i}");
        let body = res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body, ref_body, "case {i} body must match neutral 404");
        assert!(!String::from_utf8_lossy(&body).contains(&ticket));
        assert!(!String::from_utf8_lossy(&body).contains(&verifier));
    }

    // 5. Lockout on repeated bad attempts: 3 failures from attacker IP lock out the 4th attempt (even with valid ticket),
    //    while the owner on a separate IP still succeeds immediately!
    let attacker_peer: SocketAddr = "127.0.0.50:50000".parse().unwrap();
    let owner_peer: SocketAddr = "127.0.0.51:50000".parse().unwrap();
    let bogus_ticket = URL_SAFE_NO_PAD.encode([1u8; 32]);
    for _ in 0..3 {
        let r = post_desktop_exchange(&f.app, attacker_peer, &bogus_ticket, &verifier).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
    }
    let locked_out = post_desktop_exchange(&f.app, attacker_peer, &ticket, &verifier).await;
    assert_eq!(locked_out.status(), StatusCode::NOT_FOUND, "DX3: attacker IP must be locked out after 3 failures");
    let owner_ok = post_desktop_exchange(&f.app, owner_peer, &ticket, &verifier).await;
    assert_eq!(owner_ok.status(), StatusCode::OK, "owner on distinct IP must still succeed");
}

#[tokio::test]
async fn desktop_exchange_dx4_owner_passkey_only_no_password_fallback() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    let f = fixture(true, None, &[]);
    let (_verifier, challenge) = pkce_pair(45);
    let state_b64 = URL_SAFE_NO_PAD.encode([88u8; 32]);

    // 1. Unauthenticated stranger flooding /api/continue/desktop/ticket gets bare 404 (no 415/429 oracle).
    for _ in 0..25 {
        let r = send(
            &f.app,
            home_peer(),
            Request::builder()
                .method(Method::POST)
                .uri(fork_door::DESKTOP_TICKET_PATH)
                .header(header::HOST, MAIN_HOST)
                .header(header::ORIGIN, MAIN_ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header(header::CONTENT_TYPE, "text/plain")
                .body(Body::from("junk"))
                .unwrap(),
        )
        .await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        assert!(r.headers().get(header::SET_COOKIE).is_none());
    }

    // 2. Owner's seeded non-passkey session (e.g. password login) is REFUSED with bare 404.
    let pw_sess = post_desktop_ticket_form(&f.app, "owner-sess", "owner-csrf", &challenge, "S256", 45300, &state_b64).await;
    assert_eq!(pw_sess.status(), StatusCode::NOT_FOUND, "DX4: non-passkey session must not mint desktop ticket");

    // 3. Passkey ceremony with UV=0 (0x01 instead of 0x05) fails 401.
    let (owner_sk, owner_cred) = seed_passkey_and_build_cose(&f._dir.path().join("data"), OWNER_ID, &[4u8; 16]);
    let (uv0_status, uv0_pair) = perform_passkey_login(&f.app, "owner", &owner_sk, &owner_cred, 0x01, 1).await;
    assert_eq!(uv0_status, StatusCode::UNAUTHORIZED, "DX4: UV=0 passkey must be rejected");
    assert!(uv0_pair.is_none());

    // 4. Another admin (OTHER_ADMIN_ID) EVEN AFTER a full P-256 passkey sign-in gets bare 404.
    let (admin2_sk, admin2_cred) = seed_passkey_and_build_cose(&f._dir.path().join("data"), OTHER_ADMIN_ID, &[5u8; 16]);
    let (a2_st, a2_pair) = perform_passkey_login(&f.app, "admin2", &admin2_sk, &admin2_cred, 0x05, 1).await;
    assert_eq!(a2_st, StatusCode::OK);
    let (a2_sess, a2_csrf) = a2_pair.unwrap();
    let a2_res = post_desktop_ticket_form(&f.app, &a2_sess, &a2_csrf, &challenge, "S256", 45301, &state_b64).await;
    assert_eq!(a2_res.status(), StatusCode::NOT_FOUND, "DX4: other admin passkey must be rejected");

    // 5. Member gets bare 404.
    let m_res = post_desktop_ticket_form(&f.app, "member-sess", "member-csrf", &challenge, "S256", 45302, &state_b64).await;
    assert_eq!(m_res.status(), StatusCode::NOT_FOUND);

    // 6. Owner AFTER full P-256 passkey sign-in (UP+UV=0x05) succeeds immediately (not locked out by stranger flood).
    let (ok_st, ok_pair) = perform_passkey_login(&f.app, "owner", &owner_sk, &owner_cred, 0x05, 2).await;
    assert_eq!(ok_st, StatusCode::OK);
    let (o_sess, o_csrf) = ok_pair.unwrap();
    let ok_mint = post_desktop_ticket_form(&f.app, &o_sess, &o_csrf, &challenge, "S256", 45303, &state_b64).await;
    assert_eq!(ok_mint.status(), StatusCode::OK);

    // 7. When door is OFF, desktop routes do not activate.
    let f_off = fixture(false, None, &[]);
    assert!(!fork_door::is_main_host_door_route(
        &f_off.app,
        &Request::builder().method(Method::POST).uri(fork_door::DESKTOP_TICKET_PATH).header(header::HOST, MAIN_HOST).body(Body::empty()).unwrap()
    ));
}

#[tokio::test]
async fn desktop_exchange_dx5_door_cookie_only_and_same_session() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    let bin = tempfile::tempdir().unwrap();
    install_fake_ssh(
        bin.path(),
        r#"
import sys
while True:
    raw = b""
    while b"\r\n\r\n" not in raw:
        chunk = sys.stdin.buffer.read1(4096)
        if not chunk:
            sys.exit(0)
        raw += chunk
    body = b"desktop-door-ok"
    sys.stdout.buffer.write(
        f"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {len(body)}\r\n\r\n".encode() + body
    )
    sys.stdout.buffer.flush()
"#,
    );
    let f = fixture(true, Some(bin.path()), &[]);
    let (sk, cred_id) = seed_passkey_and_build_cose(&f._dir.path().join("data"), OWNER_ID, &[6u8; 16]);
    let (st, pair) = perform_passkey_login(&f.app, "owner", &sk, &cred_id, 0x05, 1).await;
    assert_eq!(st, StatusCode::OK);
    let (sess, csrf) = pair.unwrap();
    let (verifier, challenge) = pkce_pair(46);
    let state_b64 = URL_SAFE_NO_PAD.encode([91u8; 32]);

    let mint = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge, "S256", 45400, &state_b64).await;
    assert_eq!(mint.status(), StatusCode::OK);
    let html = String::from_utf8(mint.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    let ticket = extract_hidden_input(&html, "ticket").unwrap();

    let ex = post_desktop_exchange(&f.app, home_peer(), &ticket, &verifier).await;
    assert_eq!(ex.status(), StatusCode::OK);
    assert_eq!(ex.headers().get(header::CACHE_CONTROL).unwrap(), "no-store");
    assert_eq!(ex.headers().get(header::REFERRER_POLICY).unwrap(), "no-referrer");
    assert_eq!(ex.headers().get(header::CONTENT_TYPE).unwrap(), "application/json; charset=utf-8");

    // Exactly ONE Set-Cookie header: __Host-fork_door with exact attributes, never cowork_session / __Host-noevia_session.
    let set_cookies: Vec<&str> = ex
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .collect();
    assert_eq!(set_cookies.len(), 1, "DX5: must emit exactly one Set-Cookie: {set_cookies:?}");
    let sc = set_cookies[0];
    assert!(sc.starts_with(&format!("{}=", fork_door::DOOR_COOKIE)));
    assert!(sc.contains("Path=/;"));
    assert!(sc.contains("HttpOnly"));
    assert!(sc.contains("Secure"));
    assert!(sc.contains("SameSite=Strict"));
    assert!(!sc.to_ascii_lowercase().contains("domain="));
    assert!(!sc.contains("cowork_session"));
    assert!(!sc.contains("noevia_session"));

    let door_cookie = extract_cookie(&ex, fork_door::DOOR_COOKIE).unwrap();
    let ex_body = String::from_utf8(ex.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert_eq!(ex_body, r#"{"ok":true}"#);
    assert!(!ex_body.contains(&door_cookie));
    assert!(!ex_body.contains(&ticket));
    assert!(!ex_body.contains(&verifier));

    // Verify the session stored in state.sessions is the exact DoorSession tied to the passkey main session.
    let door_hash = fork_door::sha256_bytes(&door_cookie);
    let stored = f.app.fork_door.as_ref().unwrap().sessions.lock().unwrap().get(&door_hash).cloned().expect("DoorSession stored");
    assert_eq!(stored.main_session_id_hash, digest(&sess));
    assert_eq!(stored.account_id, OWNER_ID);

    // Cookie works for normal same-origin door traffic.
    let ok = send(
        &f.app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri("/")
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .header(header::COOKIE, format!("{}={door_cookie}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(ok.status(), StatusCode::OK);
    let ok_body = ok.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&ok_body[..], b"desktop-door-ok");
}

#[tokio::test]
async fn desktop_exchange_dx6_signout_cuts_desktop_ws_and_http_measured() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let bin = tempfile::tempdir().unwrap();
    install_fake_ssh(
        bin.path(),
        r#"
import base64, hashlib, sys, time
raw = b""
while b"\r\n\r\n" not in raw:
    chunk = sys.stdin.buffer.read1(4096)
    if not chunk:
        sys.exit(0)
    raw += chunk
head = raw.decode("latin1")
line = head.split("\r\n", 1)[0]
if line.startswith("GET /ws "):
    key = ""
    for hl in head.split("\r\n")[1:]:
        if hl.lower().startswith("sec-websocket-key:"):
            key = hl.split(":", 1)[1].strip()
    acc = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
    sys.stdout.buffer.write(
        f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {acc}\r\n\r\n".encode()
    )
    sys.stdout.buffer.flush()
    # Read one masked client text frame and echo an unmasked server text frame, then hold open until killed.
    hdr = sys.stdin.buffer.read(2)
    if len(hdr) == 2:
        ln = hdr[1] & 0x7f
        mask = sys.stdin.buffer.read(4)
        payload = bytes(b ^ mask[i % 4] for i, b in enumerate(sys.stdin.buffer.read(ln)))
        sys.stdout.buffer.write(bytes([0x81, len(payload)]) + payload)
        sys.stdout.buffer.flush()
    time.sleep(30)
elif line.startswith("GET /events "):
    sys.stdout.buffer.write(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
    sys.stdout.buffer.flush()
    for i in range(400):
        msg = f"data: tick-{i}\n\n".encode()
        sys.stdout.buffer.write(f"{len(msg):x}\r\n".encode() + msg + b"\r\n")
        sys.stdout.buffer.flush()
        time.sleep(0.05)
else:
    sys.stdout.buffer.write(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\nok")
    sys.stdout.buffer.flush()
"#,
    );
    let f = fixture(true, Some(bin.path()), &[]);
    let (sk, cred_id) = seed_passkey_and_build_cose(&f._dir.path().join("data"), OWNER_ID, &[7u8; 16]);

    // Real TCP server so we hold an actual live WebSocket connection from the desktop window.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app_srv = Arc::clone(&f.app);
    let srv = tokio::spawn(async move {
        axum::serve(
            listener,
            noevia_server::router(app_srv).into_make_service_with_connect_info::<serve::Conn>(),
        )
        .await
        .unwrap();
    });

    for trial in 1..=3u32 {
        let (st, pair) = perform_passkey_login(&f.app, "owner", &sk, &cred_id, 0x05, trial).await;
        assert_eq!(st, StatusCode::OK);
        let (sess, csrf) = pair.unwrap();
        let (verifier, challenge) = pkce_pair(50 + trial as u8);
        let state_b64 = URL_SAFE_NO_PAD.encode([100 + trial as u8; 32]);

        let mint = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge, "S256", 45500 + trial as u16, &state_b64).await;
        assert_eq!(mint.status(), StatusCode::OK);
        let html = String::from_utf8(mint.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
        let ticket = extract_hidden_input(&html, "ticket").unwrap();

        let ex = post_desktop_exchange(&f.app, home_peer(), &ticket, &verifier).await;
        assert_eq!(ex.status(), StatusCode::OK);
        let door_cookie = extract_cookie(&ex, fork_door::DOOR_COOKIE).unwrap();

        // Confirm it is the EXACT same DoorSession object tracked by state.sessions.
        let door_hash = fork_door::sha256_bytes(&door_cookie);
        let session_obj = f
            .app
            .fork_door
            .as_ref()
            .unwrap()
            .sessions
            .lock()
            .unwrap()
            .get(&door_hash)
            .cloned()
            .expect("desktop DoorSession in state.sessions");
        assert_eq!(session_obj.main_session_id_hash, digest(&sess));

        // 1. Open live desktop WebSocket on /ws and verify frame echo.
        let mut ws_tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
        let ws_req = format!(
            "GET /ws HTTP/1.1\r\nHost: {DOOR_HOST}\r\nOrigin: {DOOR_ORIGIN}\r\n\
             Upgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Cookie: {}={door_cookie}\r\n\r\n",
            fork_door::DOOR_COOKIE
        );
        ws_tcp.write_all(ws_req.as_bytes()).await.unwrap();
        let mut hdr_buf = vec![0u8; 512];
        let hn = ws_tcp.read(&mut hdr_buf).await.unwrap();
        assert!(String::from_utf8_lossy(&hdr_buf[..hn]).starts_with("HTTP/1.1 101"));
        // Send masked text frame `{"ping":1}` and confirm echo.
        let msg = b"{\"ping\":1}";
        let mask = [1u8, 2, 3, 4];
        let mut frame = vec![0x81, 0x80 | (msg.len() as u8)];
        frame.extend_from_slice(&mask);
        for (i, b) in msg.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        ws_tcp.write_all(&frame).await.unwrap();
        let mut echo_buf = vec![0u8; 64];
        let en = tokio::time::timeout(Duration::from_secs(2), ws_tcp.read(&mut echo_buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&echo_buf[2..en], msg, "WS echo mismatch");

        // 2. Open live desktop HTTP SSE stream on /events and confirm first frame arrives.
        let sse_res = send(
            &f.app,
            home_peer(),
            Request::builder()
                .method(Method::GET)
                .uri("/events")
                .header(header::HOST, DOOR_HOST)
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, format!("{}={door_cookie}", fork_door::DOOR_COOKIE))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(sse_res.status(), StatusCode::OK);
        let mut sse_body = sse_res.into_body();
        assert!(sse_body.frame().await.is_some(), "expected first SSE frame");

        // 3. Trigger real Noevia sign-out (`POST /api/auth/logout`) and measure cut times!
        let t0 = Instant::now();
        let logout_res = send(
            &f.app,
            home_peer(),
            Request::builder()
                .method(Method::POST)
                .uri(fork_door::SIGN_OUT_PATH)
                .header(header::HOST, MAIN_HOST)
                .header(header::ORIGIN, MAIN_ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", &csrf)
                .header(header::COOKIE, format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(logout_res.status(), StatusCode::OK);

        // Wait concurrently for WS TCP EOF and SSE body EOF.
        let ws_wait = async {
            let mut b = [0u8; 64];
            loop {
                match ws_tcp.read(&mut b).await {
                    Ok(0) | Err(_) => return t0.elapsed(),
                    Ok(_) => {}
                }
            }
        };
        let sse_wait = async {
            while sse_body.frame().await.is_some() {}
            t0.elapsed()
        };
        let (ws_elapsed, sse_elapsed) = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(ws_wait, sse_wait)
        })
        .await
        .expect("DX6: sign-out did not cut desktop WS + SSE within 2s");

        // Follow-up HTTP request with the desktop cookie must immediately return bare 404.
        let after_http = send(
            &f.app,
            home_peer(),
            Request::builder()
                .method(Method::GET)
                .uri("/ok")
                .header(header::HOST, DOOR_HOST)
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, format!("{}={door_cookie}", fork_door::DOOR_COOKIE))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let http_elapsed = t0.elapsed();
        assert_eq!(after_http.status(), StatusCode::NOT_FOUND, "DX6: HTTP after sign-out must be 404");

        let ws_ms = ws_elapsed.as_secs_f64() * 1000.0;
        let sse_ms = sse_elapsed.as_secs_f64() * 1000.0;
        let http_ms = http_elapsed.as_secs_f64() * 1000.0;
        eprintln!("DX6_MEASURED trial={trial} ws_cut_ms={ws_ms:.2} sse_cut_ms={sse_ms:.2} http_404_ms={http_ms:.2}");
        assert!(ws_elapsed < Duration::from_secs(1), "DX6: WS cut took {ws_ms:.2} ms (>=1000 ms)");
        assert!(sse_elapsed < Duration::from_secs(1), "DX6: SSE cut took {sse_ms:.2} ms (>=1000 ms)");
        assert!(http_elapsed < Duration::from_secs(1), "DX6: HTTP cut took {http_ms:.2} ms (>=1000 ms)");
        assert!(session_obj.revoked.load(std::sync::atomic::Ordering::Acquire));
        assert!(session_obj.live.is_closed());
        assert!(f.app.fork_door.as_ref().unwrap().sessions.lock().unwrap().is_empty());

        // Signed-out passkey session can no longer mint a desktop ticket either.
        let post_logout_mint = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge, "S256", 45510, &state_b64).await;
        assert_eq!(post_logout_mint.status(), StatusCode::NOT_FOUND);
    }

    srv.abort();
}

/// A live WebSocket and a live event stream held open through one door cookie.
async fn open_door_streams(app: &Arc<App>, addr: SocketAddr, door: &str) -> (tokio::net::TcpStream, Body) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut ws = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "GET /ws HTTP/1.1\r\nHost: {DOOR_HOST}\r\nOrigin: {DOOR_ORIGIN}\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Cookie: {}={door}\r\n\r\n",
        fork_door::DOOR_COOKIE
    );
    ws.write_all(req.as_bytes()).await.unwrap();
    let mut head = vec![0u8; 512];
    let n = ws.read(&mut head).await.unwrap();
    assert!(String::from_utf8_lossy(&head[..n]).starts_with("HTTP/1.1 101"));
    let res = get_door(app, "/events", door).await;
    assert_eq!(res.status(), StatusCode::OK);
    let mut body = res.into_body();
    assert!(body.frame().await.is_some());
    (ws, body)
}

async fn get_door(app: &Arc<App>, path: &str, door: &str) -> axum::response::Response {
    send(
        app,
        home_peer(),
        Request::builder()
            .method(Method::GET)
            .uri(path)
            .header(header::HOST, DOOR_HOST)
            .header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, format!("{}={door}", fork_door::DOOR_COOKIE))
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

/// Both streams must end well before the periodic re-check (15 s).
async fn assert_streams_end(mut ws: tokio::net::TcpStream, mut body: Body, what: &str) {
    use tokio::io::AsyncReadExt;
    let ws_end = async {
        let mut b = [0u8; 64];
        while !matches!(ws.read(&mut b).await, Ok(0) | Err(_)) {}
    };
    let body_end = async { while body.frame().await.is_some() {} };
    let ended = tokio::time::timeout(Duration::from_secs(1), async { tokio::join!(ws_end, body_end) }).await;
    assert!(ended.is_ok(), "{what}: streams still open after 1 s");
}

async fn end_by_hand(app: &Arc<App>, path: &str) {
    let res = send(
        app,
        home_peer(),
        Request::builder()
            .method(Method::DELETE)
            .uri(path)
            .header(header::HOST, MAIN_HOST)
            .header(header::ORIGIN, MAIN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header("x-csrf-token", "owner-csrf")
            .header(header::COOKIE, HOST_LOCKED_OWNER)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK, "{path}");
}

/// Ending a lost device from another one (Settings > sessions) cuts its browser and desktop door
/// sessions at once, one by one or all others together.
#[tokio::test]
async fn ending_a_device_by_hand_cuts_its_browser_and_desktop_door_sessions() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;

    let bin = tempfile::tempdir().unwrap();
    install_fake_ssh(
        bin.path(),
        r#"
import base64, hashlib, sys, time
raw = b""
while b"\r\n\r\n" not in raw:
    chunk = sys.stdin.buffer.read1(4096)
    if not chunk:
        sys.exit(0)
    raw += chunk
head = raw.decode("latin1")
line = head.split("\r\n", 1)[0]
if line.startswith("GET /ws "):
    key = [h.split(":", 1)[1].strip() for h in head.split("\r\n") if h.lower().startswith("sec-websocket-key:")][0]
    acc = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
    sys.stdout.buffer.write(f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {acc}\r\n\r\n".encode())
    sys.stdout.buffer.flush()
    time.sleep(30)
elif line.startswith("GET /events "):
    sys.stdout.buffer.write(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
    for i in range(400):
        sys.stdout.buffer.write(b"6\r\ntick\n\n\r\n")
        sys.stdout.buffer.flush()
        time.sleep(0.05)
else:
    sys.stdout.buffer.write(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\nok")
    sys.stdout.buffer.flush()
"#,
    );
    let f = fixture(true, Some(bin.path()), &[]);
    let data = f._dir.path().join("data");
    let (sk, cred_id) = seed_passkey_and_build_cose(&data, OWNER_ID, &[9u8; 16]);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app_srv = Arc::clone(&f.app);
    let srv = tokio::spawn(async move {
        let service = noevia_server::router(app_srv).into_make_service_with_connect_info::<serve::Conn>();
        axum::serve(listener, service).await.unwrap();
    });
    // The device that stays: the owner's first sign-in, with its own door session.
    let kept = mint_and_exchange(&f.app, "owner-sess", "owner-csrf").await;

    for (round, all_others) in [(1u8, false), (2u8, true)] {
        // The lost device: one browser sign-in and one passkey sign-in behind the desktop app.
        let (lost, lost_csrf) = (format!("lost-sess-{round}"), format!("lost-csrf-{round}"));
        let now_ms = noevia_server::identity::now_ms();
        Connection::open(db_path(&data))
            .unwrap()
            .execute(
                "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip) \
                 VALUES(?1,?2,?3,?4,?4,?5,'test-ua','127.0.0.1')",
                (digest(&lost), OWNER_ID, digest(&lost_csrf), now_ms, now_ms + 3_600_000),
            )
            .unwrap();
        let browser = mint_and_exchange(&f.app, &lost, &lost_csrf).await;

        let (st, pair) = perform_passkey_login(&f.app, "owner", &sk, &cred_id, 0x05, u32::from(round)).await;
        assert_eq!(st, StatusCode::OK);
        let (sess, csrf) = pair.unwrap();
        let (verifier, challenge) = pkce_pair(70 + round);
        let state_b64 = URL_SAFE_NO_PAD.encode([120 + round; 32]);
        let mint = post_desktop_ticket_form(&f.app, &sess, &csrf, &challenge, "S256", 45600, &state_b64).await;
        assert_eq!(mint.status(), StatusCode::OK);
        let html = mint.into_body().collect().await.unwrap().to_bytes();
        let ticket = extract_hidden_input(&String::from_utf8_lossy(&html), "ticket").unwrap();
        let ex = post_desktop_exchange(&f.app, home_peer(), &ticket, &verifier).await;
        assert_eq!(ex.status(), StatusCode::OK);
        let desktop = extract_cookie(&ex, fork_door::DOOR_COOKIE).unwrap();

        let (ws_b, sse_b) = open_door_streams(&f.app, addr, &browser).await;
        let (ws_d, sse_d) = open_door_streams(&f.app, addr, &desktop).await;

        if all_others {
            end_by_hand(&f.app, "/api/auth/sessions/others").await;
            assert_streams_end(ws_b, sse_b, "others, browser").await;
            assert_streams_end(ws_d, sse_d, "others, desktop").await;
        } else {
            end_by_hand(&f.app, &format!("/api/auth/sessions/{}", digest(&lost))).await;
            assert_streams_end(ws_b, sse_b, "one, browser").await;
            // Only that sign-in: the desktop one is untouched until it is ended too.
            assert_eq!(get_door(&f.app, "/ok", &desktop).await.status(), StatusCode::OK);
            end_by_hand(&f.app, &format!("/api/auth/sessions/{}", digest(&sess))).await;
            assert_streams_end(ws_d, sse_d, "one, desktop").await;
        }
        for door in [&browser, &desktop] {
            assert_eq!(get_door(&f.app, "/ok", door).await.status(), StatusCode::NOT_FOUND);
        }
        // Remembered, so a handover already under way cannot bring either back.
        let state = f.app.fork_door.as_ref().unwrap();
        for id in [digest(&lost), digest(&sess)] {
            assert!(state.revoked_mains.lock().unwrap().contains_key(&id));
        }
        assert_eq!(get_door(&f.app, "/ok", &kept).await.status(), StatusCode::OK);
    }
    srv.abort();
}
