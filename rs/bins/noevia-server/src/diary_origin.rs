//! Option A separate-origin Diary vault policy (OFF by default; not wired to live routes yet).
//!
//! Enforces browser Same-Origin Policy (SOP) isolation between the native app at `PUBLIC_ORIGIN`
//! and the sealed Diary vault at `NOEVIA_DIARY_ORIGIN`:
//! - Strict canonical HTTPS origin parsing (distinct host from `PUBLIC_ORIGIN`, same-site or
//!   explicitly allowed; rejects path/query/hash/userinfo/wildcard/`null`/non-HTTPS/malformed).
//! - Host-routing classification: `diary_origin` serves ONLY Diary API, page, and static paths
//!   (`404` for everything else); `public_origin` refuses `/api/diary*` and Diary connector API
//!   paths (`403 diary_forbidden`) when this policy is active.
//! - Exact single `Content-Security-Policy` header builder (`frame-ancestors <PUBLIC_ORIGIN>` ONLY
//!   on valid Diary mounts, zero `'unsafe-inline'` scripts, `frame-src 'none'`, `X-Frame-Options`
//!   removed on valid Diary mount, `Cache-Control: no-store`).
//! - Strict mutating-method `Origin` + `Sec-Fetch-Site` enforcement and `__Host-` host-only cookie
//!   isolation invariants (zero `Domain=`, zero cross-origin Diary cookie leakage).

use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method};
use std::collections::HashSet;
use std::fmt;
use std::net::IpAddr;

/// Environment variable enabling the separate Diary origin (unset or empty = OFF by default).
pub const DIARY_ORIGIN_ENV: &str = "NOEVIA_DIARY_ORIGIN";
/// Environment variable holding the canonical app origin allowed to frame the Diary origin.
pub const PUBLIC_ORIGIN_ENV: &str = "PUBLIC_ORIGIN";

/// Prefix required on all cookies emitted by the separate Diary origin.
pub const DIARY_COOKIE_PREFIX: &str = "__Host-noevia_diary_";
/// Host-only session cookie name for the separate Diary origin.
pub const DIARY_SESSION_COOKIE: &str = "__Host-noevia_diary_session";
/// Host-only double-submit CSRF cookie name for the separate Diary origin.
pub const DIARY_CSRF_COOKIE: &str = "__Host-noevia_diary_csrf";

/// Default `Cache-Control` value enforced on Diary-origin responses.
pub const CACHE_CONTROL_NO_STORE: &str = "no-store";
/// Maximum accepted URI path length before failing closed.
pub const MAX_PATH_LEN: usize = 2048;

const MAX_PERCENT_DECODE_PASSES: usize = 8;
const MAX_HOST_LEN: usize = 253;
const MAX_LABEL_LEN: usize = 63;

/// Conservative 2-label public/shared suffixes that must never act as a shared registrable site.
const MULTI_LABEL_PUBLIC_SUFFIXES: &[&str] = &[
    "co.uk",
    "org.uk",
    "gov.uk",
    "ac.uk",
    "me.uk",
    "net.uk",
    "ltd.uk",
    "plc.uk",
    "com.au",
    "net.au",
    "org.au",
    "edu.au",
    "gov.au",
    "co.jp",
    "ne.jp",
    "or.jp",
    "ac.jp",
    "go.jp",
    "co.nz",
    "net.nz",
    "org.nz",
    "govt.nz",
    "com.br",
    "net.br",
    "org.br",
    "co.in",
    "net.in",
    "org.in",
    "co.za",
    "org.za",
    "gov.za",
    "com.mx",
    "com.sg",
    "com.hk",
    "com.tw",
    "co.kr",
    "eu.org",
    "github.io",
    "gitlab.io",
    "pages.dev",
    "workers.dev",
    "vercel.app",
    "netlify.app",
    "herokuapp.com",
    "azurewebsites.net",
    "web.app",
    "firebaseapp.com",
    "cloudfront.net",
    "amazonaws.com",
    "com.cn",
    "co.id",
    "ts.net",
    "tailscale.net",
    "duckdns.org",
    "ngrok.io",
    "trycloudflare.com",
    "onrender.com",
    "fly.dev",
    "appspot.com",
];

const CORS_RESPONSE_HEADERS: &[&str] = &[
    "access-control-allow-origin",
    "access-control-allow-credentials",
    "access-control-allow-headers",
    "access-control-allow-methods",
    "access-control-expose-headers",
    "access-control-max-age",
    "access-control-allow-private-network",
];

/// Structured fail-closed error returned by origin parsing and isolation checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiaryOriginError {
    pub code: &'static str,
    pub message: String,
}

impl DiaryOriginError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for DiaryOriginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for DiaryOriginError {}

/// Canonicalized HTTPS origin (scheme `https`, lowercase DNS hostname, non-default port if any).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedOrigin {
    origin: String,
    host: String,
    hostname: String,
    port: u16,
}

impl ParsedOrigin {
    pub fn origin(&self) -> &str {
        &self.origin
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn hostname(&self) -> &str {
        &self.hostname
    }

    pub const fn port(&self) -> u16 {
        self.port
    }
}

/// Host-routing verdict produced by [`DiaryOriginPolicy::classify_request`] and
/// [`DiaryOriginPolicy::classify_host_path`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiaryOriginDecision {
    /// Allowed Diary API path served on `diary_origin`.
    DiaryApi,
    /// Allowed Diary page path served on `diary_origin` (mountable inside `PUBLIC_ORIGIN`).
    DiaryPage,
    /// Allowed Diary static asset path served on `diary_origin`.
    DiaryStatic,
    /// Non-Diary path requested on `diary_origin` -> `404 not_found`.
    DiaryNotFound,
    /// Non-Diary-API path requested on `public_origin`.
    PublicNonDiary,
    /// Diary API path requested on `public_origin` while `diary_origin` is active -> `403`.
    RefuseDiaryOnPublicOrigin,
    /// Missing, duplicate, or malformed `Host` header -> `400 bad_request`.
    RejectInvalidHost,
    /// Traversal, control character, overlong, or malformed path/query -> `400 bad_request`.
    RejectInvalidPath,
    /// Valid `Host` header that matches neither `diary_origin` nor `public_origin` -> `404`.
    RejectUnknownHost,
}

impl DiaryOriginDecision {
    /// Whether this routing decision permits dispatching the request.
    pub const fn is_allowed(self) -> bool {
        matches!(
            self,
            Self::DiaryApi | Self::DiaryPage | Self::DiaryStatic | Self::PublicNonDiary
        )
    }

    /// HTTP refusal status for rejected decisions (`None` when allowed).
    pub const fn status_code(self) -> Option<axum::http::StatusCode> {
        use axum::http::StatusCode;
        match self {
            Self::DiaryApi | Self::DiaryPage | Self::DiaryStatic | Self::PublicNonDiary => None,
            Self::DiaryNotFound | Self::RejectUnknownHost => Some(StatusCode::NOT_FOUND),
            Self::RefuseDiaryOnPublicOrigin => Some(StatusCode::FORBIDDEN),
            Self::RejectInvalidHost | Self::RejectInvalidPath => Some(StatusCode::BAD_REQUEST),
        }
    }

    /// Stable machine-readable error code for rejected decisions (`None` when allowed).
    pub const fn error_code(self) -> Option<&'static str> {
        match self {
            Self::DiaryApi | Self::DiaryPage | Self::DiaryStatic | Self::PublicNonDiary => None,
            Self::DiaryNotFound | Self::RejectUnknownHost => Some("not_found"),
            Self::RefuseDiaryOnPublicOrigin => Some("diary_forbidden"),
            Self::RejectInvalidHost | Self::RejectInvalidPath => Some("bad_request"),
        }
    }
}

/// Fail-closed policy enforcing Option A separate-origin Diary isolation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiaryOriginPolicy {
    public: ParsedOrigin,
    diary: ParsedOrigin,
    diary_csp: String,
    error_csp: String,
    allowed_cross_site: Vec<String>,
}

impl DiaryOriginPolicy {
    /// Read `NOEVIA_DIARY_ORIGIN` and `PUBLIC_ORIGIN` from the environment.
    ///
    /// Strictly OFF by default: returns `Ok(None)` when `NOEVIA_DIARY_ORIGIN` is unset or empty.
    /// Returns `Err` (fail closed) if `NOEVIA_DIARY_ORIGIN` is set to whitespace or malformed,
    /// or if `PUBLIC_ORIGIN` is missing/invalid when `NOEVIA_DIARY_ORIGIN` is set.
    pub fn from_env() -> Result<Option<Self>, DiaryOriginError> {
        let raw_diary = match std::env::var(DIARY_ORIGIN_ENV) {
            Ok(v) => v,
            Err(std::env::VarError::NotPresent) => return Ok(None),
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err(DiaryOriginError::new(
                    "invalid_diary_origin",
                    format!("{DIARY_ORIGIN_ENV} is not valid UTF-8"),
                ));
            }
        };
        let raw_public = match std::env::var(PUBLIC_ORIGIN_ENV) {
            Ok(v) => v,
            Err(std::env::VarError::NotPresent) => String::new(),
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err(DiaryOriginError::new(
                    "invalid_public_origin",
                    format!("{PUBLIC_ORIGIN_ENV} is not valid UTF-8"),
                ));
            }
        };
        Self::parse(&raw_diary, &raw_public, &[])
    }

    /// Parse and validate `raw_diary` against `raw_public` and an optional explicit list of
    /// allowed cross-site HTTPS origins.
    ///
    /// Returns `Ok(None)` strictly when `raw_diary` is empty (`""`). Whitespace-only or any
    /// non-canonical input fails closed with `Err`.
    pub fn parse(
        raw_diary: &str,
        raw_public: &str,
        allowed_cross_site_origins: &[&str],
    ) -> Result<Option<Self>, DiaryOriginError> {
        if raw_diary.is_empty() {
            return Ok(None);
        }
        let diary = parse_canonical_https_origin(raw_diary, DIARY_ORIGIN_ENV, "invalid_diary_origin")?;
        let public = parse_canonical_https_origin(raw_public, PUBLIC_ORIGIN_ENV, "invalid_public_origin")?;

        if diary.origin == public.origin || diary.hostname == public.hostname {
            return Err(DiaryOriginError::new(
                "diary_origin_not_distinct",
                format!("{DIARY_ORIGIN_ENV} must not share hostname with {PUBLIC_ORIGIN_ENV}"),
            ));
        }

        let mut allowed_cross_site = Vec::with_capacity(allowed_cross_site_origins.len());
        for raw_allowed in allowed_cross_site_origins {
            let parsed = parse_canonical_https_origin(
                raw_allowed,
                "allowed_cross_site_origin",
                "invalid_allowed_origin",
            )?;
            if parsed.hostname == public.hostname {
                return Err(DiaryOriginError::new(
                    "invalid_allowed_origin",
                    "explicitly allowed Diary origin must not share hostname with PUBLIC_ORIGIN",
                ));
            }
            if !allowed_cross_site.contains(&parsed.origin) {
                allowed_cross_site.push(parsed.origin);
            }
        }

        let same_site = is_same_site_host(&diary.hostname, &public.hostname);
        let explicitly_allowed = allowed_cross_site.contains(&diary.origin);
        if !same_site && !explicitly_allowed {
            return Err(DiaryOriginError::new(
                "diary_origin_cross_site_denied",
                format!(
                    "{DIARY_ORIGIN_ENV} ({}) is not same-site with {PUBLIC_ORIGIN_ENV} ({}) and not explicitly allowed",
                    diary.origin, public.origin
                ),
            ));
        }

        let diary_csp = build_diary_csp(&public.origin);
        let error_csp = build_diary_error_csp();
        Ok(Some(Self {
            public,
            diary,
            diary_csp,
            error_csp,
            allowed_cross_site,
        }))
    }

    pub fn public_origin(&self) -> &str {
        &self.public.origin
    }

    pub fn diary_origin(&self) -> &str {
        &self.diary.origin
    }

    pub fn public_host(&self) -> &str {
        &self.public.host
    }

    pub fn diary_host(&self) -> &str {
        &self.diary.host
    }

    pub fn allowed_cross_site_origins(&self) -> &[String] {
        &self.allowed_cross_site
    }

    /// Exact single `Content-Security-Policy` value for valid Diary-origin mounts.
    pub fn diary_csp(&self) -> &str {
        &self.diary_csp
    }

    /// Exact single `Content-Security-Policy` value for error/refusal responses on `diary_origin`.
    pub fn error_csp(&self) -> &str {
        &self.error_csp
    }

    /// `frame-src` directive fragment for the `public_origin` shell mounting `/diary`.
    pub fn public_frame_src_directive(&self) -> String {
        format!("frame-src 'self' {}", self.diary.origin)
    }

    /// Classify a request using its `Host` header map, path, and optional query string.
    pub fn classify_request(
        &self,
        headers: &HeaderMap,
        raw_path: &str,
        raw_query: Option<&str>,
    ) -> DiaryOriginDecision {
        let Ok(Some(raw_host)) = single_header(headers, header::HOST.as_str()) else {
            return DiaryOriginDecision::RejectInvalidHost;
        };
        self.classify_host_path(raw_host, raw_path, raw_query)
    }

    /// Classify a request given a single `Host` header value, path, and optional query string.
    pub fn classify_host_path(
        &self,
        raw_host: &str,
        raw_path: &str,
        raw_query: Option<&str>,
    ) -> DiaryOriginDecision {
        let Ok(req_host) = normalize_request_host(raw_host) else {
            return DiaryOriginDecision::RejectInvalidHost;
        };
        if let Some(q) = raw_query {
            if has_control_or_newline(q) {
                return DiaryOriginDecision::RejectInvalidPath;
            }
        }

        let is_diary_host = req_host == self.diary.host;
        let is_public_host = req_host == self.public.host;
        if !is_diary_host && !is_public_host {
            return DiaryOriginDecision::RejectUnknownHost;
        }
        if raw_path.len() > MAX_PATH_LEN {
            return DiaryOriginDecision::RejectInvalidPath;
        }

        // On `public_origin`, refuse Diary API paths even in uppercase or percent-encoded forms.
        if is_public_host && is_diary_api_target_any_form(raw_path) {
            return DiaryOriginDecision::RefuseDiaryOnPublicOrigin;
        }

        if !is_clean_request_path(raw_path) {
            return DiaryOriginDecision::RejectInvalidPath;
        }

        if is_public_host {
            return DiaryOriginDecision::PublicNonDiary;
        }

        if is_diary_api_path_canonical(raw_path) {
            DiaryOriginDecision::DiaryApi
        } else if is_diary_page_path(raw_path) {
            DiaryOriginDecision::DiaryPage
        } else if is_diary_static_path(raw_path) {
            DiaryOriginDecision::DiaryStatic
        } else {
            DiaryOriginDecision::DiaryNotFound
        }
    }

    /// Enforce strict single-CSP, framing, no-store, and anti-CORS headers on valid Diary responses.
    ///
    /// Removes any pre-existing `Content-Security-Policy`, `Content-Security-Policy-Report-Only`,
    /// `X-Frame-Options`, and `Access-Control-Allow-*` headers before writing the canonical set.
    pub fn apply_diary_response_headers(&self, headers: &mut HeaderMap) {
        apply_diary_headers_inner(headers, &self.diary_csp, None);
    }

    /// Enforce strict single-CSP (`frame-ancestors 'none'`), `X-Frame-Options: DENY`, no-store,
    /// and anti-CORS headers on Diary-origin error/refusal responses.
    pub fn apply_diary_error_headers(&self, headers: &mut HeaderMap) {
        apply_diary_headers_inner(headers, &self.error_csp, Some("DENY"));
    }

    /// Enforce strict `Origin` and `Sec-Fetch-Site` invariants on mutating methods on `diary_origin`.
    ///
    /// Fails closed unless:
    /// - `method` is a safe read method (`GET` or `HEAD`), OR
    /// - single `Origin` header equals exact `self.diary_origin()`, AND
    /// - single `Sec-Fetch-Site` header equals `"same-origin"`.
    pub fn check_mutating_request(
        &self,
        method: &Method,
        headers: &HeaderMap,
    ) -> Result<(), DiaryOriginError> {
        if !is_mutating_method(method) {
            return Ok(());
        }
        let origin = single_header(headers, header::ORIGIN.as_str()).map_err(|_| {
            DiaryOriginError::new("origin_invalid", "Origin header must be single valid UTF-8")
        })?;
        match origin {
            Some(val) if val == self.diary.origin => {}
            Some(val) if val.eq_ignore_ascii_case("null") => {
                return Err(DiaryOriginError::new(
                    "origin_null",
                    "Origin: null is forbidden on Diary mutations",
                ));
            }
            Some(_) => {
                return Err(DiaryOriginError::new(
                    "origin_mismatch",
                    "Origin does not match NOEVIA_DIARY_ORIGIN",
                ));
            }
            None => {
                return Err(DiaryOriginError::new(
                    "origin_missing",
                    "Origin header is required on Diary mutations",
                ));
            }
        }

        let fetch_site = single_header(headers, "sec-fetch-site").map_err(|_| {
            DiaryOriginError::new(
                "sec_fetch_site_invalid",
                "Sec-Fetch-Site header must be single valid UTF-8",
            )
        })?;
        match fetch_site {
            Some("same-origin") => Ok(()),
            Some(_) => Err(DiaryOriginError::new(
                "sec_fetch_site_denied",
                "Sec-Fetch-Site must be same-origin on Diary mutations",
            )),
            None => Err(DiaryOriginError::new(
                "sec_fetch_site_missing",
                "Sec-Fetch-Site header is required on Diary mutations",
            )),
        }
    }

    /// Enforce method, `Origin`, and `Sec-Fetch-Site` isolation for a classified `diary_origin` request.
    pub fn check_diary_request(
        &self,
        method: &Method,
        decision: DiaryOriginDecision,
        headers: &HeaderMap,
    ) -> Result<(), DiaryOriginError> {
        if is_mutating_method(method) {
            if matches!(decision, DiaryOriginDecision::DiaryStatic) {
                return Err(DiaryOriginError::new(
                    "method_not_allowed",
                    "mutating methods are forbidden on Diary static assets",
                ));
            }
            return self.check_mutating_request(method, headers);
        }

        // Safe reads (GET / HEAD): never accept mismatched Origin.
        let origin = single_header(headers, header::ORIGIN.as_str()).map_err(|_| {
            DiaryOriginError::new("origin_invalid", "Origin header must be single valid UTF-8")
        })?;
        if let Some(val) = origin {
            if val != self.diary.origin {
                return Err(DiaryOriginError::new(
                    "origin_mismatch",
                    "Origin does not match NOEVIA_DIARY_ORIGIN",
                ));
            }
        }

        let fetch_site = single_header(headers, "sec-fetch-site").map_err(|_| {
            DiaryOriginError::new(
                "sec_fetch_site_invalid",
                "Sec-Fetch-Site header must be single valid UTF-8",
            )
        })?;

        match decision {
            DiaryOriginDecision::DiaryApi => match fetch_site {
                Some("same-origin") => Ok(()),
                Some(_) => Err(DiaryOriginError::new(
                    "sec_fetch_site_denied",
                    "Diary API reads require Sec-Fetch-Site: same-origin",
                )),
                None => Err(DiaryOriginError::new(
                    "sec_fetch_site_missing",
                    "Diary API reads require Sec-Fetch-Site: same-origin",
                )),
            },
            DiaryOriginDecision::DiaryPage => {
                let fetch_dest = single_header(headers, "sec-fetch-dest").map_err(|_| {
                    DiaryOriginError::new(
                        "sec_fetch_dest_invalid",
                        "Sec-Fetch-Dest header must be single valid UTF-8",
                    )
                })?;
                match (fetch_site, fetch_dest) {
                    (Some("same-origin"), _) => Ok(()),
                    (Some("same-site"), Some("iframe")) => Ok(()),
                    (Some("none"), Some("document")) => Ok(()),
                    (None, _) => Err(DiaryOriginError::new(
                        "sec_fetch_site_missing",
                        "Sec-Fetch-Site is required on Diary page loads",
                    )),
                    _ => Err(DiaryOriginError::new(
                        "sec_fetch_site_denied",
                        "Diary page load denied by fetch metadata",
                    )),
                }
            }
            DiaryOriginDecision::DiaryStatic => match fetch_site {
                Some("same-origin") | None => Ok(()),
                Some(_) => Err(DiaryOriginError::new(
                    "sec_fetch_site_denied",
                    "Diary static assets forbid cross-origin fetch metadata",
                )),
            },
            _ => Err(DiaryOriginError::new(
                "route_denied",
                "request is not an allowed Diary-origin route",
            )),
        }
    }

    /// Validate a single `Set-Cookie` header value emitted by `diary_origin`.
    ///
    /// Enforces:
    /// - valid ASCII/non-CTL cookie syntax,
    /// - `__Host-` prefix (host-only browser binding),
    /// - `Secure` attribute present,
    /// - exact `Path=/` attribute present,
    /// - zero `Domain=` attribute (any case, empty or populated),
    /// - `SameSite=Lax` or `SameSite=Strict` (never `SameSite=None`, never missing),
    /// - no duplicate cookie attribute keys,
    /// - `HttpOnly` required when `require_http_only` is `true`.
    pub fn validate_diary_set_cookie(
        &self,
        raw_cookie: &str,
        require_http_only: bool,
    ) -> Result<(), DiaryOriginError> {
        if raw_cookie.is_empty() || has_control_or_newline(raw_cookie) {
            return Err(DiaryOriginError::new(
                "cookie_invalid",
                "Set-Cookie must be non-empty without control characters",
            ));
        }

        let mut parts = raw_cookie.split(';');
        let Some(name_value) = parts.next() else {
            return Err(DiaryOriginError::new("cookie_invalid", "missing cookie pair"));
        };
        let Some((name_raw, value_raw)) = name_value.split_once('=') else {
            return Err(DiaryOriginError::new(
                "cookie_invalid",
                "cookie pair must contain '='",
            ));
        };
        let name = name_raw.trim();
        let value = value_raw.trim();
        if !name.starts_with("__Host-") || !is_valid_cookie_name(name) {
            return Err(DiaryOriginError::new(
                "cookie_not_host_only",
                "Diary cookie must use the __Host- prefix with a valid token name",
            ));
        }

        let mut seen_attrs = HashSet::new();
        let mut has_secure = false;
        let mut has_http_only = false;
        let mut path_val: Option<&str> = None;
        let mut same_site_val: Option<String> = None;
        let mut is_clearing = false;

        for attr_raw in parts {
            let attr = attr_raw.trim();
            if attr.is_empty() {
                return Err(DiaryOriginError::new(
                    "cookie_invalid",
                    "Set-Cookie contains an empty attribute segment",
                ));
            }
            let (k_raw, v_opt) = match attr.split_once('=') {
                Some((k, v)) => (k.trim(), Some(v.trim())),
                None => (attr, None),
            };
            let k = k_raw.to_ascii_lowercase();
            if !seen_attrs.insert(k.clone()) {
                return Err(DiaryOriginError::new(
                    "cookie_duplicate_attr",
                    format!("duplicate cookie attribute: {k}"),
                ));
            }
            match k.as_str() {
                "domain" => {
                    return Err(DiaryOriginError::new(
                        "cookie_domain_forbidden",
                        "Domain attribute is strictly forbidden on Diary cookies",
                    ));
                }
                "secure" => {
                    if v_opt.is_some() {
                        return Err(DiaryOriginError::new(
                            "cookie_invalid",
                            "Secure attribute must not carry a value",
                        ));
                    }
                    has_secure = true;
                }
                "httponly" => {
                    if v_opt.is_some() {
                        return Err(DiaryOriginError::new(
                            "cookie_invalid",
                            "HttpOnly attribute must not carry a value",
                        ));
                    }
                    has_http_only = true;
                }
                "path" => {
                    let Some(v) = v_opt else {
                        return Err(DiaryOriginError::new(
                            "cookie_invalid",
                            "Path attribute must have a value",
                        ));
                    };
                    path_val = Some(v);
                }
                "samesite" => {
                    let Some(v) = v_opt else {
                        return Err(DiaryOriginError::new(
                            "cookie_invalid",
                            "SameSite attribute must have a value",
                        ));
                    };
                    same_site_val = Some(v.to_ascii_lowercase());
                }
                "max-age" => {
                    let Some(v) = v_opt else {
                        return Err(DiaryOriginError::new(
                            "cookie_invalid",
                            "Max-Age attribute must have a value",
                        ));
                    };
                    if v == "0" {
                        is_clearing = true;
                    }
                }
                _ => {}
            }
        }

        if value.is_empty() && !is_clearing {
            return Err(DiaryOriginError::new(
                "cookie_invalid",
                "empty Diary cookie value is allowed only when clearing with Max-Age=0",
            ));
        }
        if !value.is_empty() && !is_valid_cookie_value(value) {
            return Err(DiaryOriginError::new(
                "cookie_invalid",
                "Diary cookie value contains invalid characters",
            ));
        }
        if !has_secure {
            return Err(DiaryOriginError::new(
                "cookie_missing_secure",
                "Diary cookie must set Secure",
            ));
        }
        if path_val != Some("/") {
            return Err(DiaryOriginError::new(
                "cookie_bad_path",
                "Diary cookie must set exact Path=/",
            ));
        }
        match same_site_val.as_deref() {
            Some("lax") | Some("strict") => {}
            Some("none") => {
                return Err(DiaryOriginError::new(
                    "cookie_samesite_none_forbidden",
                    "SameSite=None is forbidden on Diary cookies",
                ));
            }
            Some(_) => {
                return Err(DiaryOriginError::new(
                    "cookie_bad_samesite",
                    "SameSite must be Lax or Strict on Diary cookies",
                ));
            }
            None => {
                return Err(DiaryOriginError::new(
                    "cookie_missing_samesite",
                    "Diary cookie must explicitly set SameSite=Lax or SameSite=Strict",
                ));
            }
        }
        if require_http_only && !has_http_only {
            return Err(DiaryOriginError::new(
                "cookie_missing_httponly",
                "Diary cookie must set HttpOnly",
            ));
        }
        Ok(())
    }

    /// Validate all `Set-Cookie` headers on a `diary_origin` response.
    ///
    /// Every cookie must carry `DIARY_COOKIE_PREFIX` (`__Host-noevia_diary_`) and satisfy
    /// [`Self::validate_diary_set_cookie`]. Only [`DIARY_CSRF_COOKIE`] may omit `HttpOnly`.
    pub fn validate_diary_response_cookies(
        &self,
        headers: &HeaderMap,
    ) -> Result<(), DiaryOriginError> {
        for raw_val in headers.get_all(header::SET_COOKIE) {
            let s = raw_val.to_str().map_err(|_| {
                DiaryOriginError::new(
                    "cookie_invalid",
                    "Set-Cookie header is not valid UTF-8",
                )
            })?;
            let name = s
                .split_once('=')
                .map(|(n, _)| n.trim())
                .unwrap_or("");
            if !name.starts_with(DIARY_COOKIE_PREFIX) {
                return Err(DiaryOriginError::new(
                    "cookie_wrong_scope",
                    "diary_origin must only emit cookies prefixed with __Host-noevia_diary_",
                ));
            }
            let require_http_only = name != DIARY_CSRF_COOKIE;
            self.validate_diary_set_cookie(s, require_http_only)?;
        }
        Ok(())
    }

    /// Verify that a `public_origin` response leaks no Diary cookies and sets no `Domain=`
    /// attribute covering `diary_origin` (preventing parent-domain cookie tossing / fixation).
    pub fn validate_public_response_no_diary_cookie_leak(
        &self,
        headers: &HeaderMap,
    ) -> Result<(), DiaryOriginError> {
        for raw_val in headers.get_all(header::SET_COOKIE) {
            let s = raw_val.to_str().map_err(|_| {
                DiaryOriginError::new(
                    "cookie_invalid",
                    "Set-Cookie header is not valid UTF-8",
                )
            })?;
            if has_control_or_newline(s) {
                return Err(DiaryOriginError::new(
                    "cookie_invalid",
                    "Set-Cookie header contains control characters",
                ));
            }
            let mut parts = s.split(';');
            let Some((name_raw, _)) = parts.next().and_then(|nv| nv.split_once('=')) else {
                return Err(DiaryOriginError::new(
                    "cookie_invalid",
                    "Set-Cookie header missing name=value pair",
                ));
            };
            let name = name_raw.trim();
            if name.starts_with(DIARY_COOKIE_PREFIX) {
                return Err(DiaryOriginError::new(
                    "public_cookie_diary_leak",
                    "public_origin must never emit a __Host-noevia_diary_ cookie",
                ));
            }
            for attr_raw in parts {
                let attr = attr_raw.trim();
                if let Some((k_raw, v_raw)) = attr.split_once('=') {
                    if k_raw.trim().eq_ignore_ascii_case("domain") {
                        let domain = v_raw
                            .trim()
                            .trim_start_matches('.')
                            .trim_end_matches('.')
                            .to_ascii_lowercase();
                        if domain.is_empty() || domain_covers_host(&domain, &self.diary.hostname) {
                            return Err(DiaryOriginError::new(
                                "public_cookie_covers_diary",
                                "public_origin Set-Cookie Domain covers NOEVIA_DIARY_ORIGIN",
                            ));
                        }
                    }
                } else if attr.eq_ignore_ascii_case("domain") {
                    return Err(DiaryOriginError::new(
                        "cookie_invalid",
                        "Set-Cookie Domain attribute missing value",
                    ));
                }
            }
        }
        Ok(())
    }

    /// Build and self-verify a host-only `Set-Cookie` value for `diary_origin`.
    pub fn format_diary_cookie(
        &self,
        name: &str,
        value: &str,
        http_only: bool,
        same_site: &str,
        max_age: Option<u64>,
    ) -> Result<String, DiaryOriginError> {
        if !name.starts_with(DIARY_COOKIE_PREFIX) || !is_valid_cookie_name(name) {
            return Err(DiaryOriginError::new(
                "cookie_wrong_scope",
                "Diary cookie name must start with __Host-noevia_diary_",
            ));
        }
        if value.is_empty() {
            if max_age != Some(0) {
                return Err(DiaryOriginError::new(
                    "cookie_invalid",
                    "empty Diary cookie value is allowed only when clearing with Max-Age=0",
                ));
            }
        } else if !is_valid_cookie_value(value) {
            return Err(DiaryOriginError::new(
                "cookie_invalid",
                "Diary cookie value contains invalid characters",
            ));
        }
        let ss = match same_site {
            "Lax" | "lax" => "Lax",
            "Strict" | "strict" => "Strict",
            _ => {
                return Err(DiaryOriginError::new(
                    "cookie_bad_samesite",
                    "SameSite must be Lax or Strict on Diary cookies",
                ));
            }
        };
        let mut out = format!("{name}={value}; Path=/; Secure; SameSite={ss}");
        if http_only {
            out.push_str("; HttpOnly");
        }
        if let Some(secs) = max_age {
            out.push_str(&format!("; Max-Age={secs}"));
        }
        self.validate_diary_set_cookie(&out, http_only)?;
        Ok(out)
    }
}

/// Safe methods (`GET`, `HEAD`) are read-only; everything else is treated as mutating (fail-closed).
pub const fn is_mutating_method(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD)
}

/// Conservative same-site check over canonical lowercase DNS hostnames.
///
/// Rejects raw IP literals, single-label hosts, and distinct tenants under known multi-label
/// public or shared hosting suffixes (such as `co.uk`, `github.io`, `pages.dev`, `ts.net`).
pub fn is_same_site_host(host_a: &str, host_b: &str) -> bool {
    match (registrable_domain(host_a), registrable_domain(host_b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn registrable_domain(hostname: &str) -> Option<String> {
    let lower = hostname.to_ascii_lowercase();
    if lower.parse::<IpAddr>().is_ok() || lower.starts_with('[') || lower.ends_with(']') {
        return None;
    }
    let labels: Vec<&str> = lower.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
        return None;
    }
    let n = labels.len();
    let tail2 = format!(
        "{}.{}",
        labels.get(n.saturating_sub(2))?,
        labels.get(n.saturating_sub(1))?
    );
    if MULTI_LABEL_PUBLIC_SUFFIXES.contains(&tail2.as_str()) {
        if n < 3 {
            return None;
        }
        Some(format!("{}.{}", labels.get(n.saturating_sub(3))?, tail2))
    } else {
        Some(tail2)
    }
}

fn domain_covers_host(domain: &str, target_host: &str) -> bool {
    if domain == target_host {
        return true;
    }
    let suffix = format!(".{domain}");
    target_host.ends_with(&suffix)
}

fn build_diary_csp(public_origin: &str) -> String {
    format!(
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; \
media-src 'self' blob:; worker-src 'self'; frame-src 'none'; \
frame-ancestors {public_origin}; object-src 'none'; base-uri 'self'; form-action 'self'"
    )
}

fn build_diary_error_csp() -> String {
    "default-src 'none'; script-src 'none'; style-src 'none'; img-src 'none'; \
connect-src 'none'; frame-src 'none'; frame-ancestors 'none'; object-src 'none'; \
base-uri 'none'; form-action 'none'"
        .to_owned()
}

fn apply_diary_headers_inner(headers: &mut HeaderMap, csp: &str, xfo: Option<&'static str>) {
    headers.remove(header::CONTENT_SECURITY_POLICY);
    headers.remove(HeaderName::from_static("content-security-policy-report-only"));
    headers.remove(header::X_FRAME_OPTIONS);
    for name in CORS_RESPONSE_HEADERS {
        headers.remove(HeaderName::from_static(name));
    }
    if let Ok(csp_hv) = HeaderValue::from_str(csp) {
        headers.insert(header::CONTENT_SECURITY_POLICY, csp_hv);
    }
    if let Some(val) = xfo {
        headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static(val));
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static(crate::reply::PERMISSIONS_POLICY),
    );
    headers.insert(
        header::STRICT_TRANSPORT_SECURITY,
        HeaderValue::from_static(crate::reply::HSTS),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_CONTROL_NO_STORE),
    );
    headers.insert(header::VARY, HeaderValue::from_static("Cookie"));
}

fn parse_canonical_https_origin(
    raw: &str,
    label: &str,
    code: &'static str,
) -> Result<ParsedOrigin, DiaryOriginError> {
    if raw.is_empty() {
        return Err(DiaryOriginError::new(
            code,
            format!("{label} must not be empty"),
        ));
    }
    if has_control_or_newline(raw) || raw.chars().any(char::is_whitespace) {
        return Err(DiaryOriginError::new(
            code,
            format!("{label} must not contain whitespace or control characters"),
        ));
    }
    if raw.eq_ignore_ascii_case("null") {
        return Err(DiaryOriginError::new(
            code,
            format!("{label} must not be 'null'"),
        ));
    }
    let lower = raw.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("https://") else {
        return Err(DiaryOriginError::new(
            code,
            format!("{label} must use https://"),
        ));
    };
    if rest.is_empty()
        || rest.contains(['/', '?', '#', '@', '\\', '*', '%', '[', ']'])
        || rest.eq_ignore_ascii_case("null")
    {
        return Err(DiaryOriginError::new(
            code,
            format!("{label} must be exact https://hostname[:port] with no path/query/hash/userinfo/wildcard"),
        ));
    }
    let (hostname, port) = parse_dns_host_port(rest, 443).map_err(|msg| {
        DiaryOriginError::new(code, format!("{label}: {msg}"))
    })?;
    if hostname.parse::<IpAddr>().is_ok()
        || hostname
            .rsplit('.')
            .next()
            .is_some_and(|tld| !tld.is_empty() && tld.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(DiaryOriginError::new(
            code,
            format!("{label} must use a DNS hostname, not a raw or numeric IP literal"),
        ));
    }
    let host = if port == 443 {
        hostname.clone()
    } else {
        format!("{hostname}:{port}")
    };
    let origin = format!("https://{host}");
    Ok(ParsedOrigin {
        origin,
        host,
        hostname,
        port,
    })
}

fn normalize_request_host(raw: &str) -> Result<String, ()> {
    if raw.is_empty() || has_control_or_newline(raw) || raw.chars().any(char::is_whitespace) {
        return Err(());
    }
    let lower = raw.to_ascii_lowercase();
    if lower.contains(['/', '?', '#', '@', '\\', '*', '%', '[', ']']) {
        return Err(());
    }
    let (hostname, port) = parse_dns_host_port(&lower, 443).map_err(|_| ())?;
    if port == 443 {
        Ok(hostname)
    } else {
        Ok(format!("{hostname}:{port}"))
    }
}

fn parse_dns_host_port(raw_host_port: &str, default_port: u16) -> Result<(String, u16), &'static str> {
    let (hostname, port) = match raw_host_port.rsplit_once(':') {
        Some((h, p)) => {
            if p.is_empty() || p.starts_with('0') || !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err("invalid port");
            }
            let parsed_port: u16 = p.parse().map_err(|_| "port out of range")?;
            if parsed_port == 0 {
                return Err("port must be nonzero");
            }
            (h, parsed_port)
        }
        None => (raw_host_port, default_port),
    };
    if hostname.is_empty()
        || hostname.len() > MAX_HOST_LEN
        || hostname.starts_with('.')
        || hostname.ends_with('.')
        || hostname.contains("..")
    {
        return Err("invalid hostname");
    }
    for label in hostname.split('.') {
        if label.is_empty()
            || label.len() > MAX_LABEL_LEN
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("invalid hostname label");
        }
    }
    Ok((hostname.to_owned(), port))
}

fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, ()> {
    let mut iter = headers.get_all(name).iter();
    let Some(first) = iter.next() else {
        return Ok(None);
    };
    if iter.next().is_some() {
        return Err(());
    }
    let val = first.to_str().map_err(|_| ())?;
    if has_control_or_newline(val) {
        return Err(());
    }
    Ok(Some(val))
}

fn has_control_or_newline(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

fn is_valid_cookie_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
                )
        })
}

fn is_valid_cookie_value(val: &str) -> bool {
    !val.is_empty()
        && val.bytes().all(|b| {
            (0x21..=0x7e).contains(&b) && !matches!(b, b';' | b',' | b'"' | b'\\' | b' ')
        })
}

fn is_clean_request_path(raw_path: &str) -> bool {
    if raw_path.len() > MAX_PATH_LEN
        || !raw_path.starts_with('/')
        || has_control_or_newline(raw_path)
        || raw_path.contains(['\\', '?', '#'])
        || raw_path.contains("//")
    {
        return false;
    }
    let lower = raw_path.to_ascii_lowercase();
    if ["%2e", "%2f", "%5c", "%00", "%25"]
        .iter()
        .any(|enc| lower.contains(enc))
    {
        return false;
    }
    if raw_path.split('/').any(|seg| seg == "." || seg == "..") {
        return false;
    }
    if raw_path.contains('%') {
        let Some(decoded) = decode_percent_once_strict(raw_path) else {
            return false;
        };
        if has_control_or_newline(&decoded) {
            return false;
        }
        // Reject percent-encoded ASCII unreserved characters (e.g., `/%61pi/diary`) and
        // separators/delimiters/controls that could desync route matching.
        let bytes = raw_path.as_bytes();
        let mut i = 0usize;
        while let Some(&b) = bytes.get(i) {
            if b == b'%' {
                let (Some(&h1), Some(&h2)) = (bytes.get(i + 1), bytes.get(i + 2)) else {
                    return false;
                };
                let (Some(n1), Some(n2)) = (hex_val(h1), hex_val(h2)) else {
                    return false;
                };
                let decoded_byte = (n1 << 4) | n2;
                if decoded_byte.is_ascii_alphanumeric()
                    || matches!(
                        decoded_byte,
                        b'-' | b'.' | b'_' | b'~' | b'/' | b'\\' | b'%' | b'?' | b'#'
                    )
                    || decoded_byte < 0x20
                    || decoded_byte == 0x7f
                {
                    return false;
                }
                i += 3;
            } else {
                i += 1;
            }
        }
    }
    true
}

fn is_diary_api_target_any_form(raw_path: &str) -> bool {
    let mut current = raw_path.to_owned();
    for _ in 0..MAX_PERCENT_DECODE_PASSES {
        if matches_diary_api_case_insensitive(&current) {
            return true;
        }
        let Some(decoded) = decode_percent_once_strict(&current) else {
            // Malformed percent-escape fails closed on public_origin so obfuscated /api/diary cannot bypass.
            return true;
        };
        if decoded == current {
            return false;
        }
        current = decoded;
    }
    if matches_diary_api_case_insensitive(&current) {
        return true;
    }
    match decode_percent_once_strict(&current) {
        None => true,
        Some(pass_nine) => pass_nine != current,
    }
}

fn matches_diary_api_case_insensitive(path: &str) -> bool {
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    let mut collapsed = String::with_capacity(normalized.len());
    let mut prev_slash = false;
    let mut in_matrix = false;
    for ch in normalized.chars() {
        if ch == '/' {
            in_matrix = false;
            if !prev_slash {
                collapsed.push('/');
            }
            prev_slash = true;
        } else if ch == ';' {
            // Strip RFC 3986 path/matrix parameters so `/api;x=1/diary` cannot bypass proxies.
            in_matrix = true;
        } else if !in_matrix {
            collapsed.push(ch);
            prev_slash = false;
        }
    }
    let trimmed = collapsed.trim_end();
    trimmed == "/api/diary"
        || trimmed.starts_with("/api/diary/")
        || trimmed == "/api/diary-connector"
        || trimmed.starts_with("/api/diary-connector/")
        || trimmed == "/api/profile/diary-connectors"
        || trimmed.starts_with("/api/profile/diary-connectors/")
}

fn is_diary_api_path_canonical(path: &str) -> bool {
    if path == "/api/diary"
        || path.starts_with("/api/diary/")
        || path == "/api/diary-connector"
        || path == "/api/profile/diary-connectors"
    {
        return true;
    }
    path.strip_prefix("/api/profile/diary-connectors/")
        .is_some_and(|id| !id.is_empty() && !id.contains('/'))
}

fn is_diary_page_path(path: &str) -> bool {
    if path == "/diary" || path == "/diary/" {
        return true;
    }
    let Some(rest) = path.strip_prefix("/diary/") else {
        return false;
    };
    !rest.split('/').any(|seg| seg.starts_with('.'))
}

fn is_diary_static_path(path: &str) -> bool {
    if matches!(
        path,
        "/favicon.ico" | "/favicon.svg" | "/manifest.webmanifest"
    ) {
        return true;
    }
    let rest = if let Some(r) = path.strip_prefix("/v2-assets/") {
        r
    } else if let Some(r) = path.strip_prefix("/assets/") {
        r
    } else {
        return false;
    };
    if rest.is_empty() || path.ends_with('/') {
        return false;
    }
    if path.to_ascii_lowercase().ends_with(".map") {
        return false;
    }
    !rest.split('/').any(|seg| seg.is_empty() || seg.starts_with('.'))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_percent_once_strict(input: &str) -> Option<String> {
    if !input.contains('%') {
        return Some(input.to_owned());
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let h1 = *bytes.get(i + 1)?;
            let h2 = *bytes.get(i + 2)?;
            let hi = hex_val(h1)?;
            let lo = hex_val(h2)?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    const PUB: &str = "https://noevia.example.test";
    const DIARY: &str = "https://diary.example.test";

    fn policy() -> Result<DiaryOriginPolicy, DiaryOriginError> {
        DiaryOriginPolicy::parse(DIARY, PUB, &[])?.ok_or_else(|| {
            DiaryOriginError::new("test_error", "expected enabled policy")
        })
    }

    fn headers_with(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            if let (Ok(name), Ok(val)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
                h.append(name, val);
            }
        }
        h
    }

    #[test]
    fn off_by_default_when_unset_or_empty() {
        assert_eq!(DiaryOriginPolicy::parse("", PUB, &[]), Ok(None));
        assert_eq!(DiaryOriginPolicy::parse("", "", &[]), Ok(None));
    }

    #[test]
    fn parse_canonical_https_same_site_and_strips_default_port() {
        let p = DiaryOriginPolicy::parse(
            "HTTPS://DIARY.EXAMPLE.TEST:443",
            "https://NOEVIA.example.test:443",
            &[],
        )
        .ok()
        .flatten();
        assert!(p.is_some());
        if let Some(p) = p {
            assert_eq!(p.diary_origin(), DIARY);
            assert_eq!(p.diary_host(), "diary.example.test");
            assert_eq!(p.public_origin(), PUB);
            assert_eq!(p.public_host(), "noevia.example.test");
            assert_eq!(
                p.public_frame_src_directive(),
                "frame-src 'self' https://diary.example.test"
            );
        }

        // Non-default HTTPS port preserved.
        let p_port = DiaryOriginPolicy::parse(
            "https://diary.example.test:8443",
            "https://app.example.test:9443",
            &[],
        )
        .ok()
        .flatten();
        assert!(p_port.is_some());
        if let Some(p_port) = p_port {
            assert_eq!(p_port.diary_origin(), "https://diary.example.test:8443");
            assert_eq!(p_port.diary_host(), "diary.example.test:8443");
            assert_eq!(p_port.public_origin(), "https://app.example.test:9443");
        }
    }

    #[test]
    fn parse_rejects_malformed_non_https_same_host_and_cross_site() {
        let bad_cases = [
            " ",
            "null",
            "NULL",
            "http://diary.example.test",
            "ws://diary.example.test",
            "https://diary.example.test/",
            "https://diary.example.test/diary",
            "https://diary.example.test?x=1",
            "https://diary.example.test#frag",
            "https://user:pass@diary.example.test",
            "https://*.example.test",
            "https://diary.example.test:0",
            "https://diary.example.test:0443",
            "https://diary.example.test:99999",
            "https://diary.example.test.",
            "https://diary_bad.example.test",
            "https://-bad.example.test",
            "https://diary..example.test",
            "https://127.0.0.1",
            "https://[::1]",
            "https://0177.0.0.1",
            "https://diary.example.test\n",
            "https://diary.example.test ",
            // Same origin / same hostname with different port (cookies ignore ports!)
            "https://noevia.example.test",
            "https://noevia.example.test:8443",
            // Cross-site not explicitly allowed
            "https://diary.other.test",
        ];
        for bad in bad_cases {
            let res = DiaryOriginPolicy::parse(bad, PUB, &[]);
            assert!(res.is_err(), "expected error for {bad:?}, got {res:?}");
        }

        // Empty or invalid PUBLIC_ORIGIN fails closed when diary origin is set.
        assert!(DiaryOriginPolicy::parse(DIARY, "", &[]).is_err());
        assert!(DiaryOriginPolicy::parse(DIARY, "http://noevia.example.test", &[]).is_err());
        assert!(DiaryOriginPolicy::parse(DIARY, "null", &[]).is_err());
    }

    #[test]
    fn parse_same_site_blocks_public_and_shared_suffixes_and_allows_explicit() {
        assert!(!is_same_site_host("evil.co.uk", "good.co.uk"));
        assert!(!is_same_site_host("a.github.io", "b.github.io"));
        assert!(!is_same_site_host("a.pages.dev", "b.pages.dev"));
        assert!(!is_same_site_host("localhost", "localhost"));
        assert!(is_same_site_host("app.co.uk", "diary.app.co.uk"));
        assert!(is_same_site_host("noevia.example.test", "diary.example.test"));

        assert!(DiaryOriginPolicy::parse(
            "https://diary.other.test",
            PUB,
            &[],
        )
        .is_err());
        let allowed = DiaryOriginPolicy::parse(
            "https://diary.other.test",
            PUB,
            &["https://diary.other.test"],
        )
        .ok()
        .flatten();
        assert!(allowed.is_some());
        if let Some(p) = allowed {
            assert_eq!(p.diary_origin(), "https://diary.other.test");
        }
        // Invalid entry in allowlist still fails closed.
        assert!(DiaryOriginPolicy::parse(
            DIARY,
            PUB,
            &["https://*.other.test"],
        )
        .is_err());
        assert!(DiaryOriginPolicy::parse(
            DIARY,
            PUB,
            &[PUB],
        )
        .is_err());
    }

    #[test]
    fn host_routing_classifier_enforces_strict_origin_separation() -> Result<(), DiaryOriginError> {
        let p = policy()?;

        // Allowed on diary_origin.
        assert_eq!(
            p.classify_host_path("diary.example.test", "/api/diary", None),
            DiaryOriginDecision::DiaryApi
        );
        assert_eq!(
            p.classify_host_path("diary.example.test:443", "/api/diary/context", None),
            DiaryOriginDecision::DiaryApi
        );
        assert_eq!(
            p.classify_host_path("diary.example.test", "/api/diary-connector", None),
            DiaryOriginDecision::DiaryApi
        );
        assert_eq!(
            p.classify_host_path(
                "diary.example.test",
                "/api/profile/diary-connectors/abc-1",
                None
            ),
            DiaryOriginDecision::DiaryApi
        );
        assert_eq!(
            p.classify_host_path("diary.example.test", "/diary", None),
            DiaryOriginDecision::DiaryPage
        );
        assert_eq!(
            p.classify_host_path("diary.example.test", "/diary/today", None),
            DiaryOriginDecision::DiaryPage
        );
        assert_eq!(
            p.classify_host_path(
                "diary.example.test",
                "/v2-assets/v2-DQWTtMpP.js",
                None
            ),
            DiaryOriginDecision::DiaryStatic
        );
        assert_eq!(
            p.classify_host_path("diary.example.test", "/favicon.svg", None),
            DiaryOriginDecision::DiaryStatic
        );

        // Non-Diary routes on diary_origin -> 404.
        for path in [
            "/",
            "/api/chat",
            "/api/auth/session",
            "/api/t3/status",
            "/t3/",
            "/next",
            "/diary-foo",
            "/api/diaryfoo",
            "/api/diary-connector/extra",
            "/api/profile/diary-connectors/a/b",
            "/v2-assets/",
            "/v2-assets/app.js.map",
            "/v2-assets/.env",
            "/diary/.secret",
            "/API/DIARY/context",
        ] {
            let d = p.classify_host_path("diary.example.test", path, None);
            assert_eq!(d, DiaryOriginDecision::DiaryNotFound, "path={path}");
            assert_eq!(d.status_code(), Some(StatusCode::NOT_FOUND));
            assert_eq!(d.error_code(), Some("not_found"));
            assert!(!d.is_allowed());
        }

        // Diary API routes on public_origin -> 403 diary_forbidden (including case/encoding tricks).
        for path in [
            "/api/diary",
            "/api/diary/",
            "/api/diary/entries/words",
            "/api/diary/hermes-bridge/status",
            "/api/diary-connector",
            "/api/diary-connector/",
            "/api/profile/diary-connectors",
            "/api/profile/diary-connectors/c1",
            "/API/DIARY/context",
            "/%61pi/diary/context",
            "/api/%64iary/context",
            "/api/%2564iary/context",
            "/api//diary/context",
            "/api\\diary/context",
            "/api/diary;foo",
            "/api;x=1/diary",
            "/api/diary-connector;x=1",
            "/api/profile/diary-connectors;x=1",
            "/api/diary%20",
        ] {
            let d = p.classify_host_path("noevia.example.test", path, None);
            assert_eq!(d, DiaryOriginDecision::RefuseDiaryOnPublicOrigin, "path={path}");
            assert_eq!(d.status_code(), Some(StatusCode::FORBIDDEN));
            assert_eq!(d.error_code(), Some("diary_forbidden"));
            assert!(!d.is_allowed());
        }

        // Non-Diary routes (including T3's own /diary tab shell route) stay allowed on public_origin.
        for path in ["/", "/t3/", "/diary", "/api/chat", "/api/auth/session", "/api/diaryfoo"] {
            let d = p.classify_host_path("noevia.example.test", path, None);
            assert_eq!(d, DiaryOriginDecision::PublicNonDiary, "path={path}");
            assert!(d.is_allowed());
        }

        // Unknown host / port mismatch / duplicate Host / traversal rejected fail-closed.
        assert_eq!(
            p.classify_host_path("evil.example.test", "/api/diary", None),
            DiaryOriginDecision::RejectUnknownHost
        );
        assert_eq!(
            p.classify_host_path("diary.example.test:8443", "/api/diary", None),
            DiaryOriginDecision::RejectUnknownHost
        );
        let dup_host = headers_with(&[
            ("host", "diary.example.test"),
            ("host", "noevia.example.test"),
        ]);
        assert_eq!(
            p.classify_request(&dup_host, "/api/diary", None),
            DiaryOriginDecision::RejectInvalidHost
        );
        assert_eq!(
            p.classify_host_path("diary.example.test", "/api/diary/../chat", None),
            DiaryOriginDecision::RejectInvalidPath
        );
        assert_eq!(
            p.classify_host_path("diary.example.test", "/api/diary/%2e%2e/chat", None),
            DiaryOriginDecision::RejectInvalidPath
        );
        assert_eq!(
            p.classify_host_path("diary.example.test", "/%61pi/diary", None),
            DiaryOriginDecision::RejectInvalidPath
        );
        // Safe percent-encoded space in Diary static filename stays valid.
        assert_eq!(
            p.classify_host_path("diary.example.test", "/v2-assets/my%20font.woff2", None),
            DiaryOriginDecision::DiaryStatic
        );
        // Overlong path rejected before decode loop on public_origin too.
        let overlong = format!("/api/diary/{}", "a".repeat(MAX_PATH_LEN + 1));
        assert_eq!(
            p.classify_host_path("noevia.example.test", &overlong, None),
            DiaryOriginDecision::RejectInvalidPath
        );
        Ok(())
    }

    #[test]
    fn csp_builder_enforces_single_header_exact_frame_ancestors_no_xfo_and_no_store(
    ) -> Result<(), DiaryOriginError> {
        let p = policy()?;

        let mut h = headers_with(&[
            ("content-security-policy", "default-src *"),
            ("content-security-policy", "frame-ancestors *"),
            ("content-security-policy-report-only", "default-src *"),
            ("x-frame-options", "DENY"),
            ("access-control-allow-origin", "https://noevia.example.test"),
            ("access-control-allow-credentials", "true"),
            ("access-control-allow-private-network", "true"),
        ]);
        p.apply_diary_response_headers(&mut h);

        let csps: Vec<&str> = h
            .get_all(header::CONTENT_SECURITY_POLICY)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        assert_eq!(csps.len(), 1, "must emit exactly one CSP header");
        if let Some(csp) = csps.first() {
            assert!(csp.contains("frame-ancestors https://noevia.example.test;"));
            assert!(!csp.contains("frame-ancestors *"));
            assert!(!csp.contains("frame-ancestors 'none'"));
            assert!(csp.contains("script-src 'self';"));
            assert!(!csp.contains("script-src 'self' 'unsafe-inline'"));
            assert!(!csp.contains("'unsafe-eval'"));
            assert!(csp.contains("frame-src 'none';"));
        }
        assert!(h.get("content-security-policy-report-only").is_none());
        assert!(h.get(header::X_FRAME_OPTIONS).is_none());
        assert!(h.get("access-control-allow-origin").is_none());
        assert!(h.get("access-control-allow-credentials").is_none());
        assert!(h.get("access-control-allow-private-network").is_none());
        assert_eq!(
            h.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        assert_eq!(
            h.get(header::X_CONTENT_TYPE_OPTIONS).and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );

        // Error response headers lock frame-ancestors to 'none' and restore X-Frame-Options: DENY.
        let mut err_h = HeaderMap::new();
        p.apply_diary_error_headers(&mut err_h);
        let err_csp = err_h
            .get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok());
        assert!(err_csp.is_some_and(|s| s.contains("frame-ancestors 'none'")));
        assert_eq!(
            err_h.get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
            Some("DENY")
        );
        assert_eq!(
            err_h.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        Ok(())
    }

    #[test]
    fn mutating_origin_and_sec_fetch_site_checks_fail_closed() -> Result<(), DiaryOriginError> {
        let p = policy()?;

        let ok = headers_with(&[
            ("origin", DIARY),
            ("sec-fetch-site", "same-origin"),
        ]);
        assert!(p.check_mutating_request(&Method::POST, &ok).is_ok());
        assert!(p.check_mutating_request(&Method::DELETE, &ok).is_ok());
        assert!(p.check_diary_request(&Method::POST, DiaryOriginDecision::DiaryApi, &ok).is_ok());
        // Static assets forbid mutations even with same-origin headers.
        assert!(p.check_diary_request(&Method::POST, DiaryOriginDecision::DiaryStatic, &ok).is_err());

        let rejected_cases = [
            // public_origin (T3 JS) must never mutate Diary.
            vec![("origin", PUB), ("sec-fetch-site", "same-site")],
            vec![("origin", PUB), ("sec-fetch-site", "same-origin")],
            vec![("origin", DIARY), ("sec-fetch-site", "same-site")],
            vec![("origin", DIARY), ("sec-fetch-site", "cross-site")],
            vec![("origin", DIARY), ("sec-fetch-site", "none")],
            vec![("origin", DIARY)],
            vec![("sec-fetch-site", "same-origin")],
            vec![("origin", "null"), ("sec-fetch-site", "same-origin")],
            vec![("origin", DIARY), ("origin", PUB), ("sec-fetch-site", "same-origin")],
            vec![("origin", DIARY), ("sec-fetch-site", "same-origin"), ("sec-fetch-site", "same-site")],
            vec![],
        ];
        for pairs in rejected_cases {
            let h = headers_with(&pairs);
            assert!(
                p.check_mutating_request(&Method::POST, &h).is_err(),
                "expected reject for {pairs:?}"
            );
        }

        // DiaryPage iframe navigation allowed only with same-site + iframe dest; DiaryApi rejects same-site.
        let iframe_nav = headers_with(&[
            ("sec-fetch-site", "same-site"),
            ("sec-fetch-dest", "iframe"),
        ]);
        assert!(p.check_diary_request(&Method::GET, DiaryOriginDecision::DiaryPage, &iframe_nav).is_ok());
        assert!(p.check_diary_request(&Method::GET, DiaryOriginDecision::DiaryApi, &iframe_nav).is_err());

        let cross_nav = headers_with(&[
            ("sec-fetch-site", "cross-site"),
            ("sec-fetch-dest", "iframe"),
        ]);
        assert!(p.check_diary_request(&Method::GET, DiaryOriginDecision::DiaryPage, &cross_nav).is_err());
        Ok(())
    }

    #[test]
    fn cookie_isolation_enforces_host_prefix_zero_domain_and_no_public_leak(
    ) -> Result<(), DiaryOriginError> {
        let p = policy()?;

        let sess = p.format_diary_cookie(DIARY_SESSION_COOKIE, "tok123", true, "Lax", Some(3600));
        assert!(sess.is_ok());
        let csrf = p.format_diary_cookie(DIARY_CSRF_COOKIE, "csrf123", false, "Strict", None);
        assert!(csrf.is_ok());

        if let (Ok(s), Ok(c)) = (sess, csrf) {
            let mut h = HeaderMap::new();
            if let Ok(hv) = HeaderValue::from_str(&s) {
                h.append(header::SET_COOKIE, hv);
            }
            if let Ok(hv) = HeaderValue::from_str(&c) {
                h.append(header::SET_COOKIE, hv);
            }
            assert!(p.validate_diary_response_cookies(&h).is_ok());
        }

        // Clearing cookie with empty value + Max-Age=0 is allowed (both validate and format).
        let clear = format!(
            "{DIARY_SESSION_COOKIE}=; Path=/; Secure; SameSite=Lax; HttpOnly; Max-Age=0"
        );
        assert!(p.validate_diary_set_cookie(&clear, true).is_ok());
        assert!(p.format_diary_cookie(DIARY_SESSION_COOKIE, "", true, "Lax", Some(0)).is_ok());
        assert!(p.format_diary_cookie(DIARY_SESSION_COOKIE, "", true, "Lax", Some(60)).is_err());

        let bad_cookies = [
            "noevia_diary_session=abc; Path=/; Secure; SameSite=Lax; HttpOnly",
            "__Host-noevia_diary_session=a b; Path=/; Secure; SameSite=Lax; HttpOnly",
            "__Host-noevia_diary_session=abc; Path=/; Domain=diary.example.test; Secure; SameSite=Lax; HttpOnly",
            "__Host-noevia_diary_session=abc; Path=/; domain=.example.test; Secure; SameSite=Lax; HttpOnly",
            "__Host-noevia_diary_session=abc; Path=/; Domain=; Secure; SameSite=Lax; HttpOnly",
            "__Host-noevia_diary_session=abc; Path=/diary; Secure; SameSite=Lax; HttpOnly",
            "__Host-noevia_diary_session=abc; Path=/; SameSite=Lax; HttpOnly",
            "__Host-noevia_diary_session=abc; Path=/; Secure; SameSite=None; HttpOnly",
            "__Host-noevia_diary_session=abc; Path=/; Secure; HttpOnly",
            "__Host-noevia_diary_session=abc; Path=/; Secure; SameSite=Lax",
            "__Host-noevia_diary_session=; Path=/; Secure; SameSite=Lax; HttpOnly",
            "__Host-noevia_diary_session=abc; Path=/; Path=/; Secure; SameSite=Lax; HttpOnly",
        ];
        for bad in bad_cookies {
            assert!(
                p.validate_diary_set_cookie(bad, true).is_err(),
                "expected cookie reject for {bad}"
            );
        }

        // Public-origin response must reject __Host-noevia_diary_* and Domain= covering diary_origin.
        let pub_ok = headers_with(&[(
            "set-cookie",
            "__Host-noevia_session=s1; Path=/; Secure; SameSite=Lax; HttpOnly",
        )]);
        assert!(p.validate_public_response_no_diary_cookie_leak(&pub_ok).is_ok());

        for leak in [
            "__Host-noevia_diary_session=s1; Path=/; Secure; SameSite=Lax; HttpOnly",
            "x=1; Domain=.example.test; Path=/; Secure; SameSite=Lax",
            "x=1; Domain=example.test; Path=/; Secure; SameSite=Lax",
            "x=1; Domain=example.test.; Path=/; Secure; SameSite=Lax",
            "x=1; Domain=diary.example.test; Path=/; Secure; SameSite=Lax",
        ] {
            let h = headers_with(&[("set-cookie", leak)]);
            assert!(
                p.validate_public_response_no_diary_cookie_leak(&h).is_err(),
                "expected leak reject for {leak}"
            );
        }

        // Generic public cookie emitted from diary_origin must be rejected.
        let wrong_scope = headers_with(&[(
            "set-cookie",
            "__Host-noevia_session=s1; Path=/; Secure; SameSite=Lax; HttpOnly",
        )]);
        assert!(p.validate_diary_response_cookies(&wrong_scope).is_err());
        Ok(())
    }
}
