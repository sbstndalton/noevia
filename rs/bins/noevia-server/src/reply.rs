//! The reply shapes Node uses for natively answered requests: the security headers
//! index.cjs sets on every response (HSTS and Permissions-Policy included, #1480), X-Noevia-API on /api/ paths, and http.cjs json().

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Response, StatusCode};

pub const HSTS: &str = "max-age=15552000";
pub const PERMISSIONS_POLICY: &str = "camera=(), microphone=(), geolocation=(), payment=(), usb=(), serial=(), hid=(), midi=(), magnetometer=(), gyroscope=(), accelerometer=()";
/// The same, with the microphone for this app's own pages and nothing framed in them. Only on the page of the one account that may speak to Novie, and only
/// while that is switched on (novie_tab::page_may_hear).
pub const PERMISSIONS_POLICY_HEARS: &str = "camera=(), microphone=(self), geolocation=(), payment=(), usb=(), serial=(), hid=(), midi=(), magnetometer=(), gyroscope=(), accelerometer=()";
pub const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";

/// Returns [`CSP`] with the single exact `door_origin` added to `form-action` so Noevia's handover
/// form can POST to the second address (single place).
/// Chromium also enforces `form-action` on redirect targets after form submission; the door's
/// `POST /_door/exchange` replies `200 OK` with the door's fixed meta-refresh page on `door_origin`.
/// When the fork door is off, this is never called and [`CSP`] is sent byte-for-byte unchanged.
pub fn csp_with_form_action(door_origin: &str) -> String {
    CSP.replace(
        "form-action 'self'",
        &format!("form-action 'self' {door_origin}"),
    )
}

/// Returns `base_csp` with the single exact `allowed_origin` permitted in `frame-src`.
/// Leaves [`CSP`] byte-for-byte unchanged when disabled and never introduces wildcards.
pub fn csp_with_frame_src(base_csp: &str, allowed_origin: &str) -> String {
    let mut found = false;
    let mut directives: Vec<String> = base_csp
        .split(';')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| {
            let mut parts = d.split_whitespace();
            if parts
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("frame-src"))
            {
                found = true;
                let rest: Vec<&str> = parts.collect();
                if rest.contains(&allowed_origin) {
                    d.to_owned()
                } else if matches!(rest.as_slice(), [only] if only.eq_ignore_ascii_case("'none'")) {
                    format!("frame-src 'self' {allowed_origin}")
                } else {
                    format!("{d} {allowed_origin}")
                }
            } else {
                d.to_owned()
            }
        })
        .collect();
    if !found {
        directives.push(format!("frame-src 'self' {allowed_origin}"));
    }
    directives.join("; ")
}

/// index.cjs handleRequestScoped / handleRequest: set before any route answers.
pub fn security_headers(h: &mut HeaderMap, api: bool) {
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    // #1480: the same two headers as index.cjs (six months, no includeSubDomains; features off).
    h.insert(
        header::STRICT_TRANSPORT_SECURITY,
        HeaderValue::from_static(HSTS),
    );
    h.insert(
        "permissions-policy",
        HeaderValue::from_static(PERMISSIONS_POLICY),
    );
    if api {
        h.insert("x-noevia-api", HeaderValue::from_static("1"));
        h.insert(
            "cross-origin-resource-policy",
            HeaderValue::from_static("same-origin"),
        );
    }
}

/// http.cjs json(): Content-Type application/json, Cache-Control no-store.
pub fn json(status: StatusCode, body: &serde_json::Value, api: bool) -> Response<Body> {
    json_text(status, body.to_string(), api)
}

/// [`json`] with the body already serialised, for bodies whose key order must be Node's
/// (`JSON.stringify` keeps insertion order; serde_json's map sorts keys).
pub fn json_text(status: StatusCode, body: String, api: bool) -> Response<Body> {
    let mut res = Response::new(Body::from(body));
    *res.status_mut() = status;
    let h = res.headers_mut();
    security_headers(h, api);
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// A JSON error from the front itself (no Node involved), e.g. the body cap or Node down.
pub fn error(status: StatusCode, message: &str, api: bool) -> Response<Body> {
    json(status, &serde_json::json!({ "error": message }), api)
}

/// code-net-guard.cjs deny(): 403, no body, no detail. The guard runs before index.cjs sets its
/// headers, so these three are the only ones.
pub fn code_net_refused() -> Response<Body> {
    let mut res = Response::new(Body::empty());
    *res.status_mut() = StatusCode::FORBIDDEN;
    let h = res.headers_mut();
    h.insert(header::CONTENT_LENGTH, HeaderValue::from_static("0"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::CONNECTION, HeaderValue::from_static("close"));
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    // #1480: every natively answered reply carries HSTS (six months, never includeSubDomains) and a
    // Permissions-Policy that switches off the features the app never calls, as index.cjs does.
    #[test]
    fn security_headers_carry_hsts_and_permissions_policy() {
        for api in [false, true] {
            let mut h = HeaderMap::new();
            security_headers(&mut h, api);
            assert_eq!(
                h.get("strict-transport-security").map(|v| v.as_bytes()),
                Some(HSTS.as_bytes())
            );
            assert!(!HSTS.contains("includeSubDomains"));
            assert!(HSTS
                .strip_prefix("max-age=")
                .and_then(|n| n.parse::<u64>().ok())
                .is_some_and(|n| n >= 15_552_000));
            assert_eq!(
                h.get("permissions-policy").map(|v| v.as_bytes()),
                Some(PERMISSIONS_POLICY.as_bytes())
            );
            for feature in ["camera", "microphone", "geolocation", "payment", "usb"] {
                assert!(
                    PERMISSIONS_POLICY.contains(&format!("{feature}=()")),
                    "{feature}"
                );
            }
            assert!(
                !PERMISSIONS_POLICY.contains("bluetooth"),
                "bluetooth is not a recognized Permissions-Policy feature"
            );
            assert_eq!(
                h.get("cross-origin-resource-policy")
                    .map(|v| v.as_bytes()),
                api.then_some(b"same-origin".as_slice())
            );
            assert_eq!(
                h.get(header::X_FRAME_OPTIONS).map(|v| v.as_bytes()),
                Some(b"DENY".as_slice())
            );
            assert!(CSP.contains("frame-ancestors 'none'"));
        }
    }

    #[test]
    fn the_page_that_may_hear_differs_in_the_microphone_only() {
        assert_eq!(
            PERMISSIONS_POLICY_HEARS.replace("microphone=(self)", "microphone=()"),
            PERMISSIONS_POLICY
        );
        assert_eq!(PERMISSIONS_POLICY_HEARS.matches("(self)").count(), 1);
    }

    #[test]
    fn csp_with_frame_src_appends_single_exact_origin_without_mutating_base() {
        assert!(!CSP.contains("frame-src"));
        let updated = csp_with_frame_src(CSP, "https://diary.example.test");
        assert_eq!(
            updated,
            format!("{CSP}; frame-src 'self' https://diary.example.test")
        );
        assert!(!updated.contains('*'));

        let merged = csp_with_frame_src(
            "default-src 'self'; frame-src 'self' https://next.example.test",
            "https://diary.example.test",
        );
        assert_eq!(
            merged,
            "default-src 'self'; frame-src 'self' https://next.example.test https://diary.example.test"
        );
        assert_eq!(merged.matches("frame-src").count(), 1);

        let idempotent = csp_with_frame_src(&updated, "https://diary.example.test");
        assert_eq!(idempotent, updated);

        let from_none = csp_with_frame_src(
            "default-src 'self'; frame-src 'none'",
            "https://diary.example.test",
        );
        assert_eq!(
            from_none,
            "default-src 'self'; frame-src 'self' https://diary.example.test"
        );
    }
}
