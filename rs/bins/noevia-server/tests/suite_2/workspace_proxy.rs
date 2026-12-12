//! `/app/n8n/*` (workspace_proxy.rs): the owner-only same-origin proxy to the n8n workspace,
//! against a recording stand-in upstream. Synthetic accounts, loopback only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response};
use noevia_server::config::Config;
use noevia_server::serve::{serve, Limits};
use server_store::rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::net::{TcpListener, TcpStream};

const A: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const B: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
const ADMIN: &str = "cowork_session=admin-token; cowork_csrf=csrf; n8n-auth=wk";
const MEMBER: &str = "cowork_session=member-token; cowork_csrf=csrf";
const SCHEMA: &str = include_str!("../../../../crates/server-store/tests/fixtures/node-schema.sql");

type Seen = Arc<Mutex<Vec<(String, HashMap<String, String>)>>>;

fn hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn seed(dir: &Path) {
    std::fs::write(dir.join("secrets.key"), [7u8; 32]).unwrap();
    let db = Connection::open(dir.join("cowork.db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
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
}

/// A stand-in n8n: records each request's path and headers, answers by path.
async fn workspace() -> (SocketAddr, Seen) {
    let seen: Seen = Arc::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let s = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let s = Arc::clone(&s);
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |r: Request<Incoming>| {
                    let s = Arc::clone(&s);
                    async move {
                        let path = r.uri().path_and_query().unwrap().as_str().to_string();
                        let headers: HashMap<String, String> = r
                            .headers()
                            .iter()
                            .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
                            .collect();
                        let _ = r.into_body().collect().await;
                        s.lock().unwrap().push((path.clone(), headers));
                        let mut res = Response::builder()
                            .header("x-powered-by", "stand-in")
                            .header("access-control-allow-origin", "*")
                            .header("content-security-policy", "default-src *")
                            .header("x-frame-options", "ALLOWALL");
                        if path.starts_with("/rest/login") {
                            res = res
                                .header(
                                    "set-cookie",
                                    "n8n-auth=tok; Path=/; Domain=example.org; SameSite=Lax; HttpOnly",
                                )
                                .header("set-cookie", "cowork_session=evil; Path=/");
                        }
                        if path.starts_with("/assets/") {
                            res = res.header("content-type", "text/css");
                        }
                        if path.starts_with("/static/") {
                            res = res.header("content-type", "text/javascript");
                        }
                        if path.starts_with("/redir") {
                            res = res.status(302).header("location", "/signin");
                        }
                        if path.starts_with("/leave") {
                            res = res.status(302).header("location", "https://evil.test/x");
                        }
                        Ok::<_, std::convert::Infallible>(
                            res.body(Full::new(Bytes::from_static(b"ok"))).unwrap(),
                        )
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    (addr, seen)
}

async fn front(data: &Path, upstream: Option<SocketAddr>) -> SocketAddr {
    front_with(data, upstream, None).await
}

async fn front_with(
    data: &Path,
    upstream: Option<SocketAddr>,
    hermes: Option<SocketAddr>,
) -> SocketAddr {
    let mut env: HashMap<&str, String> = HashMap::new();
    env.insert("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".into());
    env.insert("UI_PORT", "1".into());
    env.insert("UI_DATA_DIR", data.display().to_string());
    env.insert("NOEVIA_WEB_DIST", data.join("dist").display().to_string());
    env.insert("PUBLIC_ORIGIN", "http://127.0.0.1:18021".into());
    if let Some(up) = upstream {
        env.insert("NOEVIA_WORKSPACE_N8N_UPSTREAM", format!("http://{up}"));
    }
    if let Some(up) = hermes {
        env.insert("NOEVIA_WORKSPACE_HERMES_UPSTREAM", format!("http://{up}"));
    }
    let app = noevia_server::App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve(
        listener,
        app,
        Limits::default(),
        std::future::pending(),
    ));
    addr
}

type Reply = (u16, HashMap<String, Vec<String>>, String);

async fn call(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)]) -> Reply {
    let stream = TcpStream::connect(addr).await.unwrap();
    let (mut send, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .unwrap();
    tokio::spawn(conn);
    let mut b = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "front.test");
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let res = send
        .send_request(b.body(Full::new(Bytes::new()).boxed()).unwrap())
        .await
        .unwrap();
    let status = res.status().as_u16();
    let mut h: HashMap<String, Vec<String>> = HashMap::new();
    for (k, v) in res.headers() {
        h.entry(k.to_string())
            .or_default()
            .push(v.to_str().unwrap().to_string());
    }
    let text =
        String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    (status, h, text)
}

fn first<'a>(r: &'a Reply, name: &str) -> &'a str {
    r.1.get(name)
        .and_then(|v| v.first())
        .map_or("", String::as_str)
}

#[tokio::test]
async fn only_a_signed_in_administrator_reaches_the_workspace() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (up, seen) = workspace().await;
    let front = front(data.path(), Some(up)).await;

    let anon = call(front, "GET", "/app/n8n/", &[]).await;
    assert_eq!(anon.0, 401, "no session");
    let member = call(front, "GET", "/app/n8n/", &[("cookie", MEMBER)]).await;
    assert_eq!(member.0, 403, "a member is refused");
    assert!(
        seen.lock().unwrap().is_empty(),
        "nothing reached the workspace"
    );

    let ok = call(front, "GET", "/app/n8n/rest/settings", &[("cookie", ADMIN)]).await;
    assert_eq!((ok.0, ok.2.as_str()), (200, "ok"));
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn the_workspace_never_sees_a_noevia_credential() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (up, seen) = workspace().await;
    let front = front(data.path(), Some(up)).await;
    call(
        front,
        "GET",
        "/app/n8n/rest/settings?x=1",
        &[
            ("cookie", ADMIN),
            ("authorization", "Bearer secret"),
            ("x-csrf-token", "csrf"),
            ("x-noevia-client-ip", "1.2.3.4"),
            ("x-forwarded-for", "9.9.9.9"),
        ],
    )
    .await;
    let seen = seen.lock().unwrap();
    let (path, h) = &seen[0];
    assert_eq!(
        path, "/rest/settings?x=1",
        "the prefix is stripped, the query kept"
    );
    assert_eq!(h.get("cookie").map(String::as_str), Some("n8n-auth=wk"));
    for gone in ["authorization", "x-csrf-token", "x-noevia-client-ip"] {
        assert!(!h.contains_key(gone), "{gone} must not be forwarded");
    }
    assert_eq!(
        h.get("x-forwarded-host").map(String::as_str),
        Some("front.test")
    );
    assert_ne!(
        h.get("x-forwarded-for").map(String::as_str),
        Some("9.9.9.9")
    );
}

#[tokio::test]
async fn its_cookies_stay_on_the_subpath_and_its_headers_are_replaced() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (up, _) = workspace().await;
    let front = front(data.path(), Some(up)).await;
    let r = call(
        front,
        "POST",
        "/app/n8n/rest/login",
        &[
            ("cookie", ADMIN),
            ("origin", "http://127.0.0.1:18021"),
            ("sec-fetch-site", "same-origin"),
        ],
    )
    .await;
    assert_eq!(r.0, 200);
    let cookies = r.1.get("set-cookie").unwrap();
    assert_eq!(
        cookies.len(),
        1,
        "a cowork_* cookie from the workspace is dropped: {cookies:?}"
    );
    let c = &cookies[0];
    assert!(c.starts_with("n8n-auth=tok"));
    assert!(
        c.contains("Path=/app/n8n/") && c.contains("SameSite=Strict") && c.contains("HttpOnly")
    );
    assert!(!c.contains("Domain") && !c.contains("Lax"));
    assert!(first(&r, "content-security-policy").contains("frame-ancestors 'self'"));
    assert!(!first(&r, "content-security-policy").contains("default-src *"));
    assert_eq!(first(&r, "x-frame-options"), "SAMEORIGIN");
    assert_eq!(first(&r, "x-content-type-options"), "nosniff");
    for gone in ["x-powered-by", "access-control-allow-origin"] {
        assert!(!r.1.contains_key(gone), "{gone}");
    }
}

#[tokio::test]
async fn a_cross_site_request_and_a_write_without_origin_are_refused() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (up, seen) = workspace().await;
    let front = front(data.path(), Some(up)).await;
    let cross = call(
        front,
        "GET",
        "/app/n8n/",
        &[("cookie", ADMIN), ("sec-fetch-site", "cross-site")],
    )
    .await;
    assert_eq!(cross.0, 403);
    let same_site = call(
        front,
        "GET",
        "/app/n8n/",
        &[("cookie", ADMIN), ("sec-fetch-site", "same-site")],
    )
    .await;
    assert_eq!(same_site.0, 403);
    let bare_write = call(front, "POST", "/app/n8n/rest/login", &[("cookie", ADMIN)]).await;
    assert_eq!(
        bare_write.0, 403,
        "a write that says nothing about where it came from"
    );
    let foreign = call(
        front,
        "POST",
        "/app/n8n/rest/login",
        &[("cookie", ADMIN), ("origin", "http://evil.test")],
    )
    .await;
    assert_eq!(foreign.0, 403, "a write from another origin");
    assert!(seen.lock().unwrap().is_empty());
    let nav = call(
        front,
        "GET",
        "/app/n8n/",
        &[("cookie", ADMIN), ("sec-fetch-site", "none")],
    )
    .await;
    assert_eq!(nav.0, 200, "a typed address or bookmark");
}

#[tokio::test]
async fn a_path_that_climbs_or_upgrades_never_reaches_the_workspace() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (up, seen) = workspace().await;
    let front = front(data.path(), Some(up)).await;
    for bad in [
        "/app/n8n/%2e%2e/api/auth/session",
        "/app/n8n/a%2fb",
        "/app/n8n//x",
        "/app/n8n/a%5cb",
    ] {
        let r = call(front, "GET", bad, &[("cookie", ADMIN)]).await;
        assert_eq!(r.0, 400, "{bad}");
    }
    let ws = call(
        front,
        "GET",
        "/app/n8n/push",
        &[
            ("cookie", ADMIN),
            ("connection", "Upgrade"),
            ("upgrade", "websocket"),
        ],
    )
    .await;
    assert_eq!(ws.0, 501);
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_redirect_stays_inside_the_subpath_and_the_bare_path_gets_a_slash() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (up, _) = workspace().await;
    let front = front(data.path(), Some(up)).await;
    let r = call(front, "GET", "/app/n8n/leave", &[("cookie", ADMIN)]).await;
    assert_eq!((r.0, first(&r, "location")), (302, "/app/n8n/"));
    let bare = call(front, "GET", "/app/n8n", &[("cookie", ADMIN)]).await;
    assert_eq!((bare.0, first(&bare, "location")), (308, "/app/n8n/"));
}

#[tokio::test]
async fn unset_the_subpath_is_not_a_proxy_and_a_bad_value_refuses_startup() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (_, seen) = workspace().await;
    let front = front(data.path(), None).await;
    let r = call(front, "GET", "/app/n8n/rest/settings", &[("cookie", ADMIN)]).await;
    assert_ne!(first(&r, "x-powered-by"), "stand-in");
    assert!(seen.lock().unwrap().is_empty());
    let env: HashMap<&str, String> = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".to_string()),
        ("UI_DATA_DIR", data.path().display().to_string()),
        ("PUBLIC_ORIGIN", "http://127.0.0.1:18021".into()),
        (
            "NOEVIA_WORKSPACE_N8N_UPSTREAM",
            "http://example.com:5678".into(),
        ),
    ]);
    assert!(Config::from_lookup(|k| env.get(k).cloned()).is_err());
}

#[tokio::test]
async fn workflow_built_pages_are_sandboxed_and_the_editor_keeps_its_policy() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (up, _) = workspace().await;
    let front = front(data.path(), Some(up)).await;
    for path in [
        "/app/n8n/webhook/abc",
        "/app/n8n/form/abc",
        "/app/n8n/webhook-waiting/1",
        "/app/n8n/form-test/x",
    ] {
        let r = call(front, "GET", path, &[("cookie", ADMIN)]).await;
        assert_eq!(r.0, 200, "{path}");
        assert_eq!(
            first(&r, "content-security-policy"),
            "sandbox allow-forms allow-scripts",
            "{path}"
        );
        assert!(!first(&r, "content-security-policy").contains("allow-same-origin"));
    }
    let r = call(
        front,
        "GET",
        "/app/n8n/home/workflows",
        &[("cookie", ADMIN)],
    )
    .await;
    assert!(first(&r, "content-security-policy").contains("frame-ancestors 'self'"));
}

#[tokio::test]
async fn hop_by_hop_request_headers_are_not_forwarded() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (up, seen) = workspace().await;
    let front = front(data.path(), Some(up)).await;
    let r = call(
        front,
        "GET",
        "/app/n8n/rest/settings",
        &[
            ("cookie", ADMIN),
            ("connection", "x-extra"),
            ("x-extra", "1"),
            ("keep-alive", "timeout=5"),
            ("proxy-authorization", "Basic abc"),
            ("te", "trailers"),
        ],
    )
    .await;
    assert_eq!(r.0, 200);
    let seen = seen.lock().unwrap();
    let (_, h) = &seen[0];
    for gone in ["x-extra", "keep-alive", "proxy-authorization", "te"] {
        assert!(!h.contains_key(gone), "{gone} must not be forwarded");
    }
}

#[tokio::test]
async fn the_health_probe_reaches_the_workspace_under_the_same_rules() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (up, seen) = workspace().await;
    let front = front(data.path(), Some(up)).await;

    assert_eq!(
        call(front, "GET", "/app/n8n/healthz", &[]).await.0,
        401,
        "no session"
    );
    assert_eq!(
        call(front, "GET", "/app/n8n/healthz", &[("cookie", MEMBER)])
            .await
            .0,
        403,
        "a member is refused"
    );
    assert!(
        seen.lock().unwrap().is_empty(),
        "nothing reached the workspace"
    );

    let ok = call(front, "GET", "/app/n8n/healthz", &[("cookie", ADMIN)]).await;
    assert_eq!(ok.0, 200);
    let ready = call(
        front,
        "GET",
        "/app/n8n/healthz/readiness",
        &[("cookie", ADMIN)],
    )
    .await;
    assert_eq!(ready.0, 200);
    let other = call(front, "GET", "/app/n8n/rest/settings", &[("cookie", ADMIN)]).await;
    assert_eq!(other.0, 200);
    let paths: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(p, _)| p.clone())
        .collect();
    assert_eq!(paths, ["/healthz", "/healthz/readiness", "/rest/settings"]);
}

#[tokio::test]
async fn the_upstream_is_asked_without_the_prefix_and_its_redirects_come_back_inside_it() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (up, seen) = workspace().await;
    let front = front(data.path(), Some(up)).await;
    // The same owner gate first.
    assert_eq!(
        call(front, "GET", "/app/n8n/assets/x.css", &[]).await.0,
        401
    );
    assert_eq!(
        call(front, "GET", "/app/n8n/assets/x.css", &[("cookie", MEMBER)])
            .await
            .0,
        403
    );
    assert!(seen.lock().unwrap().is_empty());
    for path in [
        "/app/n8n/",
        "/app/n8n/assets/x.css?v=1",
        "/app/n8n/static/base-path.js",
        "/app/n8n/rest/push?pushRef=a",
        "/app/n8n/webhook-test/abc",
        "/app/n8n/webhook/abc",
    ] {
        assert_eq!(
            call(front, "GET", path, &[("cookie", ADMIN)]).await.0,
            200,
            "{path}"
        );
    }
    let paths: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(p, _)| p.clone())
        .collect();
    assert_eq!(
        paths,
        [
            "/",
            "/assets/x.css?v=1",
            "/static/base-path.js",
            "/rest/push?pushRef=a",
            "/webhook-test/abc",
            "/webhook/abc"
        ]
    );
    // A root-relative redirect from n8n is sent back under the prefix.
    let r = call(front, "GET", "/app/n8n/redir", &[("cookie", ADMIN)]).await;
    assert_eq!(r.0, 302);
    assert_eq!(first(&r, "location"), "/app/n8n/signin");
    // Climbing or hiding a separator never reaches the upstream.
    let before = seen.lock().unwrap().len();
    for path in [
        "/app/n8n/../x",
        "/app/n8n/assets/../../x",
        "/app/n8n/%2e%2e/x",
        "/app/n8n/assets%2f..%2fx",
        "/app/n8n//evil.test/x",
    ] {
        assert_eq!(
            call(front, "GET", path, &[("cookie", ADMIN)]).await.0,
            400,
            "{path}"
        );
    }
    assert_eq!(seen.lock().unwrap().len(), before);
}

#[tokio::test]
async fn an_asset_comes_back_with_the_upstream_body_and_content_type() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (up, _seen) = workspace().await;
    let front = front(data.path(), Some(up)).await;
    for (path, ct) in [
        ("/app/n8n/assets/app-1.css", "text/css"),
        ("/app/n8n/static/base-path.js", "text/javascript"),
    ] {
        let r = call(front, "GET", path, &[("cookie", ADMIN)]).await;
        assert_eq!((r.0, r.2.as_str()), (200, "ok"), "{path}");
        assert_eq!(first(&r, "content-type"), ct, "{path}");
    }
}

#[tokio::test]
async fn hermes_unset_is_not_a_proxy_even_with_n8n_on() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (n8n, n8n_seen) = workspace().await;
    let front = front_with(data.path(), Some(n8n), None).await;
    for path in ["/app/hermes/", "/app/hermes", "/app/hermes/api/x"] {
        let r = call(front, "GET", path, &[("cookie", ADMIN)]).await;
        assert_ne!(first(&r, "x-powered-by"), "stand-in", "{path}");
    }
    assert!(n8n_seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn hermes_has_the_same_gate_prefix_stripping_and_isolation_as_n8n() {
    let data = tempfile::tempdir().unwrap();
    seed(data.path());
    let (n8n, n8n_seen) = workspace().await;
    let (hermes, seen) = workspace().await;
    let front = front_with(data.path(), Some(n8n), Some(hermes)).await;

    // The same owner gate, before anything reaches the upstream.
    assert_eq!(call(front, "GET", "/app/hermes/", &[]).await.0, 401);
    assert_eq!(
        call(front, "GET", "/app/hermes/", &[("cookie", MEMBER)])
            .await
            .0,
        403
    );
    assert!(seen.lock().unwrap().is_empty());

    // The bare path gets a slash, inside its own subpath.
    let bare = call(front, "GET", "/app/hermes", &[("cookie", ADMIN)]).await;
    assert_eq!(bare.0, 308);
    assert_eq!(first(&bare, "location"), "/app/hermes/");

    // Prefix stripped, query kept; Noevia credentials never reach it; its own cookie does.
    let ok = call(
        front,
        "GET",
        "/app/hermes/assets/x.css?v=1",
        &[
            ("cookie", ADMIN),
            ("authorization", "Bearer synthetic"),
            ("x-noevia-user", "a"),
        ],
    )
    .await;
    assert_eq!(ok.0, 200);
    assert!(first(&ok, "content-security-policy").contains("frame-ancestors 'self'"));
    assert_eq!(first(&ok, "x-frame-options"), "SAMEORIGIN");
    assert_eq!(first(&ok, "x-powered-by"), "");
    {
        let seen = seen.lock().unwrap();
        let (path, headers) = &seen[0];
        assert_eq!(path, "/assets/x.css?v=1");
        assert_eq!(
            headers.get("cookie").map(String::as_str),
            Some("n8n-auth=wk")
        );
        assert!(!headers.contains_key("authorization"));
        assert!(!headers.contains_key("x-noevia-user"));
    }

    // Its cookies stay on its own subpath, and a Noevia cookie name is dropped.
    let login = call(front, "GET", "/app/hermes/rest/login", &[("cookie", ADMIN)]).await;
    let cookies = login.1.get("set-cookie").cloned().unwrap_or_default();
    assert_eq!(cookies.len(), 1, "{cookies:?}");
    assert!(cookies[0].contains("Path=/app/hermes/"), "{cookies:?}");
    assert!(cookies[0].contains("HttpOnly") && cookies[0].contains("SameSite=Strict"));
    assert!(!cookies[0].contains("Domain"));

    // Redirects stay inside the subpath; a cross-origin one goes to the subpath root.
    let redir = call(front, "GET", "/app/hermes/redir", &[("cookie", ADMIN)]).await;
    assert_eq!(first(&redir, "location"), "/app/hermes/signin");
    let leave = call(front, "GET", "/app/hermes/leave", &[("cookie", ADMIN)]).await;
    assert_eq!(first(&leave, "location"), "/app/hermes/");

    // Climbing paths, upgrades and cross-site requests never reach it.
    let before = seen.lock().unwrap().len();
    for path in [
        "/app/hermes/../api/x",
        "/app/hermes/%2e%2e/x",
        "/app/hermes//x",
    ] {
        assert_eq!(
            call(front, "GET", path, &[("cookie", ADMIN)]).await.0,
            400,
            "{path}"
        );
    }
    let up = call(
        front,
        "GET",
        "/app/hermes/ws",
        &[
            ("cookie", ADMIN),
            ("connection", "upgrade"),
            ("upgrade", "websocket"),
        ],
    )
    .await;
    assert_eq!(up.0, 501);
    let cross = call(
        front,
        "GET",
        "/app/hermes/x",
        &[("cookie", ADMIN), ("sec-fetch-site", "cross-site")],
    )
    .await;
    assert_eq!(cross.0, 403);
    assert_eq!(seen.lock().unwrap().len(), before);

    // The two workspaces never see each other's requests.
    let n8n_paths: Vec<String> = n8n_seen
        .lock()
        .unwrap()
        .iter()
        .map(|(p, _)| p.clone())
        .collect();
    assert!(n8n_paths.is_empty(), "{n8n_paths:?}");
    let _ = call(front, "GET", "/app/n8n/rest/settings", &[("cookie", ADMIN)]).await;
    assert_eq!(n8n_seen.lock().unwrap().len(), 1);
    assert_eq!(seen.lock().unwrap().len(), before);
}

#[tokio::test]
async fn a_bad_hermes_upstream_refuses_startup_naming_its_variable() {
    let data = tempfile::tempdir().unwrap();
    let base = [
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".to_string()),
        ("UI_DATA_DIR", data.path().display().to_string()),
        ("PUBLIC_ORIGIN", "http://127.0.0.1:18021".into()),
    ];
    for bad in [
        "http://example.com:8642",
        "https://hermes:8642",
        "http://hermes",
        "hermes:8642",
    ] {
        let mut env: HashMap<&str, String> = HashMap::from(base.clone());
        env.insert("NOEVIA_WORKSPACE_HERMES_UPSTREAM", bad.into());
        let err = Config::from_lookup(|k| env.get(k).cloned()).err().unwrap();
        assert!(
            err.contains("NOEVIA_WORKSPACE_HERMES_UPSTREAM"),
            "{bad}: {err}"
        );
    }
    // Blank is off, as unset.
    let mut env: HashMap<&str, String> = HashMap::from(base);
    env.insert("NOEVIA_WORKSPACE_HERMES_UPSTREAM", "  ".into());
    assert!(Config::from_lookup(|k| env.get(k).cloned())
        .unwrap()
        .workspace_hermes
        .is_none());
}
