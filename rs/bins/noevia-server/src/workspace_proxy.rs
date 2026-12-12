//! Embedded workspaces: an owner-only, same-origin reverse proxy for one self-hosted app per
//! subpath (`/app/n8n/`, and `/app/hermes/` for the Hermes web UI, each with its own upstream variable).
//!
//! What this front guarantees for a proxied workspace (the workspace-proxy spec, §8):
//!
//! - Only a signed-in **administrator's cookie session** passes ([`server_auth::Authenticator::gate_embedded_in`]):
//!   no session is 401, a member is 403, a device or bearer credential is refused (`browser_session_required`).
//!   A cross-site request (`Sec-Fetch-Site` other than `same-origin`/`none`) is refused whatever its method, and a
//!   write also needs a valid `Origin`; the embedded app cannot send Noevia's CSRF token, so that one check is
//!   replaced by the two above.
//! - The workspace never sees a Noevia credential: `cowork_*` cookies, `Authorization`, the CSRF header and every
//!   `X-Noevia-*`/`X-Hermes-*` header are removed on the way in; forwarding headers are rebuilt from the socket.
//! - Its own cookies are isolated to the subpath: every `Set-Cookie` is rewritten to `Path=/app/<name>/`,
//!   `HttpOnly`, `SameSite=Strict`, `Domain` removed, and a cookie that tries to set a `cowork_*` name is dropped.
//! - The response carries this front's own security headers (`frame-ancestors 'self'`, `X-Frame-Options`,
//!   `nosniff`, no CORS, strict-transport) in place of the app's; redirects are kept inside the subpath.
//! - The upstream is one operator-set `http://<single-label name or loopback IP>:<port>` (a compose service
//!   name on a private network, or loopback): never a dotted name, never a public host. Unset, the feature is
//!   off and its subpath (`/app/n8n/`, `/app/hermes/`) is an ordinary path. No WebSocket upgrade is relayed (n8n pushes over SSE).
//! - Bodies stream in both directions; a request body is capped at 33 MiB; the connection is closed when the
//!   client goes away.

use crate::legacy_proxy::{strip_hop_by_hop, AbortOnDrop, UpstreamBody};
use crate::{identity, reply, App};
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Request, Response, StatusCode};
use axum::response::IntoResponse;
use http_body_util::Limited;
use serde_json::json;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

/// The n8n upstream: `http://<name or loopback IP>:<port>`. Unset or empty: the feature is off.
pub const N8N_ENV: &str = "NOEVIA_WORKSPACE_N8N_UPSTREAM";
/// The n8n subpath.
pub const N8N_PREFIX: &str = "/app/n8n";
/// The Hermes upstream, same form as [`N8N_ENV`]. Unset or empty: `/app/hermes/` is an ordinary path.
pub const HERMES_ENV: &str = "NOEVIA_WORKSPACE_HERMES_UPSTREAM";
/// The Hermes subpath.
pub const HERMES_PREFIX: &str = "/app/hermes";

const BODY_CAP: usize = 33 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const HEADER_TIMEOUT: Duration = Duration::from_secs(120);

/// The strict policy for a proxied n8n page. The editor needs inline and eval'd script (it compiles
/// workflow expressions), so `script-src` carries them for this subpath only; everything else stays
/// same-origin and the page can neither be framed by another origin nor post a form elsewhere.
/// Workflow-built pages (webhook responses, forms) carry HTML the workflow author chose, on the Noevia origin.
/// They get a sandbox without `allow-same-origin`, so script in them cannot reach Noevia's own origin.
const WORKFLOW_PAGE_SANDBOX: &str = "sandbox allow-forms allow-scripts";

/// Paths under the subpath whose responses are workflow-built pages, not the n8n editor.
pub fn is_workflow_page(path: &str) -> bool {
    let Some(rest) = path.strip_prefix(N8N_PREFIX) else {
        return false;
    };
    // n8n's routes match case-insensitively, so /Webhook/x is a workflow page too.
    let rest = rest.to_ascii_lowercase();
    [
        "/webhook",
        "/webhook-test",
        "/webhook-waiting",
        "/form",
        "/form-test",
        "/form-waiting",
    ]
    .iter()
    .any(|p| rest == *p || rest.strip_prefix(*p).is_some_and(|t| t.starts_with('/')))
}

const WORKSPACE_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'; \
style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; \
media-src 'self' blob:; worker-src 'self' blob:; frame-src 'self'; object-src 'none'; base-uri 'self'; \
form-action 'self'; frame-ancestors 'self'";

/// Response headers of the app that this front replaces or drops.
const DROPPED_RESPONSE: &[&str] = &[
    "server",
    "x-powered-by",
    "content-security-policy",
    "content-security-policy-report-only",
    "x-frame-options",
    "strict-transport-security",
    "permissions-policy",
    "referrer-policy",
    "cross-origin-opener-policy",
    "cross-origin-embedder-policy",
    "cross-origin-resource-policy",
    "access-control-allow-origin",
    "access-control-allow-credentials",
    "access-control-allow-methods",
    "access-control-allow-headers",
    "access-control-expose-headers",
    "access-control-max-age",
    "alt-svc",
    "public-key-pins",
];

/// Request headers that never reach the workspace.
const DROPPED_REQUEST: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "x-csrf-token",
    "x-forwarded-for",
    "x-forwarded-host",
    "x-forwarded-proto",
    "x-forwarded-port",
    "x-forwarded-prefix",
    "forwarded",
    "x-real-ip",
    "x-original-url",
    "x-rewrite-url",
];

/// Where one workspace lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
}

impl Target {
    /// `http://<single DNS label or loopback IP>:<port>` and nothing else.
    pub fn parse(raw: &str) -> Result<Target, String> {
        Self::parse_named(N8N_ENV, raw)
    }

    /// [`Target::parse`], naming `env` (the variable the value came from) in its errors.
    pub fn parse_named(env: &str, raw: &str) -> Result<Target, String> {
        let bad = |why: &str| format!("{env}: {why}");
        let rest = raw
            .trim()
            .strip_prefix("http://")
            .ok_or_else(|| bad("must start with http:// (the upstream is private)"))?;
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        if rest.is_empty() || rest.contains(['/', '?', '#', '@', '\\', ' ']) {
            return Err(bad(
                "must be http://<name>:<port> with no path, query or credentials",
            ));
        }
        let (host, port) = rest.rsplit_once(':').ok_or_else(|| bad("needs a port"))?;
        let port: u16 = port
            .parse()
            .ok()
            .filter(|p| *p != 0)
            .ok_or_else(|| bad("port must be 1-65535"))?;
        if let Ok(ip) = host.parse::<IpAddr>() {
            if !ip.is_loopback() {
                return Err(bad(
                    "an IP address must be loopback; use a private network service name",
                ));
            }
        } else if !is_label(host) {
            return Err(bad(
                "the host must be one DNS label (a compose service name) or a loopback IP",
            ));
        }
        Ok(Target {
            host: host.to_string(),
            port,
        })
    }
}

/// One RFC 1123 label: lowercase letters, digits and hyphens, not starting or ending with a hyphen.
fn is_label(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// n8n serves at its own root: `N8N_PATH` only sets the URLs it generates, so its assets, `/rest/*`, push,
/// webhooks and health probes are all at `/<rest>`, and the same paths with the prefix fall through to its SPA
/// page. The upstream is therefore asked for `/app/n8n/<rest>` as `/<rest>`, query kept. The path is already
/// plain (no dot segments, no encoded separators), so stripping cannot climb out of the workspace root.
#[cfg(test)]
fn upstream_target(path_and_query: &str) -> String {
    upstream_target_at(N8N_PREFIX, path_and_query)
}

/// [`upstream_target`] for the workspace at `prefix`.
fn upstream_target_at(prefix: &str, path_and_query: &str) -> String {
    match path_and_query.strip_prefix(prefix) {
        Some(rest) if rest.starts_with('/') => rest.to_string(),
        Some(rest) if rest.starts_with('?') => format!("/{rest}"),
        _ => path_and_query.to_string(),
    }
}

/// This front answers `/app/n8n` and everything under it.
pub fn owns(path: &str) -> bool {
    owns_at(N8N_PREFIX, path)
}

/// This front answers `/app/hermes` and everything under it.
pub fn owns_hermes(path: &str) -> bool {
    owns_at(HERMES_PREFIX, path)
}

fn owns_at(prefix: &str, path: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// A path that cannot climb out of the subpath or hide a separator: no dot segments, no doubled
/// slash, no backslash, no control byte, no encoded `.`/`/`/`\`/NUL.
pub fn path_is_plain(path: &str) -> bool {
    if path.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\\') || path.contains("//") {
        return false;
    }
    if path.split('/').any(|s| s == "." || s == "..") {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    !["%2e", "%2f", "%5c", "%00", "%25"]
        .iter()
        .any(|e| lower.contains(e))
}

/// The upstream `Cookie` header without any Noevia cookie, or `None` when nothing is left.
pub fn workspace_cookies(raw: &str) -> Option<String> {
    let kept: Vec<&str> = raw
        .split(';')
        .map(str::trim)
        .filter(|pair| {
            let name = pair
                .split('=')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            !pair.is_empty() && !name.starts_with("cowork_")
        })
        .collect();
    (!kept.is_empty()).then(|| kept.join("; "))
}

/// A workspace `Set-Cookie` pinned to its subpath, or `None` for a cookie that must not be set
/// (a `cowork_*` name, or a malformed line).
pub fn pin_set_cookie(line: &str, prefix: &str) -> Option<String> {
    let mut parts = line.split(';');
    let pair = parts.next()?.trim();
    let (name, _) = pair.split_once('=')?;
    let name = name.trim();
    if name.is_empty() || name.to_ascii_lowercase().starts_with("cowork_") {
        return None;
    }
    let mut out = vec![pair.to_string()];
    let mut secure = false;
    for attr in parts {
        let attr = attr.trim();
        let key = attr
            .split('=')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match key.as_str() {
            "domain" | "path" | "samesite" | "httponly" => {}
            "secure" => secure = true,
            "" => {}
            _ => out.push(attr.to_string()),
        }
    }
    out.push(format!("Path={prefix}/"));
    out.push("HttpOnly".into());
    out.push("SameSite=Strict".into());
    if secure {
        out.push("Secure".into());
    }
    Some(out.join("; "))
}

/// A redirect target kept inside the subpath: a path stays (and gains the prefix when it lacks it),
/// an absolute URL on this request's own host keeps its path, anything else goes to the subpath root.
pub fn pin_location(location: &str, prefix: &str, own_host: Option<&str>) -> String {
    let root = format!("{prefix}/");
    let stay = |p: &str| -> String {
        let bare = p.split(['?', '#']).next().unwrap_or("");
        if !path_is_plain(bare) {
            return root.clone(); // dot segments (even encoded) could climb out of the subpath
        }
        if p == prefix || p.starts_with(&format!("{prefix}/")) {
            p.to_string()
        } else {
            format!("{prefix}{p}")
        }
    };
    if location.contains(['\r', '\n', '\\']) {
        return root;
    }
    if let Some(path) = location.strip_prefix('/') {
        if path.starts_with('/') {
            return root; // `//host` is a different origin
        }
        return stay(location);
    }
    for scheme in ["https://", "http://"] {
        if let Some(rest) = location.strip_prefix(scheme) {
            let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
            if own_host.is_some_and(|h| h.eq_ignore_ascii_case(authority)) {
                return stay(&format!("/{path}"));
            }
            return root;
        }
    }
    root
}

fn deny(status: StatusCode, message: &str) -> Response<Body> {
    reply::json(status, &json!({ "error": message }), true)
}

fn wants_upgrade(h: &HeaderMap) -> bool {
    h.contains_key(header::UPGRADE)
        || h.get_all(header::CONNECTION).iter().any(|v| {
            v.to_str()
                .is_ok_and(|s| s.to_ascii_lowercase().contains("upgrade"))
        })
}

/// The request to the workspace: Noevia credentials out, forwarding headers rebuilt.
fn upstream_headers(app: &App, peer: SocketAddr, h: &HeaderMap) -> HeaderMap {
    let own_host = h.get(header::HOST).cloned();
    let https = app.config.trust_proxy
        && h.get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("https"));
    let client = crate::legacy_proxy::client_address(app.config.trust_proxy, peer.ip(), h);
    let mut out = HeaderMap::new();
    for (name, value) in h {
        let n = name.as_str();
        if DROPPED_REQUEST.contains(&n)
            || n == "cookie"
            || n.starts_with("x-noevia-")
            || n.starts_with("x-hermes-")
        {
            continue;
        }
        out.append(name.clone(), value.clone());
    }
    strip_hop_by_hop(&mut out);
    let cookies: Vec<String> = h
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(workspace_cookies)
        .collect();
    if !cookies.is_empty() {
        if let Ok(v) = HeaderValue::from_str(&cookies.join("; ")) {
            out.insert(header::COOKIE, v);
        }
    }
    if let Ok(v) = HeaderValue::from_str(&client) {
        out.insert("x-forwarded-for", v);
    }
    if let Some(host) = own_host {
        out.insert("x-forwarded-host", host);
    }
    out.insert(
        "x-forwarded-proto",
        HeaderValue::from_static(if https { "https" } else { "http" }),
    );
    out
}

/// This front's headers in place of the workspace's, its cookies pinned, its redirects kept inside.
fn pin_response(
    h: &mut HeaderMap,
    status: StatusCode,
    prefix: &str,
    own_host: Option<&str>,
    workflow_page: bool,
) {
    for name in DROPPED_RESPONSE {
        h.remove(*name);
    }
    let cookies: Vec<String> = h
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|line| pin_set_cookie(line, prefix))
        .collect();
    h.remove(header::SET_COOKIE);
    for c in cookies {
        if let Ok(v) = HeaderValue::from_str(&c) {
            h.append(header::SET_COOKIE, v);
        }
    }
    if status.is_redirection() {
        if let Some(loc) = h.get(header::LOCATION).and_then(|v| v.to_str().ok()) {
            let pinned = pin_location(loc, prefix, own_host);
            if let Ok(v) = HeaderValue::from_str(&pinned) {
                h.insert(header::LOCATION, v);
            }
        }
    }
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(if workflow_page {
            WORKFLOW_PAGE_SANDBOX
        } else {
            WORKSPACE_CSP
        }),
    );
    h.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        header::STRICT_TRANSPORT_SECURITY,
        HeaderValue::from_static(reply::HSTS),
    );
    h.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static(reply::PERMISSIONS_POLICY),
    );
    h.append(header::VARY, HeaderValue::from_static("Cookie"));
}

/// Answers one request under the workspace subpath `prefix` ([`N8N_PREFIX`] or [`HERMES_PREFIX`]). The
/// caller has checked [`owns`] / [`owns_hermes`] and that the feature is on.
pub async fn serve(
    app: &Arc<App>,
    prefix: &'static str,
    target: &Target,
    req: Request<Body>,
    peer: SocketAddr,
) -> Response<Body> {
    let path = req.uri().path().to_string();
    // The path Node/URL parsing would see must be the path we were given, and plain.
    if !path_is_plain(&path)
        || identity::whatwg_pathname_of(req.uri()).as_deref() != Some(path.as_str())
    {
        return deny(StatusCode::BAD_REQUEST, "bad path");
    }
    let (parts, body) = req.into_parts();
    let creds = identity::creds_of(&parts);
    let layer = Arc::clone(&app.identity);
    let now = identity::now_ms();
    let who = match tokio::task::spawn_blocking(move || layer.gate_embedded_blocking(&creds, now))
        .await
    {
        Ok(Ok(id)) => id,
        Ok(Err(rejection)) => return rejection.into_response(),
        Err(_) => return identity::Rejection::Unavailable.into_response(),
    };
    if who.user.role != server_auth::Role::Admin {
        return deny(StatusCode::FORBIDDEN, "owner only");
    }
    if path == prefix {
        let mut res = Response::new(Body::empty());
        *res.status_mut() = StatusCode::PERMANENT_REDIRECT;
        if let Ok(to) = HeaderValue::from_str(&format!("{prefix}/")) {
            res.headers_mut().insert(header::LOCATION, to);
        }
        reply::security_headers(res.headers_mut(), false);
        return res;
    }
    if wants_upgrade(&parts.headers) {
        return deny(
            StatusCode::NOT_IMPLEMENTED,
            "this workspace is reached over plain HTTP and server-sent events only",
        );
    }
    let own_host = parts
        .headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let mut up_parts = parts;
    let headers = upstream_headers(app, peer, &up_parts.headers);
    up_parts.headers = headers;
    up_parts.version = axum::http::Version::HTTP_11;
    let target_uri = up_parts
        .uri
        .path_and_query()
        .map(|pq| upstream_target_at(prefix, pq.as_str()))
        .unwrap_or_else(|| "/".into());
    let Ok(uri) = target_uri.parse() else {
        return deny(StatusCode::BAD_REQUEST, "bad path");
    };
    up_parts.uri = uri;
    let declared = up_parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<usize>().ok());
    if declared.is_some_and(|n| n > BODY_CAP) {
        return deny(StatusCode::PAYLOAD_TOO_LARGE, "request too large");
    }
    let upstream_req = Request::from_parts(up_parts, Limited::new(body, BODY_CAP));

    let unavailable = || deny(StatusCode::BAD_GATEWAY, "the workspace is not answering");
    let Ok(Ok(stream)) = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio::net::TcpStream::connect((target.host.as_str(), target.port)),
    )
    .await
    else {
        return unavailable();
    };
    let _ = stream.set_nodelay(true);
    let Ok((mut sender, conn)) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream)).await
    else {
        return unavailable();
    };
    let guard = AbortOnDrop::new(tokio::spawn(conn).abort_handle());
    let res = match tokio::time::timeout(HEADER_TIMEOUT, sender.send_request(upstream_req)).await {
        Ok(Ok(res)) => res,
        Ok(Err(_)) => return unavailable(),
        Err(_) => return deny(StatusCode::GATEWAY_TIMEOUT, "the workspace took too long"),
    };
    let (mut rparts, incoming) = res.into_parts();
    strip_hop_by_hop(&mut rparts.headers);
    pin_response(
        &mut rparts.headers,
        rparts.status,
        prefix,
        own_host.as_deref(),
        is_workflow_page(&path),
    );
    let body = UpstreamBody::new(incoming, guard);
    Response::from_parts(rparts, Body::new(body))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn the_hermes_subpath_is_its_own_and_stripped_like_the_other() {
        assert!(
            owns_hermes("/app/hermes")
                && owns_hermes("/app/hermes/")
                && owns_hermes("/app/hermes/api/x")
        );
        assert!(
            !owns_hermes("/app/hermesx") && !owns_hermes("/app/herme") && !owns_hermes("/app/n8n/")
        );
        assert!(!owns("/app/hermes/") && !owns("/app/hermes"));
        for (path, want) in [
            ("/app/hermes/", "/"),
            ("/app/hermes/assets/a.js?v=2", "/assets/a.js?v=2"),
            ("/app/hermes?x=1", "/?x=1"),
            ("/app/hermes/healthz", "/healthz"),
        ] {
            assert_eq!(upstream_target_at(HERMES_PREFIX, path), want, "{path}");
        }
        // Another workspace's prefix is not stripped.
        assert_eq!(
            upstream_target_at(HERMES_PREFIX, "/app/n8n/x"),
            "/app/n8n/x"
        );
        // Hermes pages are never n8n workflow pages.
        assert!(!is_workflow_page("/app/hermes/webhook/x"));
    }

    #[test]
    fn a_bad_hermes_upstream_names_its_own_variable() {
        assert!(Target::parse_named(HERMES_ENV, "http://hermes:8642").is_ok());
        let err = Target::parse_named(HERMES_ENV, "http://example.com:8642").unwrap_err();
        assert!(err.starts_with(HERMES_ENV), "{err}");
        assert!(!err.contains(N8N_ENV), "{err}");
    }

    #[test]
    fn the_upstream_is_one_private_label_or_loopback() {
        assert_eq!(
            Target::parse("http://n8n:5678").unwrap(),
            Target {
                host: "n8n".into(),
                port: 5678
            }
        );
        assert!(Target::parse("http://127.0.0.1:5678/").is_ok());
        for bad in [
            "https://n8n:5678",
            "http://n8n",
            "http://n8n:0",
            "http://n8n:70000",
            "http://example.com:5678",
            "http://n8n.example:5678",
            "http://192.0.2.5:5678",
            "http://8.8.8.8:5678",
            "http://user@n8n:5678",
            "http://n8n:5678/app",
            "http://-n8n:5678",
            "http://N8N:5678",
            "",
        ] {
            assert!(Target::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_prefix_is_stripped_before_the_upstream_is_asked() {
        assert_eq!(upstream_target("/app/n8n/"), "/");
        assert_eq!(
            upstream_target("/app/n8n/assets/app-1.css?v=2"),
            "/assets/app-1.css?v=2"
        );
        assert_eq!(upstream_target("/app/n8n/healthz"), "/healthz");
        assert_eq!(
            upstream_target("/app/n8n/rest/push?pushRef=a"),
            "/rest/push?pushRef=a"
        );
        assert_eq!(
            upstream_target("/app/n8n/webhook-test/x"),
            "/webhook-test/x"
        );
        assert_eq!(upstream_target("/app/n8n?x=1"), "/?x=1");
        // Something that is not under the subpath is not touched.
        assert_eq!(upstream_target("/app/n8nx/y"), "/app/n8nx/y");
    }

    #[test]
    fn only_the_subpath_is_owned() {
        assert!(owns("/app/n8n") && owns("/app/n8n/") && owns("/app/n8n/rest/login"));
        assert!(!owns("/app/n8nx") && !owns("/app/n8") && !owns("/app/hermes/") && !owns("/api/x"));
    }

    #[test]
    fn a_path_cannot_climb_or_hide_a_separator() {
        assert!(path_is_plain("/app/n8n/rest/settings"));
        assert!(path_is_plain("/app/n8n/assets/index-abc.js"));
        for bad in [
            "/app/n8n/../api/x",
            "/app/n8n/./x",
            "/app/n8n//x",
            "/app/n8n/%2e%2e/x",
            "/app/n8n/%2E%2e/x",
            "/app/n8n/a%2fb",
            "/app/n8n/a%5cb",
            "/app/n8n/a\\b",
            "/app/n8n/a%00b",
            "/app/n8n/%252e",
            "/app/n8n/a\tb",
        ] {
            assert!(!path_is_plain(bad), "{bad}");
        }
    }

    #[test]
    fn a_noevia_cookie_never_reaches_the_workspace() {
        assert_eq!(
            workspace_cookies("cowork_session=s; n8n-auth=a; COWORK_csrf=c; n8n-browserId=b")
                .as_deref(),
            Some("n8n-auth=a; n8n-browserId=b")
        );
        assert_eq!(workspace_cookies("cowork_session=s; cowork_csrf=c"), None);
        assert_eq!(workspace_cookies(""), None);
    }

    #[test]
    fn a_workspace_cookie_is_pinned_to_its_subpath() {
        let c = pin_set_cookie(
            "n8n-auth=tok; Path=/; Domain=example.org; Max-Age=3600; HttpOnly; SameSite=Lax; Secure",
            "/app/n8n",
        )
        .unwrap();
        assert!(c.starts_with("n8n-auth=tok; "));
        assert!(c.contains("Max-Age=3600"));
        assert!(c.contains("Path=/app/n8n/"));
        assert!(c.contains("HttpOnly") && c.contains("SameSite=Strict") && c.contains("Secure"));
        assert!(!c.contains("Domain") && !c.contains("Path=/;") && !c.contains("Lax"));
        assert!(pin_set_cookie("cowork_session=x; Path=/", "/app/n8n").is_none());
        assert!(pin_set_cookie("Cowork_CSRF=x", "/app/n8n").is_none());
        assert!(pin_set_cookie("garbage", "/app/n8n").is_none());
    }

    #[test]
    fn workflow_pages_are_told_apart_from_the_editor() {
        for p in [
            "/app/n8n/webhook/x",
            "/app/n8n/webhook-test/x/y",
            "/app/n8n/webhook-waiting/1",
            "/app/n8n/form/a",
            "/app/n8n/form-test/a",
            "/app/n8n/form-waiting/9",
            "/app/n8n/form",
            "/app/n8n/Webhook/x",
            "/app/n8n/FORM/a",
        ] {
            assert!(is_workflow_page(p), "{p}");
        }
        for p in [
            "/app/n8n/",
            "/app/n8n/home/workflows",
            "/app/n8n/formula",
            "/app/n8n/webhooks",
            "/app/n8n/rest/form/x",
            "/webhook/x",
        ] {
            assert!(!is_workflow_page(p), "{p}");
        }
    }

    #[test]
    fn a_redirect_stays_inside_the_subpath() {
        let p = "/app/n8n";
        assert_eq!(pin_location("/app/n8n/signin", p, None), "/app/n8n/signin");
        assert_eq!(pin_location("/signin", p, None), "/app/n8n/signin");
        assert_eq!(pin_location("/app/n8n/%2e%2e/api/x", p, None), "/app/n8n/");
        assert_eq!(pin_location("/app/n8n/../x?y=1", p, None), "/app/n8n/");
        assert_eq!(pin_location("//evil.test/x", p, None), "/app/n8n/");
        assert_eq!(
            pin_location("https://evil.test/x", p, Some("noevia.test")),
            "/app/n8n/"
        );
        assert_eq!(
            pin_location("https://noevia.test/app/n8n/home", p, Some("noevia.test")),
            "/app/n8n/home"
        );
        assert_eq!(pin_location("relative", p, None), "/app/n8n/");
        assert_eq!(pin_location("/a\r\nSet-Cookie: x=1", p, None), "/app/n8n/");
    }
}
