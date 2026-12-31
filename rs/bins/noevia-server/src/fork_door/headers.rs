//! Source-backed header allow lists, cookie vault
//! classifier, redirect check (every status), CSP preservation, and immutable build-asset policy.

use super::path_is_plain;
use super::settings::{IMMUTABLE_CACHE_CONTROL, MAX_COOKIE_VALUE_LEN, MAX_UPSTREAM_COOKIES, PLAIN_CSP, Settings};
use crate::reply;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use std::collections::HashMap;
use std::sync::Mutex;
use zeroize::Zeroizing;

/// No `referer`, no cookies, no auth/`dpop`/`b3`/`traceparent`,
/// no forwarding headers, no `x-noevia-*`/`x-t3code-*`/`sec-websocket-extensions`.
pub const ALLOWED_REQUEST_HEADERS: &[&str] = &[
    "accept",
    "accept-encoding",
    "accept-language",
    "cache-control",
    "content-encoding",
    "content-length",
    "content-type",
    "if-match",
    "if-modified-since",
    "if-none-match",
    "if-range",
    "if-unmodified-since",
    "range",
    "sec-fetch-dest",
    "sec-fetch-mode",
    "x-t3-orchestration-protocol",
];

/// `content-encoding` preserved for gzip/br/zstd; `sec-websocket-*`
/// intentionally absent on HTTP responses (copied explicitly on WS 101 only).
pub const ALLOWED_RESPONSE_HEADERS: &[&str] = &[
    "accept-ranges",
    "content-disposition",
    "content-encoding",
    "content-length",
    "content-range",
    "content-security-policy",
    "content-security-policy-report-only",
    "content-type",
    "etag",
    "last-modified",
    "location",
    "retry-after",
    "vary",
    "x-content-type-options",
    "x-frame-options",
];

const IMMUTABLE_ASSET_EXTS: &[&str] = &[
    "js", "mjs", "css", "woff2", "woff", "ttf", "otf", "png", "jpg", "jpeg", "webp", "gif", "avif",
    "ico", "svg", "wasm", "json", "map",
];

const NOEVIA_AUTH_COOKIES: &[&str] = &[
    "__host-noevia_session",
    "__host-noevia_csrf",
    "cowork_session",
    "cowork_csrf",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpstreamCookieAction {
    Set { name: String, value: String },
    Clear { name: String },
    Refuse,
}

/// Exact T3 session cookie names (`apps/server/src/auth/utils.ts`).
pub fn is_t3_session_cookie_name(name: &str) -> bool {
    if name == "t3_session" {
        return true;
    }
    let is_hex_lower = |s: &str, len: usize| {
        s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    let is_port = |s: &str| {
        (1..=5).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u16>().is_ok()
    };
    if let Some(rest) = name.strip_prefix("t3_dev_session_") {
        return is_hex_lower(rest, 64);
    }
    if let Some(rest) = name.strip_prefix("t3_session_") {
        if is_hex_lower(rest, 12) || is_port(rest) {
            return true;
        }
        if let Some((port, hash)) = rest.split_once('_') {
            return is_port(port) && is_hex_lower(hash, 12);
        }
    }
    false
}

/// Accepts ONLY exact T3 session cookies WITHOUT `Domain=` (kept in memory, never sent to browser).
pub fn classify_upstream_set_cookie(line: &str) -> UpstreamCookieAction {
    let mut parts = line.split(';');
    let Some(pair) = parts.next().map(str::trim) else { return UpstreamCookieAction::Refuse; };
    let Some((raw_name, raw_val)) = pair.split_once('=') else { return UpstreamCookieAction::Refuse; };
    let name = raw_name.trim();
    if !is_t3_session_cookie_name(name) { return UpstreamCookieAction::Refuse; }
    let val = raw_val.trim();
    let mut cleared = val.is_empty();
    for attr in parts {
        let attr = attr.trim();
        if attr.is_empty() { continue; }
        let (k, v) = attr.split_once('=').map_or((attr, ""), |(k, v)| (k.trim(), v.trim()));
        let key = k.to_ascii_lowercase();
        if key == "domain" { return UpstreamCookieAction::Refuse; }
        if key == "max-age" {
            match v.parse::<i64>() {
                Ok(secs) if secs <= 0 => cleared = true,
                Ok(_) => {}
                Err(_) => return UpstreamCookieAction::Refuse,
            }
        } else if key == "expires" && v.contains("1970") {
            cleared = true;
        }
    }
    if cleared { return UpstreamCookieAction::Clear { name: name.to_owned() }; }
    if val.len() > MAX_COOKIE_VALUE_LEN || !val.bytes().all(|b| (0x21..=0x7e).contains(&b) && b != b';' && b != b',') {
        return UpstreamCookieAction::Refuse;
    }
    UpstreamCookieAction::Set { name: name.to_owned(), value: val.to_owned() }
}

/// Reads a single header via `get_all`; returns `Err(())` if duplicated or non-ASCII/invalid.
pub fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, ()> {
    let mut it = headers.get_all(name).iter();
    let Some(first) = it.next() else { return Ok(None); };
    if it.next().is_some() { return Err(()); }
    let s = first.to_str().map_err(|_| ())?;
    if s.bytes().any(|b| b < 0x20 || b == 0x7f) { return Err(()); }
    Ok(Some(s.trim()))
}

pub fn single_cookie(headers: &HeaderMap, name: &str) -> Result<Option<String>, ()> {
    let mut found: Option<String> = None;
    for raw in headers.get_all(header::COOKIE) {
        let s = raw.to_str().map_err(|_| ())?;
        for part in s.split(';') {
            let Some((k, v)) = part.trim().split_once('=') else { continue; };
            if k.trim() == name {
                if found.is_some() { return Err(()); }
                found = Some(v.trim().to_owned());
            }
        }
    }
    Ok(found)
}

pub fn has_duplicate_noevia_auth_cookie(headers: &HeaderMap) -> bool {
    let mut counts = [0u8; 4];
    for raw in headers.get_all(header::COOKIE) {
        let Ok(s) = raw.to_str() else { return true; };
        for part in s.split(';') {
            let Some((k, _)) = part.trim().split_once('=') else { continue; };
            let kl = k.trim().to_ascii_lowercase();
            for (n, count) in NOEVIA_AUTH_COOKIES.iter().zip(counts.iter_mut()) {
                if kl == *n {
                    *count = count.saturating_add(1);
                    if *count > 1 { return true; }
                }
            }
        }
    }
    false
}

/// Plain single-slash relative redirects only (checked on EVERY status, not just 3xx).
pub fn is_safe_relative_location(loc: &str) -> bool {
    !loc.is_empty()
        && !loc.contains(['\r', '\n', '\\'])
        && loc.starts_with('/')
        && !loc.starts_with("//")
        && !loc.contains("://")
        && path_is_plain(loc.split(['?', '#']).next().unwrap_or(loc))
}

pub fn is_immutable_t3_asset(path: &str, has_query: bool, headers: &HeaderMap) -> bool {
    if has_query { return false; }
    let Some(file_name) = path.strip_prefix("/assets/") else { return false; };
    if file_name.is_empty() || file_name.contains('/') || !path_is_plain(path) { return false; }
    let Some((stem, ext)) = file_name.rsplit_once('.') else { return false; };
    if !IMMUTABLE_ASSET_EXTS.iter().any(|a| a.eq_ignore_ascii_case(ext)) { return false; }
    let Some((prefix, hash)) = stem.rsplit_once('-') else { return false; };
    if prefix.is_empty() || hash.len() != 8
        || !hash.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return false;
    }
    let html_ct = headers.get_all(header::CONTENT_TYPE).iter().any(|v| {
        v.to_str().is_ok_and(|s| {
            let l = s.to_ascii_lowercase();
            l.contains("text/html") || l.contains("application/xhtml")
        })
    });
    if html_ct { return false; }
    let sandbox = headers.get_all(header::CONTENT_SECURITY_POLICY).iter()
        .any(|v| v.to_str().is_ok_and(|s| s.to_ascii_lowercase().contains("sandbox")));
    if sandbox { return false; }
    headers.get_all(header::CACHE_CONTROL).iter()
        .any(|v| v.to_str().is_ok_and(|s| s.split(',').any(|t| t.trim().eq_ignore_ascii_case("immutable"))))
}

pub fn strip_csp_report_directives(value: &str) -> Option<String> {
    let kept: Vec<&str> = value.split(';').map(str::trim).filter(|d| !d.is_empty()).filter(|d| {
        let name = d.split_ascii_whitespace().next().unwrap_or("").to_ascii_lowercase();
        name != "report-uri" && name != "report-to"
    }).collect();
    (!kept.is_empty()).then(|| kept.join("; "))
}

pub fn strictest_x_frame_options(upstream_all: &[&str], allow_same_origin_frames: bool) -> HeaderValue {
    let up_deny = upstream_all.iter().any(|v| v.trim().eq_ignore_ascii_case("deny"));
    if up_deny || !allow_same_origin_frames {
        HeaderValue::from_static("DENY")
    } else {
        HeaderValue::from_static("SAMEORIGIN")
    }
}

/// Preserves every upstream `Content-Security-Policy` verbatim and appends the door's CSP.
pub fn apply_response_security_headers(
    h: &mut HeaderMap,
    csp: &str,
    allow_same_origin_frames: bool,
    cache_control: &'static str,
) {
    let xfos: Vec<String> = h.get_all(header::X_FRAME_OPTIONS).iter()
        .filter_map(|v| v.to_str().ok().map(str::to_owned)).collect();
    let xfo_refs: Vec<&str> = xfos.iter().map(String::as_str).collect();
    h.insert(header::X_FRAME_OPTIONS, strictest_x_frame_options(&xfo_refs, allow_same_origin_frames));
    if let Ok(csp_val) = HeaderValue::from_str(csp) {
        h.append(header::CONTENT_SECURITY_POLICY, csp_val);
    }
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(HeaderName::from_static("cross-origin-opener-policy"), HeaderValue::from_static("same-origin"));
    h.insert(HeaderName::from_static("cross-origin-resource-policy"), HeaderValue::from_static("same-origin"));
    h.insert(HeaderName::from_static("permissions-policy"), HeaderValue::from_static(reply::PERMISSIONS_POLICY));
    h.insert(header::STRICT_TRANSPORT_SECURITY, HeaderValue::from_static(reply::HSTS));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_control));
    h.append(header::VARY, HeaderValue::from_static("Cookie"));
}

pub fn apply_plain_security_headers(h: &mut HeaderMap) {
    apply_response_security_headers(h, PLAIN_CSP, false, "no-store");
}

pub fn sanitize_request_headers(
    h: &HeaderMap,
    ws: bool,
    vaulted_t3_cookies: &[(String, zeroize::Zeroizing<String>)],
) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (name, val) in h {
        let n = name.as_str();
        if !ALLOWED_REQUEST_HEADERS.contains(&n) { continue; }
        if ws && matches!(n, "content-length" | "content-encoding" | "content-type") { continue; }
        // T3 validates exact literal "2" on orchestration GETs (environmentHttp.ts:132-135).
        if n == "x-t3-orchestration-protocol" && val.to_str().ok().map(str::trim) != Some("2") {
            continue;
        }
        out.append(name.clone(), val.clone());
    }
    out.insert(header::HOST, HeaderValue::from_static(super::settings::UPSTREAM_HOST));
    if !vaulted_t3_cookies.is_empty() {
        let joined = zeroize::Zeroizing::new(
            vaulted_t3_cookies.iter().map(|(k, v)| format!("{k}={}", v.as_str())).collect::<Vec<_>>().join("; "),
        );
        if let Ok(mut hv) = HeaderValue::from_str(joined.as_str()) {
            hv.set_sensitive(true);
            out.insert(header::COOKIE, hv);
        }
    }
    if ws {
        out.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
        out.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
        for k in [header::SEC_WEBSOCKET_KEY, header::SEC_WEBSOCKET_VERSION] {
            if let Some(v) = h.get(&k) { out.insert(k, v.clone()); }
        }
        if let Ok(Some(p)) = single_header(h, "sec-websocket-protocol") {
            if let Ok(hv) = HeaderValue::from_str(p) {
                out.insert(header::SEC_WEBSOCKET_PROTOCOL, hv);
            }
        }
    } else {
        out.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
    }
    out
}

/// Strictly allow-listed response filter: ignores `Connection` tokens entirely (never strips
/// `content-disposition`/`content-type`/safety headers), checks `Location` on every status.
pub fn sanitize_response_headers(
    h: &mut HeaderMap,
    status: StatusCode,
    req_path: &str,
    has_query: bool,
    settings: &Settings,
    vault: &Mutex<HashMap<String, Zeroizing<String>>>,
) -> Result<(), &'static str> {
    let set_cookies: Vec<String> = h.get_all(header::SET_COOKIE).iter()
        .map(|v| v.to_str().map(str::to_owned).map_err(|_| "set_cookie"))
        .collect::<Result<Vec<_>, _>>()?;
    if !set_cookies.is_empty() {
        let Ok(mut map) = vault.lock() else { return Err("set_cookie"); };
        for line in set_cookies {
            match classify_upstream_set_cookie(&line) {
                UpstreamCookieAction::Set { name, value } => {
                    if !map.contains_key(&name) && map.len() >= MAX_UPSTREAM_COOKIES {
                        return Err("set_cookie");
                    }
                    map.insert(name, Zeroizing::new(value));
                }
                UpstreamCookieAction::Clear { name } => { map.remove(&name); }
                UpstreamCookieAction::Refuse => return Err("set_cookie"),
            }
        }
        h.remove(header::SET_COOKIE);
    }
    // Check Location on EVERY status (not only 3xx).
    for loc_val in h.get_all(header::LOCATION) {
        let Ok(loc) = loc_val.to_str() else { return Err("bad_redirect"); };
        if !is_safe_relative_location(loc) { return Err("bad_redirect"); }
    }
    let cache_control = if (status == StatusCode::OK || status == StatusCode::NOT_MODIFIED)
        && is_immutable_t3_asset(req_path, has_query, h)
    {
        IMMUTABLE_CACHE_CONTROL
    } else {
        "no-store"
    };
    let mut filtered = HeaderMap::new();
    for (name, val) in h.iter() {
        let n = name.as_str();
        if !ALLOWED_RESPONSE_HEADERS.contains(&n) { continue; }
        if n == "content-security-policy-report-only" {
            if let Ok(s) = val.to_str() {
                if let Some(cleaned) = strip_csp_report_directives(s) {
                    if let Ok(hv) = HeaderValue::from_str(&cleaned) { filtered.append(name.clone(), hv); }
                }
            }
            continue;
        }
        if cache_control == "no-store" && (n == "etag" || n == "last-modified") { continue; }
        filtered.append(name.clone(), val.clone());
    }
    *h = filtered;
    apply_response_security_headers(h, &settings.door_csp, settings.allow_same_origin_frames, cache_control);
    Ok(())
}
