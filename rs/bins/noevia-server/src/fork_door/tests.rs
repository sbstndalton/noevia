//! Unit tests for the fork door.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::useless_format)]

use super::ws_guard::{FrameError, WsFrameGuard};
use super::*;
use crate::{egress, identity, novie_tab, reply};
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::Signer;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;

const RIGHT_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nsynthetic-key-data\n";
const RIGHT_HOST: &str =
    "fork-door ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAISyntheticForkDoorHostKey00000000000000\n";
const NOVIE_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nsynthetic-novie-key\n";
const NOVIE_HOST: &str =
    "novie-door ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAISyntheticNovieDoorHostKey0000000000000\n";
const SAMPLE_HASH_1: &str = "sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=";
const SAMPLE_HASH_2: &str = "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

fn write_file(dir: &Path, name: &str, text: &str, mode: u32) -> String {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
    p.display().to_string()
}

fn good_env(dir: &Path) -> HashMap<&'static str, String> {
    HashMap::from([
        (ENABLE_ENV, "1".into()),
        (ACCOUNT_ENV, "account-1".into()),
        (HOST_ENV, "fork.example.test".into()),
        (ORIGIN_ENV, "https://fork.example.test".into()),
        (MAIN_ORIGIN_ENV, "https://noevia.example.test".into()),
        (SSH_ENV, "forkbridge@127.0.0.1:22".into()),
        (KEY_FILE_ENV, write_file(dir, "fork.key", RIGHT_KEY, 0o400)),
        (
            HOST_KEY_FILE_ENV,
            write_file(dir, "fork.host", RIGHT_HOST, 0o444),
        ),
        (
            CSP_SCRIPT_HASHES_ENV,
            format!("{SAMPLE_HASH_1},{SAMPLE_HASH_2}"),
        ),
    ])
}

fn read_settings(
    env: &HashMap<&str, String>,
    novie: Option<&novie_tab::Settings>,
) -> Result<Option<Settings>, String> {
    Settings::read(&|k| env.get(k).cloned(), novie)
}

#[test]
fn off_by_default_and_strict_config_validation() {
    let dir = tempfile::tempdir().unwrap();
    assert!(read_settings(&HashMap::new(), None).unwrap().is_none());
    let env = good_env(dir.path());
    for off in ["", "0", " "] {
        let mut e = env.clone();
        e.insert(ENABLE_ENV, off.into());
        assert!(read_settings(&e, None).unwrap().is_none());
    }
    let s = read_settings(&env, None).unwrap().unwrap();
    assert_eq!(format!("{s:?}"), "fork_door::Settings(..)");
    assert_eq!(s.route_mode, RouteMode::Home);
    assert_eq!(s.signed_out_mode, SignedOutMode::Start);
    assert_eq!(s.recheck_interval, Duration::from_millis(15_000));
    assert_eq!(s.hard_cut, Duration::from_millis(30_000));
    assert_eq!(s.door_ws_origin, "wss://fork.example.test");
    assert_eq!(NONCE_COOKIE_MAX_AGE_S, 300);
    assert_eq!(DOOR_AUTH_FIRST_RETRY_MS, 6_000);
    assert_eq!(DOOR_AUTH_RETRY_MS, 60_000);
    assert!(s
        .door_csp
        .contains("connect-src 'self' wss://fork.example.test;"));
    assert!(!s.door_csp.contains("wss:;"));
    assert!(s.door_csp.contains(&format!("'{SAMPLE_HASH_1}'")));
    assert!(!s.door_csp.contains("script-src 'self' 'unsafe-inline'"));
    assert!(!s.door_csp.contains("'wasm-unsafe-eval'"));
    assert!(s.door_csp.contains("worker-src 'self';"));
    assert!(s.door_csp.contains("frame-src 'none';"));

    let bad_cases = [
        (ENABLE_ENV, "true".to_owned()),
        (ACCOUNT_ENV, String::new()),
        (HOST_ENV, "https://fork.example.test".into()),
        (HOST_ENV, "*.example.test".into()),
        (HOST_ENV, "fork.example.test/path".into()),
        (ORIGIN_ENV, "http://fork.example.test".into()),
        (ORIGIN_ENV, "https://other.example.test".into()),
        (SSH_ENV, "forkbridge@remote.example.test:22".into()),
        (SSH_ENV, "forkbridge@8.8.8.8:22".into()),
        (RECHECK_MS_ENV, "15001".into()),
        (RECHECK_MS_ENV, "49".into()),
        (CUT_MS_ENV, "30001".into()),
        (CUT_MS_ENV, "99".into()),
        (ROUTE_MODE_ENV, "public".into()),
        (CSP_SCRIPT_HASHES_ENV, "'unsafe-inline'".into()),
        (CSP_SCRIPT_HASHES_ENV, "sha256-not-valid".into()),
        (CSP_WASM_ENV, "yes".into()),
        (CSP_FRAMES_ENV, "any".into()),
        (SIGNED_OUT_ENV, "redirect".into()),
    ];
    for (k, v) in bad_cases {
        let mut e = env.clone();
        e.insert(k, v);
        let err = read_settings(&e, None).unwrap_err();
        assert!(err.starts_with(&format!("{k}:")), "expected {k} in {err}");
    }

    // Tunnel mode requires a private/loopback IP literal.
    let mut te_missing = env.clone();
    te_missing.insert(ROUTE_MODE_ENV, "tunnel".into());
    assert!(read_settings(&te_missing, None).unwrap_err().starts_with(TRUSTED_PROXY_ENV));

    let mut te = env.clone();
    te.insert(ROUTE_MODE_ENV, "tunnel".into());
    te.insert(TRUSTED_PROXY_ENV, "127.0.0.1".into());
    te.insert(CLIENT_IP_HEADER_ENV, "x-real-ip".into());
    assert_eq!(
        read_settings(&te, None).unwrap().unwrap().route_mode,
        RouteMode::Tunnel {
            trusted_proxy: IpAddr::V4(Ipv4Addr::LOCALHOST)
        }
    );
    te.insert(TRUSTED_PROXY_ENV, "203.0.113.5".into());
    assert!(read_settings(&te, None).is_err());

    let mut fe = env.clone();
    fe.insert(CSP_WASM_ENV, "1".into());
    fe.insert(CSP_FRAMES_ENV, "self".into());
    let fs = read_settings(&fe, None).unwrap().unwrap();
    assert!(fs.door_csp.contains("'wasm-unsafe-eval'"));
    assert!(!fs.door_csp.contains("'unsafe-eval'"));
    assert!(fs.door_csp.contains("frame-src 'self';"));
    assert!(fs.allow_same_origin_frames);

    // Door host equal to main origin host is rejected cleanly.
    let mut same = env.clone();
    same.insert(MAIN_ORIGIN_ENV, "https://fork.example.test".into());
    assert!(read_settings(&same, None).unwrap_err().contains("must differ"));

    let mut se = env.clone();
    se.insert(SIGNED_OUT_ENV, "not_there".into());
    assert_eq!(
        read_settings(&se, None).unwrap().unwrap().signed_out_mode,
        SignedOutMode::NotThere
    );
}

#[test]
fn t3_sandbox_csp_on_file_html_and_svg_preserved_verbatim() {
    let dir = tempfile::tempdir().unwrap();
    let mut env = good_env(dir.path());
    env.insert(CSP_FRAMES_ENV, "self".into());
    let s = read_settings(&env, None).unwrap().unwrap();
    let vault = Mutex::new(HashMap::new());

    for (path, ct, up_csp) in [
        ("/file.txt", "text/plain; charset=utf-8", "default-src 'none'; sandbox"),
        ("/preview.html", "text/html; charset=utf-8", "default-src 'none'; sandbox"),
        ("/diagram.svg", "image/svg+xml", "default-src 'none'; sandbox"),
    ] {
        let mut h = HeaderMap::new();
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(up_csp),
        );
        h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
        assert_eq!(
            sanitize_response_headers(&mut h, StatusCode::OK, path, false, &s, &vault),
            Ok(())
        );
        let csps: Vec<&str> = h
            .get_all(header::CONTENT_SECURITY_POLICY)
            .iter()
            .map(|v| v.to_str().unwrap())
            .collect();
        assert_eq!(csps.len(), 2, "{path}");
        assert_eq!(csps.first().copied(), Some(up_csp), "{path}");
        assert_eq!(csps.get(1).copied(), Some(s.door_csp.as_str()), "{path}");
        assert_eq!(h.get(header::X_FRAME_OPTIONS).unwrap(), "DENY", "{path}");
    }
}

#[test]
fn rule_a_response_and_request_allow_lists() {
    let dir = tempfile::tempdir().unwrap();
    let s = read_settings(&good_env(dir.path()), None).unwrap().unwrap();
    let vault = Mutex::new(HashMap::new());

    let mut rh = HeaderMap::new();
    rh.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
    rh.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    rh.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    rh.insert(
        HeaderName::from_static("content-security-policy-report-only"),
        HeaderValue::from_static(
            "default-src 'self'; report-uri https://evil.example/r; report-to grp",
        ),
    );
    for drop_name in [
        "refresh",
        "clear-site-data",
        "service-worker-allowed",
        "link",
        "nel",
        "report-to",
        "reporting-endpoints",
        "speculation-rules",
        "server",
        "x-powered-by",
        "access-control-allow-origin",
        "alt-svc",
    ] {
        rh.insert(
            HeaderName::from_static(drop_name),
            HeaderValue::from_static("bad"),
        );
    }
    // Upstream Connection header MUST NOT strip safety headers.
    rh.insert(
        header::CONNECTION,
        HeaderValue::from_static("content-security-policy, x-frame-options, location"),
    );
    assert_eq!(
        sanitize_response_headers(&mut rh, StatusCode::OK, "/x", false, &s, &vault),
        Ok(())
    );
    for drop_name in [
        "refresh",
        "clear-site-data",
        "service-worker-allowed",
        "link",
        "nel",
        "report-to",
        "reporting-endpoints",
        "speculation-rules",
        "server",
        "x-powered-by",
        "access-control-allow-origin",
        "alt-svc",
    ] {
        assert!(rh.get(drop_name).is_none(), "leaked {drop_name}");
    }
    assert_eq!(
        rh.get("content-security-policy-report-only")
            .unwrap()
            .to_str()
            .unwrap(),
        "default-src 'self'"
    );
    assert_eq!(rh.get_all(header::CONTENT_SECURITY_POLICY).iter().count(), 2);
    assert_eq!(rh.get(header::X_FRAME_OPTIONS).unwrap(), "DENY");

    // Request allow list drops cookies, auth, forwarding, x-noevia-*, ws extensions, unknown.
    let mut req_h = HeaderMap::new();
    req_h.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
    req_h.insert(header::COOKIE, HeaderValue::from_static("cowork_session=s1; __Host-fork_door=d1"));
    req_h.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer x"));
    req_h.insert("x-noevia-client-ip", HeaderValue::from_static("1.2.3.4"));
    req_h.insert("x-forwarded-for", HeaderValue::from_static("5.6.7.8"));
    req_h.insert("x-custom-secret", HeaderValue::from_static("nope"));
    req_h.insert("sec-websocket-extensions", HeaderValue::from_static("permessage-deflate"));
    let out = sanitize_request_headers(
        &req_h,
        false,
        &[("t3_session_0123456789ab".into(), Zeroizing::new("t3tok".to_owned()))],
    );
    assert_eq!(out.get(header::HOST).unwrap(), UPSTREAM_HOST);
    assert_eq!(out.get(header::ACCEPT).unwrap(), "application/json");
    assert_eq!(out.get(header::COOKIE).unwrap(), "t3_session_0123456789ab=t3tok");
    assert_eq!(out.get(header::CONNECTION).unwrap(), "keep-alive");
    for absent in [
        "authorization",
        "x-noevia-client-ip",
        "x-forwarded-for",
        "x-custom-secret",
        "sec-websocket-extensions",
    ] {
        assert!(out.get(absent).is_none(), "leaked {absent}");
    }
}

#[test]
fn t3_session_cookie_vault_allows_only_exact_t3_cookies_without_domain() {
    assert!(is_t3_session_cookie_name("t3_session"));
    assert!(is_t3_session_cookie_name("t3_session_0123456789ab"));
    assert!(is_t3_session_cookie_name("t3_session_3773"));
    assert!(is_t3_session_cookie_name("t3_session_3773_abcdef012345"));
    assert!(!is_t3_session_cookie_name("t3_session_BADHEX"));
    assert!(!is_t3_session_cookie_name("cowork_session"));
    assert!(!is_t3_session_cookie_name("__Host-fork_door"));

    let dir = tempfile::tempdir().unwrap();
    let s = read_settings(&good_env(dir.path()), None).unwrap().unwrap();
    let vault = Mutex::new(HashMap::new());
    let mut h = HeaderMap::new();
    h.insert(
        header::SET_COOKIE,
        HeaderValue::from_static("t3_session_0123456789ab=abc123; Path=/; HttpOnly"),
    );
    assert_eq!(
        sanitize_response_headers(&mut h, StatusCode::OK, "/pair", false, &s, &vault),
        Ok(())
    );
    assert!(h.get(header::SET_COOKIE).is_none());
    assert_eq!(
        vault.lock().unwrap().get("t3_session_0123456789ab").unwrap().as_str(),
        "abc123"
    );
    for bad in [
        "t3_session=evil; Domain=.example.test; Path=/",
        "other_cookie=1; Path=/",
        "__Host-fork_door=evil; Path=/; Secure",
    ] {
        let mut bh = HeaderMap::new();
        bh.insert(header::SET_COOKIE, HeaderValue::from_static(bad));
        assert_eq!(
            sanitize_response_headers(&mut bh, StatusCode::OK, "/x", false, &s, &vault),
            Err("set_cookie"),
            "{bad}"
        );
    }
}

#[test]
fn cache_control_immutable_only_for_hashed_t3_build_assets() {
    let dir = tempfile::tempdir().unwrap();
    let s = read_settings(&good_env(dir.path()), None).unwrap().unwrap();
    let vault = Mutex::new(HashMap::new());

    let mut ok = HeaderMap::new();
    ok.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/javascript"));
    ok.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    assert_eq!(
        sanitize_response_headers(
            &mut ok,
            StatusCode::OK,
            "/assets/index-Ab12Cd34.js",
            false,
            &s,
            &vault
        ),
        Ok(())
    );
    assert_eq!(
        ok.get(header::CACHE_CONTROL).unwrap(),
        "private, max-age=31536000, immutable"
    );

    // Subdirs, /api/assets, query strings, .html, HTML CT, and sandboxed files stay no-store.
    for (path, has_query, ct, csp) in [
        ("/assets/sub/index-Ab12Cd34.js", false, "text/javascript", None),
        ("/api/assets/tok/file-Ab12Cd34.png", false, "image/png", None),
        ("/assets/index-Ab12Cd34.js", true, "text/javascript", None),
        ("/assets/index-Ab12Cd34.html", false, "text/html", None),
        ("/assets/index-Ab12Cd34.js", false, "text/html; charset=utf-8", None),
        (
            "/assets/index-Ab12Cd34.svg",
            false,
            "image/svg+xml",
            Some("default-src 'none'; sandbox"),
        ),
        ("/index.html", false, "text/html", None),
    ] {
        let mut h = HeaderMap::new();
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
        h.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
        if let Some(c) = csp {
            h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(c));
        }
        assert_eq!(
            sanitize_response_headers(&mut h, StatusCode::OK, path, has_query, &s, &vault),
            Ok(())
        );
        assert_eq!(h.get(header::CACHE_CONTROL).unwrap(), "no-store", "{path}");
    }
}

#[test]
fn host_normalization_and_odd_host_separation() {
    let dir = tempfile::tempdir().unwrap();
    let s = read_settings(&good_env(dir.path()), None).unwrap().unwrap();
    let mk = |uri: &str, headers: &[(&str, &str)]| {
        let mut b = Request::builder().uri(uri);
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        b.body(Body::empty()).unwrap()
    };

    // Case, trailing dot, default :443 all normalize to Door.
    for h in ["FORK.EXAMPLE.TEST", "fork.example.test.", "fork.example.test:443", "FORK.EXAMPLE.TEST.:443"] {
        assert_eq!(classify_host(&s, &mk("/", &[("host", h)])), HostRoute::Door, "{h}");
    }
    // Internal health checks by address & containers by name stay NotDoor.
    for h in ["noevia.example.test", "127.0.0.1:3000", "web:3000"] {
        assert_eq!(classify_host(&s, &mk("/api/ready", &[("host", h)])), HostRoute::NotDoor, "{h}");
    }
    // Duplicate Host, missing Host + authority, mismatched absolute-form, spoofed X-Forwarded-Host -> Ambiguous.
    let mut dup = Request::builder().uri("/").body(Body::empty()).unwrap();
    dup.headers_mut().append(header::HOST, HeaderValue::from_static("noevia.example.test"));
    dup.headers_mut().append(header::HOST, HeaderValue::from_static("fork.example.test"));
    assert_eq!(classify_host(&s, &dup), HostRoute::Ambiguous);
    assert_eq!(classify_host(&s, &mk("/", &[])), HostRoute::Ambiguous);
    assert_eq!(
        classify_host(
            &s,
            &mk("https://fork.example.test/x", &[("host", "noevia.example.test")])
        ),
        HostRoute::Ambiguous
    );
    assert_eq!(
        classify_host(&s, &mk("https://fork.example.test/x", &[])),
        HostRoute::Ambiguous
    );
    // Any port on door_host maps to Door; container names with `_` stay NotDoor.
    assert_eq!(classify_host(&s, &mk("/", &[("host", "fork.example.test:80")])), HostRoute::Door);
    assert_eq!(classify_host(&s, &mk("/", &[("host", "fork.example.test:8443")])), HostRoute::Door);
    assert_eq!(classify_host(&s, &mk("/api/ready", &[("host", "noevia_web:3000")])), HostRoute::NotDoor);
    let mut multi_xfh = mk("/", &[("host", "noevia.example.test")]);
    multi_xfh
        .headers_mut()
        .append("x-forwarded-host", HeaderValue::from_static("ok.example.test"));
    multi_xfh
        .headers_mut()
        .append("x-forwarded-host", HeaderValue::from_static("fork.example.test."));
    assert_eq!(classify_host(&s, &multi_xfh), HostRoute::Ambiguous);
}

#[test]
fn origin_null_missing_and_duplicate_headers_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = read_settings(&good_env(dir.path()), None).unwrap().unwrap();
    let mut ok = HeaderMap::new();
    ok.insert(header::ORIGIN, HeaderValue::from_static("https://noevia.example.test"));
    ok.insert("sec-fetch-site", HeaderValue::from_static("same-site"));
    assert!(exchange_origin_ok(&ok, &s.main_origin));

    for bad_origin in [None, Some("null"), Some("NULL"), Some("https://evil.example")] {
        let mut h = HeaderMap::new();
        h.insert("sec-fetch-site", HeaderValue::from_static("same-site"));
        if let Some(o) = bad_origin {
            h.insert(header::ORIGIN, HeaderValue::from_str(o).unwrap());
        }
        assert!(!exchange_origin_ok(&h, &s.main_origin), "{bad_origin:?}");
    }
    let mut dup_o = ok.clone();
    dup_o.append(header::ORIGIN, HeaderValue::from_static("https://noevia.example.test"));
    assert!(!exchange_origin_ok(&dup_o, &s.main_origin));

    let mut null_start = HeaderMap::new();
    null_start.insert(header::ORIGIN, HeaderValue::from_static("null"));
    assert!(!start_origin_ok(&null_start, &s));
    assert!(start_origin_ok(&HeaderMap::new(), &s));
    assert_eq!(parse_exchange_form(b"ticket=abc").as_deref().map(String::as_str), Some("abc"));
    assert!(parse_exchange_form(b"ticket=abc&nonce=xyz").is_none());
    assert!(parse_exchange_form(b"ticket=abc&ticket=dup").is_none());

    let mut ws_dup = HeaderMap::new();
    ws_dup.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    ws_dup.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    ws_dup.insert("sec-websocket-version", HeaderValue::from_static("13"));
    ws_dup.append("sec-websocket-key", HeaderValue::from_static("k1"));
    ws_dup.append("sec-websocket-key", HeaderValue::from_static("k2"));
    assert!(!is_ws_handshake(&Method::GET, &ws_dup));

    // ws_origin_ok: accepts exact door_origin (host any case) with absent Sec-Fetch-Site or same-origin,
    // and never trusts Host or X-Forwarded-Host from the request.
    let mut ws_ok = HeaderMap::new();
    ws_ok.insert(header::ORIGIN, HeaderValue::from_static("https://FORK.EXAMPLE.TEST"));
    assert!(ws_origin_ok(&ws_ok, &s.door_origin));
    ws_ok.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
    assert!(ws_origin_ok(&ws_ok, &s.door_origin));

    let mut ws_spoof = HeaderMap::new();
    ws_spoof.insert(header::HOST, HeaderValue::from_static("noevia.example.test"));
    ws_spoof.insert("x-forwarded-host", HeaderValue::from_static("noevia.example.test"));
    ws_spoof.insert(header::ORIGIN, HeaderValue::from_static("https://noevia.example.test"));
    assert!(!ws_origin_ok(&ws_spoof, &s.door_origin));

    // sanitize_request_headers drops content-length/content-encoding/content-type and duplicate
    // sec-websocket-protocol when ws == true.
    let mut ws_hdrs = HeaderMap::new();
    ws_hdrs.insert(header::CONTENT_LENGTH, HeaderValue::from_static("10"));
    ws_hdrs.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    ws_hdrs.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
    ws_hdrs.insert("sec-websocket-key", HeaderValue::from_static("dGhlIHNhbXBsZSBub25jZQ=="));
    ws_hdrs.insert("sec-websocket-version", HeaderValue::from_static("13"));
    ws_hdrs.append("sec-websocket-protocol", HeaderValue::from_static("p1"));
    ws_hdrs.append("sec-websocket-protocol", HeaderValue::from_static("p2"));
    let san = sanitize_request_headers(&ws_hdrs, true, &[]);
    assert!(san.get(header::CONTENT_LENGTH).is_none());
    assert!(san.get(header::CONTENT_ENCODING).is_none());
    assert!(san.get(header::CONTENT_TYPE).is_none());
    assert!(san.get("sec-websocket-protocol").is_none());
}

#[test]
fn canonical_base64url_rejects_unused_trailing_bits() {
    let valid_32 = URL_SAFE_NO_PAD.encode([0u8; 32]);
    assert_eq!(valid_32.len(), 43);
    assert!(decode_canonical_b64url_32(&valid_32).is_some());
    // Last char 'B' sets unused trailing bit on a 32-byte base64url encoding.
    let non_canon_32 = format!("{}B", &valid_32[..42]);
    assert!(decode_canonical_b64url_32(&non_canon_32).is_none());
    assert!(decode_canonical_b64url_32(&format!("{valid_32}=")).is_none());

    let valid_64 = URL_SAFE_NO_PAD.encode([0u8; 64]);
    assert_eq!(valid_64.len(), 86);
    assert!(decode_canonical_b64url_64(&valid_64).is_some());
    let non_canon_64 = format!("{}B", &valid_64[..85]);
    assert!(decode_canonical_b64url_64(&non_canon_64).is_none());
    assert!(decode_canonical_b64url_64(&format!("{valid_64}==")).is_none());
}

#[test]
fn ticket_expires_at_31s_and_accepts_at_29s() {
    let state = State::new();
    let nonce = random_token();
    let nonce_hash = sha256_bytes(nonce.as_str());
    let t0 = 1_766_700_000_000i64;

    let t_ok = state
        .mint_ticket_at("sid".into(), Some(1), "acc".into(), "https://fork.example.test".into(), nonce_hash, t0)
        .unwrap();
    assert!(state
        .consume_ticket_at(t_ok.as_str(), nonce.as_str(), "https://fork.example.test", "acc", t0 + 29_000)
        .is_ok());
    // Replay after consume fails.
    assert_eq!(
        state.consume_ticket_at(t_ok.as_str(), nonce.as_str(), "https://fork.example.test", "acc", t0 + 29_000).err(),
        Some("unknown_or_replayed")
    );

    let nonce2 = random_token();
    let nonce_hash2 = sha256_bytes(nonce2.as_str());
    let t_exp = state
        .mint_ticket_at("sid".into(), Some(1), "acc".into(), "https://fork.example.test".into(), nonce_hash2, t0)
        .unwrap();
    assert_eq!(
        state.consume_ticket_at(t_exp.as_str(), nonce2.as_str(), "https://fork.example.test", "acc", t0 + 31_000).err(),
        Some("expired")
    );
}

/// The pool turns away a connection whose reply said `Connection: close`. The library closes such a connection by
/// itself too, even while the other side keeps the pipe open, so where that header is read changes nothing.
#[tokio::test]
async fn the_library_itself_closes_a_connection_after_connection_close() {
    use http_body_util::BodyExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    for (reply_header, closes) in [("Connection: close\r\n", true), ("", false)] {
        let (client, mut server) = tokio::io::duplex(4096);
        let upstream = egress::spawn_in_context(async move {
            let mut buf = [0u8; 1024];
            assert!(server.read(&mut buf).await.unwrap() > 0);
            let reply = format!("HTTP/1.1 200 OK\r\n{reply_header}Content-Length: 2\r\n\r\nok");
            server.write_all(reply.as_bytes()).await.unwrap();
            server // handed back so the pipe stays open
        });
        let (mut sender, conn) = egress::http1_handshake_io(hyper_util::rt::TokioIo::new(client)).await.unwrap();
        let driver = egress::spawn_in_context(async move { let _ = conn.await; });
        let request = Request::builder().uri("/").header(header::HOST, UPSTREAM_HOST).body(Body::empty()).unwrap();
        let reply = sender.send_request(request).await.unwrap();
        reply.into_body().collect().await.unwrap();
        let _held_open = upstream.await.unwrap();
        let ready = tokio::time::timeout(Duration::from_secs(2), sender.ready()).await;
        assert_eq!(matches!(ready, Ok(Ok(()))), !closes, "{reply_header:?}");
        assert_eq!(sender.is_closed(), closes, "{reply_header:?}");
        driver.abort();
    }
}

#[test]
fn failure_backoff_counts_at_wall_clock_times() {
    let mut b = FailureBackoff::new();
    let t = 1_800_000_000_000_i64;
    for at in [t, t + 1] {
        b.record_failure("k", at);
        assert!(!b.is_blocked("k", at));
    }
    b.record_failure("k", t + 2);
    assert!(b.is_blocked("k", t + 3), "three failures must add up");
    // Quiet for longer than the stale window: the count starts again.
    let later = t + 2 + 1_000 + 300_001;
    assert!(!b.is_blocked("k", later));
    b.record_failure("k", later);
    b.record_failure("k", later + 1);
    assert!(!b.is_blocked("k", later + 1));
}

#[test]
fn failure_backoff_blocks_after_three_failures() {
    let mut b = FailureBackoff::new();
    let t0 = 10_000i64;
    assert!(!b.is_blocked("k", t0));
    b.record_failure("k", t0);
    b.record_failure("k", t0);
    assert!(!b.is_blocked("k", t0));
    b.record_failure("k", t0);
    assert!(b.is_blocked("k", t0 + 500));
    assert!(!b.is_blocked("k", t0 + 1_000));
    b.record_success("k");
    assert!(!b.is_blocked("k", t0 + 1_000));
}

#[test]
fn refuses_sharing_key_or_ssh_endpoint_with_novie_tab() {
    let dir = tempfile::tempdir().unwrap();
    let novie_key = write_file(dir.path(), "novie.key", NOVIE_KEY, 0o400);
    let novie_host = write_file(dir.path(), "novie.host", NOVIE_HOST, 0o444);
    let novie_env = HashMap::from([
        (novie_tab::ENABLE_ENV, "1".into()),
        (novie_tab::ACCOUNT_ENV, "account-1".into()),
        (novie_tab::DOOR_ENV, "novie@127.0.0.1:22".into()),
        (novie_tab::KEY_FILE_ENV, novie_key.clone()),
        (novie_tab::HOST_KEY_FILE_ENV, novie_host),
    ]);
    let novie = novie_tab::Settings::read(|k| novie_env.get(k).cloned())
        .unwrap()
        .unwrap();
    let mut env = good_env(dir.path());
    env.insert(KEY_FILE_ENV, novie_key);
    assert!(read_settings(&env, Some(&novie)).is_err());
    let dir2 = tempfile::tempdir().unwrap();
    let mut env2 = good_env(dir2.path());
    env2.insert(SSH_ENV, "novie@127.0.0.1:22".into());
    assert!(read_settings(&env2, Some(&novie)).is_err());
}

#[test]
fn ssh_arguments_lock_down_every_forwarding_and_shell_feature() {
    let dir = tempfile::tempdir().unwrap();
    let s = read_settings(&good_env(dir.path()), None).unwrap().unwrap();
    let args = s.line.arguments(HOST_ALIAS);
    for required in [
        "-F",
        "none",
        "-T",
        "-a",
        "-x",
        "BatchMode=yes",
        "IdentitiesOnly=yes",
        "IdentityAgent=none",
        "StrictHostKeyChecking=yes",
        "HostKeyAlias=fork-door",
        "ClearAllForwardings=yes",
        "PermitLocalCommand=no",
        "ControlMaster=no",
        "ControlPath=none",
        "GlobalKnownHostsFile=/dev/null",
        "HostKeyAlgorithms=ssh-ed25519",
    ] {
        assert!(args.iter().any(|a| a == required), "missing {required}");
    }
    let dashdash = args.iter().position(|a| a == "--").unwrap();
    assert_eq!(dashdash + 2, args.len());
}

#[test]
fn home_ip_classification_and_ws_frame_guard() {
    assert!(is_home_ip(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    assert!(is_home_ip(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5))));
    assert!(is_home_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20))));
    assert!(is_home_ip(IpAddr::V4(Ipv4Addr::new(172, 16, 0, 9))));
    assert!(is_home_ip(IpAddr::V6(Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 1))));
    assert!(!is_home_ip(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))));
    assert!(!is_home_ip(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10))));

    let mut g = WsFrameGuard::new(16, true, true);
    for b in [0x81, 0x85, 1, 2, 3, 4, b'h', b'e', b'l', b'l', b'o'] {
        g.feed(&[b]).unwrap();
    }
    let mut gb = WsFrameGuard::new(16, true, true);
    assert_eq!(gb.feed(&[0x82, 0x81, 0, 0, 0, 0, 0x42]), Err(FrameError::BinaryFrame));
    let mut go = WsFrameGuard::new(16, true, true);
    assert_eq!(go.feed(&[0x81, 0x91]), Err(FrameError::FrameTooLarge));
}

#[test]
fn relative_redirect_allowed_and_external_redirect_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = read_settings(&good_env(dir.path()), None).unwrap().unwrap();
    let vault = Mutex::new(HashMap::new());
    let mut ok = HeaderMap::new();
    ok.insert(header::LOCATION, HeaderValue::from_static("/workspace/home"));
    assert_eq!(
        sanitize_response_headers(&mut ok, StatusCode::FOUND, "/old", false, &s, &vault),
        Ok(())
    );
    for bad in [
        "https://evil.example/phish",
        "//evil.example/path",
        "/../etc/passwd",
        "javascript:alert(1)",
    ] {
        let mut h = HeaderMap::new();
        h.insert(header::LOCATION, HeaderValue::from_str(bad).unwrap());
        assert_eq!(
            sanitize_response_headers(&mut h, StatusCode::FOUND, "/old", false, &s, &vault),
            Err("bad_redirect"),
            "{bad}"
        );
    }
}

#[test]
fn door_assertion_signing_exact_alphabetical_json_and_retry_clock() {
    use ed25519_dalek::{Signature, Verifier};
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("door.key");
    let pub_b64 = generate_signing_key_file(&key_path).unwrap();
    assert!(decode_canonical_b64url_32(&pub_b64).is_some());
    assert!(generate_signing_key_file(&key_path).is_err());
    assert_eq!(std::fs::metadata(&key_path).unwrap().permissions().mode() & 0o777, 0o400);

    let seed_hex = std::fs::read_to_string(&key_path).unwrap();
    let sk = crate::owner_loop::parse_signing_key_hex(seed_hex.trim()).unwrap();
    let sid = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE";
    let jti = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI";
    let iat = 1_766_700_000i64;
    let assertion = sign_door_assertion(&sk, "noevia-fork", sid, jti, iat).unwrap();
    assert!(assertion.len() <= ASSERTION_MAX_BYTES);
    let (payload_b64, sig_b64) = assertion.split_once('.').unwrap();
    assert!(decode_canonical_b64url_64(sig_b64).is_some());

    // Exact compact alphabetical JSON string of one fixed test assertion (made-up key).
    let decoded_json = String::from_utf8(URL_SAFE_NO_PAD.decode(payload_b64).unwrap()).unwrap();
    assert_eq!(
        decoded_json,
        r#"{"aud":"noevia-fork","exp":1766700020,"iat":1766700000,"jti":"AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI","sid":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE","v":1}"#
    );

    let mut msg = Vec::from(b"noevia-fork-door-v1\n".as_slice());
    msg.extend_from_slice(payload_b64.as_bytes());
    let sig_bytes = decode_canonical_b64url_64(sig_b64).unwrap();
    sk.verifying_key()
        .verify(&msg, &Signature::from_bytes(&sig_bytes))
        .unwrap();

    // Retry clock: 6 s once per 60 s window after 401, then 60 s cooldown (never bypassable).
    let clock = DoorAuthClock::new();
    let t0 = 1_000_000i64;
    assert!(clock.try_acquire(t0));
    clock.record_401(t0);
    assert!(!clock.try_acquire(t0 + 5_999));
    assert!(clock.try_acquire(t0 + 6_000));
    clock.record_success();
    // Even after a success, a flapping 401 within 60 s must wait the full 60 s.
    clock.record_401(t0 + 7_000);
    assert!(!clock.try_acquire(t0 + 13_000));
    assert!(!clock.try_acquire(t0 + 66_999));
    assert!(clock.try_acquire(t0 + 67_000));
}

#[test]
fn with_feature_and_form_action_csp() {
    let dir = tempfile::tempdir().unwrap();
    let s = read_settings(&good_env(dir.path()), None).unwrap().unwrap();
    let base = server_account::Reply {
        status: 200,
        headers: Vec::new(),
        cookies: Vec::new(),
        body: r#"{"flags":{}}"#.into(),
    };
    assert_eq!(with_feature(false, Some(&s), "GET", "/api/features", base.clone()).body, base.body);
    let on = with_feature(true, Some(&s), "GET", "/api/features", base);
    assert!(on.body.contains(r#""continue":{"origin":"https://fork.example.test"}"#));
    assert_eq!(
        reply::csp_with_form_action("https://fork.example.test"),
        reply::CSP.replace("form-action 'self'", "form-action 'self' https://fork.example.test")
    );
    assert!(!reply::csp_with_form_action("https://fork.example.test").contains('*'));
}

#[tokio::test]
async fn watcher_hard_cuts_stalled_reader_stalled_writer_and_hanging_db() {
    // Rule 1 + Point 3: run_guard_loop returns closed_hard_cut under 600 ms even when the DB check
    // hangs, and dropping a REAL CutOnGuardExit (no manual close_and_drain) cuts LiveSet and aborts
    // both stalled reader and stalled writer on exit or panic.
    let dir = tempfile::tempdir().unwrap();
    let settings = read_settings(&good_env(dir.path()), None).unwrap().unwrap();
    let state = Arc::new(State::new());
    let session = DoorSession::new_for_drop_test();
    let stalled_reader = egress::spawn_in_context(async {
        std::future::pending::<()>().await;
    });
    let (tx, _rx_never_drained) = tokio::sync::mpsc::channel::<u8>(1);
    tx.send(1).await.unwrap();
    let stalled_writer = egress::spawn_in_context(async move {
        let _ = tx.send(2).await;
    });
    let _rt = session.live.register_task(stalled_reader.abort_handle()).unwrap();
    let _wt = session.live.register_task(stalled_writer.abort_handle()).unwrap();
    let (_revoke_tx, revoke_rx) = watch::channel(false);
    let started = Instant::now();
    let guard_exit = CutOnGuardExit {
        session: Arc::clone(&session),
        settings,
        state,
        reason: "closed_hard_cut",
    };
    let reason = run_guard_loop(
        Arc::clone(&session.revoked),
        revoke_rx,
        Duration::from_millis(50),
        Duration::from_millis(150),
        identity::now_ms() + 60_000,
        || {
            tokio::task::spawn_blocking(|| {
                std::thread::sleep(Duration::from_secs(10));
                true
            })
        },
    )
    .await;
    assert_eq!(reason, "closed_hard_cut");
    assert!(started.elapsed() < Duration::from_millis(600));
    assert!(!session.live.is_closed());
    // Dropping the real production guard wrapper (no manual close_and_drain) must cut everything.
    drop(guard_exit);
    assert!(session.live.is_closed());
    assert!(session.revoked.load(Ordering::Acquire));
    let r = tokio::time::timeout(Duration::from_millis(600), stalled_reader)
        .await
        .expect("stalled reader was not aborted");
    let w = tokio::time::timeout(Duration::from_millis(600), stalled_writer)
        .await
        .expect("stalled writer was not aborted");
    assert!(r.unwrap_err().is_cancelled());
    assert!(w.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn live_set_refuses_new_work_after_cut_under_same_lock() {
    let live = LiveSet::new(Arc::new(tokio::sync::Semaphore::new(settings::GLOBAL_POOL_MAX_IDLE)));
    let t1 = egress::spawn_in_context(async { std::future::pending::<()>().await });
    let _tok1 = live.register_task(t1.abort_handle()).unwrap();
    let mut stored = false;
    assert_eq!(live.if_open(|| { stored = true; 1 }), Some(1));
    assert!(stored);
    for h in live.close_and_drain() {
        h.abort();
    }
    assert!(live.is_closed());
    assert!(tokio::time::timeout(Duration::from_millis(200), t1).await.unwrap().unwrap_err().is_cancelled());
    // Any task or cookie vault insert trying after cut is refused and immediately aborted.
    let late = egress::spawn_in_context(async { std::future::pending::<()>().await });
    assert!(live.register_task(late.abort_handle()).is_none());
    assert!(tokio::time::timeout(Duration::from_millis(200), late).await.unwrap().unwrap_err().is_cancelled());
    assert_eq!(live.if_open(|| 42), None);
}

#[test]
fn total_counter_cannot_be_evicted_by_10k_ips() {
    let st = State::new();
    // Exhaust all 3 real State total counters BEFORE the 12k-IP flood.
    for _ in 0..RATE_START_TOTAL_PER_MIN { assert!(!st.start_total_limited()); }
    for _ in 0..RATE_EXCHANGE_TOTAL_PER_MIN { assert!(!st.exchange_total_limited()); }
    for _ in 0..settings::RATE_TICKET_OWNER_PER_MIN { assert!(!st.ticket_total_limited()); }
    // Flood 12,000 unique stranger IPs into the shared RateLimiter (exceeds 10k FIFO cap).
    for i in 0..12_000u32 {
        let key = format!("start:198.51.{}.{}", (i / 256) % 256, i % 256);
        let _ = st.rate_limited(&key, 30);
    }
    // None of the total counters may be evicted or reset by the flood.
    assert!(st.start_total_limited());
    assert!(st.exchange_total_limited());
    assert!(st.ticket_total_limited());
}

#[test]
fn signed_out_backoff_cannot_push_out_sign_in_backoff() {
    let st = State::new();
    for _ in 0..BACKOFF_FREE_FAILURES {
        st.record_failure("exchange:198.51.100.1");
    }
    for i in 0..(BACKOFF_MAX_ENTRIES * 2) {
        st.record_signed_out_failure(&format!("signed_out:{i}"));
    }
    assert!(st.backoff_blocked("exchange:198.51.100.1"));
}

#[test]
fn tunnel_client_ip_single_header_only_else_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let base_env = good_env(dir.path());
    let mut env = base_env.clone();
    env.insert(ROUTE_MODE_ENV, "tunnel".into());
    env.insert(TRUSTED_PROXY_ENV, "127.0.0.1".into());
    env.insert(CLIENT_IP_HEADER_ENV, "x-real-ip".into());
    let s = read_settings(&env, None).unwrap().unwrap();
    let proxy: IpAddr = "127.0.0.1".parse().unwrap();

    // Wrong peer refused.
    assert_eq!(check_route_mode(&s, "198.51.100.99".parse().unwrap(), &HeaderMap::new()), None);
    // Absent configured header -> "unknown" (ignores other headers like X-Forwarded-For!).
    let mut other = HeaderMap::new();
    other.insert("x-forwarded-for", HeaderValue::from_static("198.51.100.7"));
    assert_eq!(check_route_mode(&s, proxy, &other).as_deref(), Some("unknown"));
    // Comma-separated list -> "unknown" (no last-hop logic).
    let mut list = HeaderMap::new();
    list.insert("x-real-ip", HeaderValue::from_static("198.51.100.1, 198.51.100.2"));
    assert_eq!(check_route_mode(&s, proxy, &list).as_deref(), Some("unknown"));
    // Duplicate header -> "unknown".
    let mut dup = HeaderMap::new();
    dup.append("x-real-ip", HeaderValue::from_static("198.51.100.1"));
    dup.append("x-real-ip", HeaderValue::from_static("198.51.100.2"));
    assert_eq!(check_route_mode(&s, proxy, &dup).as_deref(), Some("unknown"));
    // Tunnel mode MUST refuse to start without explicit NOEVIA_FORK_DOOR_CLIENT_IP_HEADER.
    let mut env_missing_hdr = base_env.clone();
    env_missing_hdr.insert(ROUTE_MODE_ENV, "tunnel".into());
    env_missing_hdr.insert(TRUSTED_PROXY_ENV, "127.0.0.1".into());
    assert!(read_settings(&env_missing_hdr, None).is_err(), "tunnel without explicit header must fail");

    // Home mode refuses cf-ray, via, x-original-url, x-rewrite-url.
    let home_s = read_settings(&base_env, None).unwrap().unwrap();
    for hdr in ["cf-ray", "via", "x-original-url", "x-rewrite-url"] {
        let mut h = HeaderMap::new();
        h.insert(hdr, HeaderValue::from_static("x"));
        assert_eq!(check_route_mode(&home_s, "127.0.0.1".parse().unwrap(), &h), None, "home must refuse {hdr}");
    }

    // Strict path_is_plain checks: //, ., .., encoded separators/null/percent, >MAX_URI_LEN.
    assert!(path_is_plain("/api/sessions/123"));
    for bad in [
        "no-slash", "/a//b", "/a/./b", "/a/../b", "/a%2eb", "/a%2fb", "/a%5cb", "/a%00b", "/a%25b",
        "/a\\b", "/a\nb",
    ] {
        assert!(!path_is_plain(bad), "path_is_plain must reject {bad:?}");
    }
    assert!(!path_is_plain(&format!("/{}", "a".repeat(MAX_URI_LEN))));

    // HTML down page includes escaped `since`.
    let down = plain_down_response(StatusCode::BAD_GATEWAY, "Down", Some("2026-12-26T00:00:00Z"), false);
    assert_eq!(down.status(), StatusCode::BAD_GATEWAY);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let down_bytes = rt.block_on(axum::body::to_bytes(down.into_body(), 4096)).unwrap();
    assert!(String::from_utf8_lossy(&down_bytes).contains("2026-12-26T00:00:00Z"));

    // Exact single valid header -> that IP.
    let mut ok = HeaderMap::new();
    ok.insert("x-real-ip", HeaderValue::from_static("198.51.100.9"));
    assert_eq!(check_route_mode(&s, proxy, &ok).as_deref(), Some("198.51.100.9"));
}

#[test]
fn headers_from_t3_source_content_encoding_protocol_location_and_all_xfo() {
    let dir = tempfile::tempdir().unwrap();
    let mut env = good_env(dir.path());
    // Enable same-origin frames so a second `X-Frame-Options: DENY` header actually changes the result!
    env.insert(CSP_FRAMES_ENV, "self".into());
    let s = read_settings(&env, None).unwrap().unwrap();
    let vault = std::sync::Mutex::new(HashMap::new());

    // Request: keeps x-t3-orchestration-protocol: 2, drops wrong version & referer.
    let mut req_h = HeaderMap::new();
    req_h.insert("x-t3-orchestration-protocol", HeaderValue::from_static("2"));
    req_h.insert(header::REFERER, HeaderValue::from_static("https://fork.example.test/secret"));
    req_h.insert("sec-fetch-mode", HeaderValue::from_static("cors"));
    req_h.insert("sec-fetch-dest", HeaderValue::from_static("empty"));
    let out = sanitize_request_headers(&req_h, false, &[]);
    assert_eq!(out.get("x-t3-orchestration-protocol").unwrap(), "2");
    assert_eq!(out.get("sec-fetch-mode").unwrap(), "cors");
    assert!(out.get(header::REFERER).is_none());

    let mut bad_proto = HeaderMap::new();
    bad_proto.insert("x-t3-orchestration-protocol", HeaderValue::from_static("99"));
    assert!(sanitize_request_headers(&bad_proto, false, &[]).get("x-t3-orchestration-protocol").is_none());

    // Response: preserves content-encoding, ignores Connection: content-disposition, checks all XFO,
    // drops sec-websocket-* on HTTP responses.
    let mut rh = HeaderMap::new();
    rh.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    rh.insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("attachment; filename=\"a.txt\""));
    rh.insert(header::CONNECTION, HeaderValue::from_static("content-disposition, content-type"));
    rh.insert(header::SEC_WEBSOCKET_ACCEPT, HeaderValue::from_static("should-drop"));
    rh.append(header::X_FRAME_OPTIONS, HeaderValue::from_static("SAMEORIGIN"));
    rh.append(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    assert_eq!(sanitize_response_headers(&mut rh, StatusCode::OK, "/dl", false, &s, &vault), Ok(()));
    assert_eq!(rh.get(header::CONTENT_ENCODING).unwrap(), "gzip");
    assert_eq!(rh.get(header::CONTENT_DISPOSITION).unwrap(), "attachment; filename=\"a.txt\"");
    assert!(rh.get(header::SEC_WEBSOCKET_ACCEPT).is_none());
    assert_eq!(rh.get(header::X_FRAME_OPTIONS).unwrap(), "DENY");

    // Non-3xx Location is checked too!
    let mut bad_loc = HeaderMap::new();
    bad_loc.insert(header::LOCATION, HeaderValue::from_static("https://evil.example/x"));
    assert_eq!(
        sanitize_response_headers(&mut bad_loc, StatusCode::OK, "/x", false, &s, &vault),
        Err("bad_redirect")
    );
}

#[test]
fn http1_only_no_h2_authority_fallback_pinned() {
    let serve_src = include_str!("../serve.rs");
    assert!(serve_src.contains("http1"), "serve.rs must stay HTTP/1.1");
    assert!(!serve_src.contains("http2::Builder"), "HTTP/2 enabled — update classify_host before shipping");
}

#[test]
fn emit_and_verify_assertion_vectors() {
    use ed25519_dalek::{Signature, Verifier};
    let seed_hex = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let sk = crate::owner_loop::parse_signing_key_hex(seed_hex).unwrap();
    let vk = sk.verifying_key();
    let pub_b64 = URL_SAFE_NO_PAD.encode(vk.to_bytes());
    let sid = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE";
    let iat = 1_766_700_000i64;
    let valid_jti = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI";

    // Door's own signing helper reproduces the exact `valid_box` vector.
    let produced = sign_door_assertion(&sk, "noevia-fork", sid, valid_jti, iat).unwrap();
    let (p_b64, s_b64) = produced.split_once('.').unwrap();
    let valid_json = r#"{"aud":"noevia-fork","exp":1766700020,"iat":1766700000,"jti":"AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI","sid":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE","v":1}"#;
    assert_eq!(p_b64, URL_SAFE_NO_PAD.encode(valid_json.as_bytes()));
    let mut msg = Vec::from(ASSERTION_PREFIX);
    msg.extend_from_slice(p_b64.as_bytes());
    let sig_bytes = decode_canonical_b64url_64(s_b64).unwrap();
    vk.verify(&msg, &Signature::from_bytes(&sig_bytes)).unwrap();

    // Negative vectors: wrong_prefix, padded_signature, unused_bits_sid must fail strict verification.
    let mut wrong_prefix_msg = Vec::from(b"wrong-prefix-v1\n".as_slice());
    wrong_prefix_msg.extend_from_slice(p_b64.as_bytes());
    let wrong_prefix_sig = URL_SAFE_NO_PAD.encode(sk.sign(&wrong_prefix_msg).to_bytes());
    assert!(vk
        .verify(&msg, &Signature::from_bytes(&decode_canonical_b64url_64(&wrong_prefix_sig).unwrap()))
        .is_err());
    assert!(decode_canonical_b64url_64(&format!("{s_b64}==")).is_none());
    let bad_sid = format!("{}B", &sid[..42]);
    assert!(decode_canonical_b64url_32(&bad_sid).is_none());
    assert_eq!(sign_door_assertion(&sk, "noevia-fork", &bad_sid, valid_jti, iat).err(), Some("non_canonical_id"));

    println!("ASSERTION_VECTOR_PUBKEY={pub_b64}");
    assert_eq!(pub_b64, "A6EHv_POEL4dcN0Y50vAmWfk1jCbpQ1fHdyGZBJVMbg");
    let expected_vecs = [
        (
            "valid_box",
            ASSERTION_PREFIX,
            valid_json,
            "eyJhdWQiOiJub2V2aWEtZm9yayIsImV4cCI6MTc2NjcwMDAyMCwiaWF0IjoxNzY2NzAwMDAwLCJqdGkiOiJBZ0lDQWdJQ0FnSUNBZ0lDQWdJQ0FnSUNBZ0lDQWdJQ0FnSUNBZ0lDQWdJIiwic2lkIjoiQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRRSIsInYiOjF9",
            "S3QRaa_h2tOx6Mm-3ZNCh3KuLS-g6BurNFjG08swLl58XLWP1QwKvFPvRT-1vsX5acgCadWQhRq3oZOU_fwTCg",
        ),
        (
            "wrong_aud",
            ASSERTION_PREFIX,
            r#"{"aud":"other-box","exp":1766700020,"iat":1766700000,"jti":"AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM","sid":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE","v":1}"#,
            "eyJhdWQiOiJvdGhlci1ib3giLCJleHAiOjE3NjY3MDAwMjAsImlhdCI6MTc2NjcwMDAwMCwianRpIjoiQXdNREF3TURBd01EQXdNREF3TURBd01EQXdNREF3TURBd01EQXdNREF3TSIsInNpZCI6IkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUUiLCJ2IjoxfQ",
            "YQ8KAzMjT8sqAdA1U61VEnZy06kCRU_-hE1tM2g9ufqr8K53wQJHGwQR6jsGs1srnpxk4taPNt2OfV5UyGjgCg",
        ),
        (
            "exp_over_20s",
            ASSERTION_PREFIX,
            r#"{"aud":"noevia-fork","exp":1766700021,"iat":1766700000,"jti":"BAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ","sid":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE","v":1}"#,
            "eyJhdWQiOiJub2V2aWEtZm9yayIsImV4cCI6MTc2NjcwMDAyMSwiaWF0IjoxNzY2NzAwMDAwLCJqdGkiOiJCQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRIiwic2lkIjoiQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRRSIsInYiOjF9",
            "mc-u5k5IPiCD_KDKWqKVNpw4ebpZc4V_pEHgPZ6R7KAe93o3NYV2h7Sh39WviJOUrBmSa2QQ3I1JvGjJWTTbCw",
        ),
        (
            "extra_field",
            ASSERTION_PREFIX,
            r#"{"account":"never-allowed","aud":"noevia-fork","exp":1766700020,"iat":1766700000,"jti":"BQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQU","sid":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE","v":1}"#,
            "eyJhY2NvdW50IjoibmV2ZXItYWxsb3dlZCIsImF1ZCI6Im5vZXZpYS1mb3JrIiwiZXhwIjoxNzY2NzAwMDIwLCJpYXQiOjE3NjY3MDAwMDAsImp0aSI6IkJRVUZCUVVGQlFVRkJRVUZCUVVGQlFVRkJRVUZCUVVGQlFVRkJRVUZCUVUiLCJzaWQiOiJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFIiwidiI6MX0",
            "8i6GhwyHDjdqBilMQOIUHTzJRjXdTahwSXnepQjCM1EMVdYVks-Uzor5V2mowTP3jY6-CyMHzaEF439NJ1etCQ",
        ),
        (
            "wrong_prefix",
            b"wrong-prefix-v1\n".as_slice(),
            valid_json,
            "eyJhdWQiOiJub2V2aWEtZm9yayIsImV4cCI6MTc2NjcwMDAyMCwiaWF0IjoxNzY2NzAwMDAwLCJqdGkiOiJBZ0lDQWdJQ0FnSUNBZ0lDQWdJQ0FnSUNBZ0lDQWdJQ0FnSUNBZ0lDQWdJIiwic2lkIjoiQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRRSIsInYiOjF9",
            "Y0VlMoLS6_bxCWbpw3Gut7DpyWqqft39_2EO_g1WJy86-Dh1CBR8yUzKRVR4-6T2PzC8GAwML8LF7mHSKZrMAA",
        ),
        (
            "unused_bits_sid",
            ASSERTION_PREFIX,
            r#"{"aud":"noevia-fork","exp":1766700020,"iat":1766700000,"jti":"BgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgY","sid":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQB","v":1}"#,
            "eyJhdWQiOiJub2V2aWEtZm9yayIsImV4cCI6MTc2NjcwMDAyMCwiaWF0IjoxNzY2NzAwMDAwLCJqdGkiOiJCZ1lHQmdZR0JnWUdCZ1lHQmdZR0JnWUdCZ1lHQmdZR0JnWUdCZ1lHQmdZIiwic2lkIjoiQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRRUJBUUVCQVFFQkFRQiIsInYiOjF9",
            "6lnSr6dW1wu3S8vBlIre1S-rb2bdPZsozQgEveIlCFaRnm_UCKyK3IRmPf3nNzU5m83R7QIeGlS9iJLRgBbtAA",
        ),
    ];
    for (name, prefix_bytes, payload_json, exp_pb, exp_sb) in expected_vecs {
        let pb = URL_SAFE_NO_PAD.encode(payload_json.as_bytes());
        let mut m = Vec::from(prefix_bytes);
        m.extend_from_slice(pb.as_bytes());
        let sb = URL_SAFE_NO_PAD.encode(sk.sign(&m).to_bytes());
        assert_eq!(pb, exp_pb, "{name} payload_b64url mismatch");
        assert_eq!(sb, exp_sb, "{name} signature_b64url mismatch");
    }
    assert_eq!(
        format!("{s_b64}=="),
        "S3QRaa_h2tOx6Mm-3ZNCh3KuLS-g6BurNFjG08swLl58XLWP1QwKvFPvRT-1vsX5acgCadWQhRq3oZOU_fwTCg=="
    );
}

#[test]
fn desktop_pkce_s256_validation_and_constant_time_verify() {
    // DX1: verifier must be 43..=128 RFC 7636 unreserved chars (>=256 bits entropy).
    let good_verifier = "aB3dE5fG7hI9jK1lM3nO5pQ7rS9tU1vW3xY5zA7bC9d";
    assert_eq!(good_verifier.len(), 43);
    assert!(is_valid_pkce_verifier(good_verifier));
    assert!(is_valid_pkce_verifier(&"A".repeat(128)));
    assert!(is_valid_pkce_verifier("aB3dE5fG7hI9jK1lM3nO5pQ7rS9tU1vW3xY5zA7b._~-"));
    assert!(!is_valid_pkce_verifier(&"A".repeat(42)));
    assert!(!is_valid_pkce_verifier(&"A".repeat(129)));
    assert!(!is_valid_pkce_verifier(""));
    assert!(!is_valid_pkce_verifier("aB3dE5fG7hI9jK1lM3nO5pQ7rS9tU1vW3xY5zA7bC9="));
    assert!(!is_valid_pkce_verifier("aB3dE5fG7hI9jK1lM3nO5pQ7rS9tU1vW3xY5zA7bC9 "));
    assert!(!is_valid_pkce_verifier("aB3dE5fG7hI9jK1lM3nO5pQ7rS9tU1vW3xY5zA7bC9+"));

    let challenge_bytes = sha256_bytes(good_verifier);

    // Wrong verifier fails AND spends the ticket so retrying with the right verifier also fails.
    let st = State::new();
    let t0 = 1_700_000_000_000i64;
    let tk = st
        .mint_desktop_ticket_at(
            "sid-1".into(),
            Some(0),
            "account-1".into(),
            "https://fork.example.test".into(),
            challenge_bytes,
            t0,
        )
        .unwrap();
    let wrong_verifier = "zY9xW7vU5tS3rQ1pO9nM7lK5jI3hG1fE9dC7bA5zY9x";
    assert_eq!(
        st.consume_desktop_ticket_at(
            tk.as_str(),
            wrong_verifier,
            "https://fork.example.test",
            "account-1",
            t0 + 1_000
        )
        .err(),
        Some("mismatch")
    );
    assert_eq!(
        st.consume_desktop_ticket_at(
            tk.as_str(),
            good_verifier,
            "https://fork.example.test",
            "account-1",
            t0 + 1_100
        )
        .err(),
        Some("unknown_or_replayed")
    );
}

#[test]
fn desktop_ticket_ttl_60s_single_use_purpose_and_supersede() {
    let st = State::new();
    let t0 = 1_700_000_000_000i64;
    let verifier = "v1_2345678901234567890123456789012345678901";
    let challenge = sha256_bytes(verifier);

    // 1. Minted ticket is canonical 43-char base64url (256 bits) and accepts at 59 s.
    let tk1 = st
        .mint_desktop_ticket_at(
            "sid-1".into(),
            Some(0),
            "account-1".into(),
            "https://fork.example.test".into(),
            challenge,
            t0,
        )
        .unwrap();
    assert!(decode_canonical_b64url_32(tk1.as_str()).is_some());
    assert_eq!(DESKTOP_TICKET_TTL_MS, 60_000);
    let consumed = st
        .consume_desktop_ticket_at(
            tk1.as_str(),
            verifier,
            "https://fork.example.test",
            "account-1",
            t0 + 59_000,
        )
        .expect("accept at 59 s");
    assert_eq!(consumed.purpose, DESKTOP_TICKET_PURPOSE);
    assert_eq!(
        consumed.ticket_hash,
        sha256_prefixed(DESKTOP_TICKET_HASH_PREFIX, tk1.as_str())
    );
    // Replay rejected immediately.
    assert_eq!(
        st.consume_desktop_ticket_at(
            tk1.as_str(),
            verifier,
            "https://fork.example.test",
            "account-1",
            t0 + 59_001
        )
        .err(),
        Some("unknown_or_replayed")
    );

    // 2. Expired at exactly 60 s and 61 s.
    let tk_exp = st
        .mint_desktop_ticket_at(
            "sid-1".into(),
            Some(0),
            "account-1".into(),
            "https://fork.example.test".into(),
            challenge,
            t0,
        )
        .unwrap();
    assert_eq!(
        st.consume_desktop_ticket_at(
            tk_exp.as_str(),
            verifier,
            "https://fork.example.test",
            "account-1",
            t0 + 60_000
        )
        .err(),
        Some("expired")
    );

    // 3. One outstanding pending ticket: starting a second sign-in invalidates the first.
    let tk_a = st
        .mint_desktop_ticket_at(
            "sid-1".into(),
            Some(0),
            "account-1".into(),
            "https://fork.example.test".into(),
            challenge,
            t0,
        )
        .unwrap();
    let tk_b = st
        .mint_desktop_ticket_at(
            "sid-1".into(),
            Some(0),
            "account-1".into(),
            "https://fork.example.test".into(),
            challenge,
            t0 + 500,
        )
        .unwrap();
    assert_ne!(tk_a.as_str(), tk_b.as_str());
    assert_eq!(
        st.consume_desktop_ticket_at(
            tk_a.as_str(),
            verifier,
            "https://fork.example.test",
            "account-1",
            t0 + 600
        )
        .err(),
        Some("unknown_or_replayed")
    );
    // Second ticket still works!
    assert!(st
        .consume_desktop_ticket_at(
            tk_b.as_str(),
            verifier,
            "https://fork.example.test",
            "account-1",
            t0 + 700
        )
        .is_ok());

    // 4. Wrong owner or wrong origin rejected.
    let tk_own = st
        .mint_desktop_ticket_at(
            "sid-1".into(),
            Some(0),
            "account-1".into(),
            "https://fork.example.test".into(),
            challenge,
            t0,
        )
        .unwrap();
    assert_eq!(
        st.consume_desktop_ticket_at(
            tk_own.as_str(),
            verifier,
            "https://fork.example.test",
            "account-2",
            t0 + 100
        )
        .err(),
        Some("mismatch")
    );

    // 5. Domain separation: browser ticket cannot be consumed as a desktop ticket, nor vice versa.
    let browser_tk = st
        .mint_ticket_at(
            "sid-1".into(),
            Some(0),
            "account-1".into(),
            "https://fork.example.test".into(),
            [3u8; 32],
            t0,
        )
        .unwrap();
    assert!(st
        .consume_desktop_ticket_at(
            browser_tk.as_str(),
            verifier,
            "https://fork.example.test",
            "account-1",
            t0 + 100
        )
        .is_err());

    // 6. Purpose label mismatch inside PendingDesktopTicket must be rejected.
    let tk_bad_purpose = st
        .mint_desktop_ticket_at(
            "sid-1".into(),
            Some(0),
            "account-1".into(),
            "https://fork.example.test".into(),
            challenge,
            t0,
        )
        .unwrap();
    if let Some(p) = st.desktop_ticket.lock().unwrap().as_mut() {
        p.purpose = "wrong-purpose-v0";
    }
    assert_eq!(
        st.consume_desktop_ticket_at(
            tk_bad_purpose.as_str(),
            verifier,
            "https://fork.example.test",
            "account-1",
            t0 + 100
        )
        .err(),
        Some("mismatch")
    );
}

#[test]
fn http_slot_limits_keep_headroom_below_tasks_max() {
    assert_eq!(settings::HTTP_MAX_OPEN, 10);
    assert_eq!(settings::SSE_MAX_OPEN, 4);
    assert!(settings::SSE_MAX_OPEN > 0 && settings::SSE_MAX_OPEN < settings::HTTP_MAX_OPEN);
    assert_eq!(settings::GLOBAL_POOL_MAX_IDLE, 6);
    assert_eq!(settings::HTTP_MAX_QUEUE, 160);
    assert_eq!(settings::HTTP_MAX_ADMITTED, settings::HTTP_MAX_OPEN + settings::HTTP_MAX_QUEUE);
    assert_eq!(settings::HTTP_QUEUE_TIMEOUT, Duration::from_secs(15));
    assert_eq!(settings::WS_MAX_OPEN, 8);
    assert_eq!(settings::TOO_MANY_RETRY_AFTER, "2");
    // At ~4 tasks per SSH session on the remote door slice, max active HTTP + WS + idle stays < 128.
    assert!(
        (settings::HTTP_MAX_OPEN + settings::WS_MAX_OPEN + settings::GLOBAL_POOL_MAX_IDLE) * 4 < 128,
        "HTTP_MAX_OPEN + WS_MAX_OPEN + GLOBAL_POOL_MAX_IDLE must stay well below TasksMax=128"
    );
    let st = State::new();
    assert_eq!(st.http_slots.available_permits(), settings::HTTP_MAX_OPEN);
    assert_eq!(st.http_admitted.available_permits(), settings::HTTP_MAX_ADMITTED);
    assert_eq!(st.sse_slots.available_permits(), settings::SSE_MAX_OPEN);
    assert_eq!(st.global_idle_pool.available_permits(), settings::GLOBAL_POOL_MAX_IDLE);
    assert_eq!(st.ws_slots.available_permits(), settings::WS_MAX_OPEN);
}

#[tokio::test]
async fn global_idle_pool_caps_across_multiple_sessions() {
    let st = Arc::new(State::new());
    let s1 = LiveSet::new(Arc::clone(&st.global_idle_pool));
    let s2 = LiveSet::new(Arc::clone(&st.global_idle_pool));
    let s3 = LiveSet::new(Arc::clone(&st.global_idle_pool));
    let mut _peers = Vec::new();

    for _ in 0..3 {
        let (c, peer) = wire::PooledConn::mock_for_test().await.unwrap();
        assert!(s1.put_idle(c), "s1 should park up to 3 conns");
        _peers.push(peer);
    }
    for _ in 0..3 {
        let (c, peer) = wire::PooledConn::mock_for_test().await.unwrap();
        assert!(s2.put_idle(c), "s2 should park up to 3 conns (total=6)");
        _peers.push(peer);
    }
    assert_eq!(st.global_idle_pool.available_permits(), 0);

    // A 3rd session MUST be refused once GLOBAL_POOL_MAX_IDLE is reached (not 6 * 16 = 96).
    let (extra, extra_peer) = wire::PooledConn::mock_for_test().await.unwrap();
    assert!(!s3.put_idle(extra), "global idle cap must reject 7th idle conn across sessions");
    assert_eq!(st.global_idle_pool.available_permits(), 0);
    drop(extra_peer);

    // Taking one idle conn out of s2 frees its global idle slot immediately.
    let (taken, tok) = s2.take_idle_registered().expect("s2 should yield an idle conn");
    assert_eq!(st.global_idle_pool.available_permits(), 1);
    let (replacement, rep_peer) = wire::PooledConn::mock_for_test().await.unwrap();
    assert!(s3.put_idle(replacement), "s3 should park once global slot frees");
    assert_eq!(st.global_idle_pool.available_permits(), 0);
    _peers.push(rep_peer);
    drop(tok);
    drop(taken);

    // Draining sessions releases all global idle permits cleanly.
    for h in s1.close_and_drain() { h.abort(); }
    assert_eq!(st.global_idle_pool.available_permits(), 3);
    for h in s2.close_and_drain() { h.abort(); }
    assert_eq!(st.global_idle_pool.available_permits(), 5);
    for h in s3.close_and_drain() { h.abort(); }
    assert_eq!(st.global_idle_pool.available_permits(), settings::GLOBAL_POOL_MAX_IDLE);
}

#[tokio::test]
async fn acquire_http_slot_allow_queue_full_timeout_cancel_and_panic_release() {
    let st = Arc::new(State::new());

    // 1. Normal allow acquires one of each permit and releases both on drop.
    let g = acquire_http_slot(&st, Duration::from_millis(50)).await.expect("allow");
    assert_eq!(st.http_slots.available_permits(), settings::HTTP_MAX_OPEN - 1);
    assert_eq!(st.http_admitted.available_permits(), settings::HTTP_MAX_ADMITTED - 1);
    drop(g);
    assert_eq!(st.http_slots.available_permits(), settings::HTTP_MAX_OPEN);
    assert_eq!(st.http_admitted.available_permits(), settings::HTTP_MAX_ADMITTED);

    // 2. Saturated admission queue fails closed immediately with QueueFull (never waits).
    let held_admit = Arc::clone(&st.http_admitted)
        .try_acquire_many_owned(settings::HTTP_MAX_ADMITTED as u32)
        .unwrap();
    let t0 = Instant::now();
    assert!(matches!(
        acquire_http_slot(&st, Duration::from_secs(5)).await,
        Err(HttpSlotReject::QueueFull)
    ));
    assert!(t0.elapsed() < Duration::from_millis(200), "queue full must return immediately");
    drop(held_admit);
    assert_eq!(st.http_admitted.available_permits(), settings::HTTP_MAX_ADMITTED);

    // 3. Active slots busy with queue space: times out with QueueTimeout and frees admission permit.
    let held_active = Arc::clone(&st.http_slots)
        .try_acquire_many_owned(settings::HTTP_MAX_OPEN as u32)
        .unwrap();
    let t1 = Instant::now();
    assert!(matches!(
        acquire_http_slot(&st, Duration::from_millis(40)).await,
        Err(HttpSlotReject::QueueTimeout)
    ));
    assert!(t1.elapsed() >= Duration::from_millis(35));
    assert!(t1.elapsed() < Duration::from_millis(500));
    assert_eq!(st.http_admitted.available_permits(), settings::HTTP_MAX_ADMITTED);
    assert_eq!(st.http_slots.available_permits(), 0);

    // 4. Dropping a queued future mid-wait releases its admission permit immediately.
    let st_w = Arc::clone(&st);
    let waiter = crate::egress::spawn_in_context(async move {
        let _ = acquire_http_slot(&st_w, Duration::from_secs(30)).await;
    });
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(st.http_admitted.available_permits(), settings::HTTP_MAX_ADMITTED - 1);
    waiter.abort();
    let _ = waiter.await;
    assert_eq!(st.http_admitted.available_permits(), settings::HTTP_MAX_ADMITTED);
    drop(held_active);
    assert_eq!(st.http_slots.available_permits(), settings::HTTP_MAX_OPEN);

    // 5. Panic unwinding drops HttpSlotGuard and restores both permits.
    let g_panic = acquire_http_slot(&st, Duration::from_millis(50)).await.expect("allow");
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _owned = g_panic;
        panic!("simulated handler panic");
    }));
    assert!(panicked.is_err());
    assert_eq!(st.http_slots.available_permits(), settings::HTTP_MAX_OPEN);
    assert_eq!(st.http_admitted.available_permits(), settings::HTTP_MAX_ADMITTED);
}
