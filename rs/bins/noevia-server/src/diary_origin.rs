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

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode};
use base64::engine::general_purpose::{STANDARD as B64_STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;
use rand_core::{OsRng, RngCore as _};
use server_auth::{Creds, Credential};
use sha2::{Digest as _, Sha256};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use zeroize::Zeroizing;

/// Public-origin `POST` route that mints a single-use 15s handover ticket (only when enabled).
pub const DIARY_HANDOVER_MINT_PATH: &str = "/api/diary/handover";
/// Diary-origin `POST` route that explicitly locks Diary vaults and pending tickets for the caller.
pub const DIARY_LOCK_PATH: &str = "/api/diary/lock";
const MAX_HANDOVER_BODY_BYTES: usize = 4096;

/// Environment variable enabling the separate Diary origin (unset or empty = OFF by default).
pub const DIARY_ORIGIN_ENV: &str = "NOEVIA_DIARY_ORIGIN";
/// Environment variable binding an optional dedicated listener for `NOEVIA_DIARY_ORIGIN`
/// (`127.0.0.1:<port>`, `[::1]:<port>`, `0.0.0.0:<port>`, or `[::]:<port>`;
/// unset or empty = OFF by default).
pub const DIARY_LISTEN_ENV: &str = "NOEVIA_DIARY_LISTEN";
/// Environment variable holding the canonical app origin allowed to frame the Diary origin.
pub const PUBLIC_ORIGIN_ENV: &str = "PUBLIC_ORIGIN";

/// Parse and validate `NOEVIA_DIARY_LISTEN`.
///
/// Strictly OFF by default: returns `Ok(None)` when unset or empty (`""`).
/// Allows loopback (`127.0.0.1`, `::1`) for tests/host-network runs and unspecified wildcard
/// (`0.0.0.0`, `::`) for bridged Docker containers where Compose pins host publishing to
/// `127.0.0.1:<port>:<port>`.
/// Fails closed on whitespace, malformed addresses, any explicit non-loopback non-unspecified IP
/// (e.g. LAN/public IPs or IPv4-mapped IPv6 addresses), or port `0`.
pub fn parse_diary_listen_addr(raw: Option<&str>) -> Result<Option<SocketAddr>, DiaryOriginError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Ok(None);
    }
    let addr: SocketAddr = raw.parse().map_err(|_| {
        DiaryOriginError::new(
            "invalid_diary_listen",
            format!(
                "{DIARY_LISTEN_ENV} must be a loopback or wildcard socket address (<ip>:<port>)"
            ),
        )
    })?;
    if !addr.ip().is_loopback() && !addr.ip().is_unspecified() {
        return Err(DiaryOriginError::new(
            "diary_listen_invalid_ip",
            format!(
                "{DIARY_LISTEN_ENV} must bind to a loopback (127.0.0.1 / ::1) or unspecified (0.0.0.0 / ::) IP"
            ),
        ));
    }
    if addr.port() == 0 {
        return Err(DiaryOriginError::new(
            "diary_listen_zero_port",
            format!("{DIARY_LISTEN_ENV} must specify a non-zero port"),
        ));
    }
    Ok(Some(addr))
}

/// Prefix required on all cookies emitted by the separate Diary origin.
pub const DIARY_COOKIE_PREFIX: &str = "__Host-noevia_diary_";
/// Host-only session cookie name for the separate Diary origin.
pub const DIARY_SESSION_COOKIE: &str = "__Host-noevia_diary_session";
/// Host-only double-submit CSRF cookie name for the separate Diary origin.
pub const DIARY_CSRF_COOKIE: &str = "__Host-noevia_diary_csrf";
/// Host-only vault session cookie minted after single-use `/diary/_handover` exchange.
pub const DIARY_VAULT_COOKIE: &str = "__Host-noevia_diary_vault";

/// Same-origin handover page/exchange route on `diary_origin`.
pub const DIARY_HANDOVER_PATH: &str = "/diary/_handover";
/// Custom header required on `POST /diary/_handover` ticket exchanges.
pub const DIARY_HANDOVER_HEADER: &str = "x-noevia-diary-handover";
/// Required value of [`DIARY_HANDOVER_HEADER`].
pub const DIARY_HANDOVER_HEADER_VALUE: &str = "1";

/// Lifetime of a single-use Diary vault handover ticket (15 seconds).
pub const HANDOVER_TICKET_TTL_MS: u64 = 15_000;
/// Maximum age of parent-session reauthentication required to mint a handover ticket (5 minutes).
pub const STEP_UP_MAX_AGE_MS: u64 = 300_000;
/// Default lifetime of an active Diary vault session cookie (1 hour).
pub const VAULT_SESSION_TTL_MS: u64 = 3_600_000;
/// Maximum concurrent pending handover tickets held in memory.
pub const MAX_TICKETS: usize = 256;
/// Maximum concurrent active Diary vault sessions held in memory.
pub const MAX_VAULT_SESSIONS: usize = 256;
/// Maximum concurrent pending handover tickets per user (prevents single-user global DoS).
pub const MAX_TICKETS_PER_USER: usize = 8;
/// Maximum concurrent active Diary vault sessions per user (prevents single-user global DoS).
pub const MAX_VAULT_SESSIONS_PER_USER: usize = 8;
/// Sliding window duration for per-user handover ticket mint rate limiting (60 seconds).
pub const HANDOVER_MINT_RATE_WINDOW_MS: u64 = 60_000;
/// Maximum handover ticket mints permitted per user within [`HANDOVER_MINT_RATE_WINDOW_MS`].
pub const MAX_HANDOVER_MINTS_PER_USER_PER_WINDOW: usize = 16;
/// Maximum distinct users tracked concurrently in the handover mint rate-limit table.
pub const MAX_MINT_RATE_TRACKED_USERS: usize = 1024;

/// Exact inline bootstrap script served on `/diary/_handover` (bound by SHA-256 CSP hash).
pub const DIARY_HANDOVER_SCRIPT: &str = "(function(){var t=location.hash.slice(1);try{history.replaceState(null,'','/diary/_handover');}catch(e){}if(!t){document.body.textContent='Sign in to Noevia to continue.';return;}fetch('/diary/_handover',{method:'POST',credentials:'same-origin',headers:{'content-type':'application/json','x-noevia-diary-handover':'1'},body:JSON.stringify({ticket:t})}).then(function(r){if(!r.ok)throw 0;return r.json();}).then(function(d){var u=d&&d.redirectTo;if(typeof u==='string'&&(u==='/diary'||u.startsWith('/diary/'))&&!u.startsWith('/diary/_handover')&&!u.startsWith('//')){location.replace(u);}else{throw 0;}}).catch(function(){document.body.textContent='Sign in to Noevia to continue.';});})();";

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
    /// Read `NOEVIA_DIARY_ORIGIN` and `PUBLIC_ORIGIN` via a lookup closure (testable without env races).
    ///
    /// Strictly OFF by default: returns `Ok(None)` when `NOEVIA_DIARY_ORIGIN` is unset or empty.
    pub fn from_lookup<F>(get: &F) -> Result<Option<Self>, DiaryOriginError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let Some(raw_diary) = get(DIARY_ORIGIN_ENV) else {
            return Ok(None);
        };
        let raw_public = get(PUBLIC_ORIGIN_ENV).unwrap_or_default();
        Self::parse(&raw_diary, &raw_public, &[])
    }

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

    pub fn public_hostname(&self) -> &str {
        &self.public.hostname
    }

    pub fn diary_hostname(&self) -> &str {
        &self.diary.hostname
    }

    /// Fail closed at startup if `NOEVIA_DIARY_ORIGIN` or `PUBLIC_ORIGIN` shares a hostname
    /// (ignoring port and trailing dot) with an active `fork_door` or `t3_bridge` host.
    pub fn check_host_collisions(
        &self,
        fork_door_host: Option<&str>,
        t3_frame_host: Option<&str>,
    ) -> Result<(), DiaryOriginError> {
        let checks = [
            ("NOEVIA_FORK_DOOR_HOST", fork_door_host),
            ("NOEVIA_T3_FRAME_ORIGIN", t3_frame_host),
        ];
        for (label, raw_opt) in checks {
            let Some(raw) = raw_opt else {
                continue;
            };
            let other = strip_port_lowercase(raw);
            if other.is_empty() {
                continue;
            }
            if other == self.diary.hostname {
                return Err(DiaryOriginError::new(
                    "diary_origin_host_collision",
                    format!("{DIARY_ORIGIN_ENV} hostname collides with {label}"),
                ));
            }
            if other == self.public.hostname {
                return Err(DiaryOriginError::new(
                    "diary_origin_host_collision",
                    format!("{PUBLIC_ORIGIN_ENV} hostname collides with {label}"),
                ));
            }
        }
        Ok(())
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

    /// Build the hashed-CSP `/diary/_handover` HTML response for mounting inside `PUBLIC_ORIGIN`.
    ///
    /// Emits a single `Content-Security-Policy` bound to the exact SHA-256 hash of
    /// [`DIARY_HANDOVER_SCRIPT`] (`default-src 'none'; script-src 'sha256-...'; connect-src 'self';
    /// base-uri 'none'; form-action 'none'; frame-ancestors <PUBLIC_ORIGIN>`), removes
    /// `X-Frame-Options`, sets `Cache-Control: no-store` and `Referrer-Policy: no-referrer`.
    pub fn build_handover_html(&self) -> HandoverHtmlResponse {
        let script_sha256_b64 = B64_STANDARD.encode(Sha256::digest(DIARY_HANDOVER_SCRIPT.as_bytes()));
        let csp = format!(
            "default-src 'none'; script-src 'sha256-{script_sha256_b64}'; \
connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors {}",
            self.public.origin
        );
        let body = format!(
            "<!doctype html><meta charset=\"utf-8\"><title>Loading</title>\
<body><script>{DIARY_HANDOVER_SCRIPT}</script></body>"
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(CACHE_CONTROL_NO_STORE),
        );
        headers.insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        );
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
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
        headers.insert(header::VARY, HeaderValue::from_static("Cookie"));
        if let Ok(hv) = HeaderValue::from_str(&csp) {
            headers.insert(header::CONTENT_SECURITY_POLICY, hv);
        }
        HandoverHtmlResponse {
            body,
            csp,
            script_sha256_b64,
            headers,
        }
    }
}

/// Failure categories returned by [`DiaryVaultHandoverStore`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandoverErrorKind {
    StepUpRequired,
    InvalidTarget,
    CapacityExceeded,
    Unauthorized,
    ForbiddenOrigin,
    MissingHandoverHeader,
    InvalidInput,
}

/// Structured fail-closed error returned by handover mint/exchange/verify operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoverError {
    pub kind: HandoverErrorKind,
    pub code: &'static str,
    pub message: String,
}

impl HandoverError {
    fn new(kind: HandoverErrorKind, message: impl Into<String>) -> Self {
        let code = match kind {
            HandoverErrorKind::StepUpRequired => "step_up_required",
            HandoverErrorKind::InvalidTarget => "invalid_target",
            HandoverErrorKind::CapacityExceeded => "capacity_exceeded",
            HandoverErrorKind::Unauthorized => "unauthorized",
            HandoverErrorKind::ForbiddenOrigin => "forbidden_origin",
            HandoverErrorKind::MissingHandoverHeader => "missing_handover_header",
            HandoverErrorKind::InvalidInput => "invalid_input",
        };
        Self {
            kind,
            code,
            message: message.into(),
        }
    }

    /// HTTP refusal status matching this handover error kind.
    pub const fn status_code(&self) -> axum::http::StatusCode {
        use axum::http::StatusCode;
        match self.kind {
            HandoverErrorKind::StepUpRequired
            | HandoverErrorKind::ForbiddenOrigin
            | HandoverErrorKind::MissingHandoverHeader => StatusCode::FORBIDDEN,
            HandoverErrorKind::InvalidTarget | HandoverErrorKind::InvalidInput => {
                StatusCode::BAD_REQUEST
            }
            HandoverErrorKind::CapacityExceeded => StatusCode::TOO_MANY_REQUESTS,
            HandoverErrorKind::Unauthorized => StatusCode::UNAUTHORIZED,
        }
    }
}

impl fmt::Display for HandoverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for HandoverError {}

/// Rendered `/diary/_handover` HTML response with exact SHA-256 CSP header (no `X-Frame-Options`).
#[derive(Debug)]
pub struct HandoverHtmlResponse {
    pub body: String,
    pub csp: String,
    pub script_sha256_b64: String,
    pub headers: HeaderMap,
}

/// Parameters required to mint a single-use 15-second Diary vault handover ticket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoverMintRequest {
    pub user_id: String,
    pub session_id_hash: [u8; 32],
    pub credential_epoch: u64,
    pub reauth_at_ms: Option<u64>,
    pub target_path: String,
}

/// Newly minted single-use handover ticket (raw value zeroized on drop and redacted in `Debug`).
pub struct MintedHandoverTicket {
    ticket: Zeroizing<String>,
    target_path: String,
    expires_at_ms: u64,
}

impl MintedHandoverTicket {
    pub fn ticket(&self) -> &str {
        self.ticket.as_str()
    }

    pub fn target_path(&self) -> &str {
        &self.target_path
    }

    pub const fn expires_at_ms(&self) -> u64 {
        self.expires_at_ms
    }

    /// Fragment-carrying URL navigating the iframe to `/diary/_handover#<ticket>` on `diary_origin`.
    pub fn handover_url(&self, policy: &DiaryOriginPolicy) -> String {
        format!(
            "{}{}#{}",
            policy.diary.origin,
            DIARY_HANDOVER_PATH,
            self.ticket.as_str()
        )
    }
}

impl fmt::Debug for MintedHandoverTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MintedHandoverTicket")
            .field("ticket", &"<redacted>")
            .field("target_path", &self.target_path)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

/// Active host-only vault session minted by exchanging a single-use handover ticket.
/// Raw tokens and `Set-Cookie` headers are zeroized on drop and redacted in `Debug`.
pub struct VaultExchangeResult {
    vault_token: Zeroizing<String>,
    set_cookie: Zeroizing<String>,
    csrf_token: Zeroizing<String>,
    csrf_cookie: Zeroizing<String>,
    redirect_to: String,
    user_id: String,
    session_id_hash: [u8; 32],
    credential_epoch: u64,
    expires_at_ms: u64,
}

impl VaultExchangeResult {
    pub fn vault_token(&self) -> &str {
        self.vault_token.as_str()
    }

    pub fn set_cookie(&self) -> &str {
        self.set_cookie.as_str()
    }

    pub fn csrf_token(&self) -> &str {
        self.csrf_token.as_str()
    }

    pub fn csrf_cookie(&self) -> &str {
        self.csrf_cookie.as_str()
    }

    pub fn redirect_to(&self) -> &str {
        &self.redirect_to
    }

    pub fn user_id(&self) -> &str {
        &self.user_id
    }

    pub const fn session_id_hash(&self) -> &[u8; 32] {
        &self.session_id_hash
    }

    pub const fn credential_epoch(&self) -> u64 {
        self.credential_epoch
    }

    pub const fn expires_at_ms(&self) -> u64 {
        self.expires_at_ms
    }
}

impl fmt::Debug for VaultExchangeResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultExchangeResult")
            .field("vault_token", &"<redacted>")
            .field("set_cookie", &"<redacted>")
            .field("csrf_token", &"<redacted>")
            .field("csrf_cookie", &"<redacted>")
            .field("redirect_to", &self.redirect_to)
            .field("user_id", &self.user_id)
            .field("credential_epoch", &self.credential_epoch)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

/// Verified active Diary vault session metadata (never holds raw token material).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveVaultSession {
    pub user_id: String,
    pub session_id_hash: [u8; 32],
    pub credential_epoch: u64,
    pub csrf_hash: [u8; 32],
    pub expires_at_ms: u64,
}

struct TicketRecord {
    user_id: String,
    session_id_hash: [u8; 32],
    credential_epoch: u64,
    target_path: String,
    expires_at_ms: u64,
}

struct VaultSessionRecord {
    user_id: String,
    session_id_hash: [u8; 32],
    credential_epoch: u64,
    csrf_hash: [u8; 32],
    expires_at_ms: u64,
}

#[derive(Default)]
struct HandoverStoreState {
    tickets: HashMap<[u8; 32], TicketRecord>,
    vaults: HashMap<[u8; 32], VaultSessionRecord>,
    mint_history: HashMap<String, Vec<u64>>,
}

impl HandoverStoreState {
    fn prune_expired(&mut self, now_ms: u64, mint_rate_window_ms: u64) {
        self.tickets.retain(|_, rec| rec.expires_at_ms > now_ms);
        self.vaults.retain(|_, rec| rec.expires_at_ms > now_ms);
        self.mint_history.retain(|_, times| {
            times.retain(|&ts| now_ms.saturating_sub(ts) < mint_rate_window_ms);
            !times.is_empty()
        });
    }
}

/// Bounded, SHA-256-only in-memory store for single-use 15s Diary vault handover tickets and
/// host-only vault sessions.
pub struct DiaryVaultHandoverStore {
    ticket_ttl_ms: u64,
    vault_ttl_ms: u64,
    max_tickets: usize,
    max_vault_sessions: usize,
    max_tickets_per_user: usize,
    max_vault_sessions_per_user: usize,
    mint_rate_window_ms: u64,
    max_mints_per_user_per_window: usize,
    max_rate_tracked_users: usize,
    state: Mutex<HandoverStoreState>,
}

impl Default for DiaryVaultHandoverStore {
    fn default() -> Self {
        Self::new()
    }
}

impl DiaryVaultHandoverStore {
    /// Create a store with production bounds (`15s` tickets, `1h` vault sessions, `256` global
    /// caps, `8` per-user caps, and `16/60s` per-user mint rate limit).
    pub fn new() -> Self {
        Self {
            ticket_ttl_ms: HANDOVER_TICKET_TTL_MS,
            vault_ttl_ms: VAULT_SESSION_TTL_MS,
            max_tickets: MAX_TICKETS,
            max_vault_sessions: MAX_VAULT_SESSIONS,
            max_tickets_per_user: MAX_TICKETS_PER_USER,
            max_vault_sessions_per_user: MAX_VAULT_SESSIONS_PER_USER,
            mint_rate_window_ms: HANDOVER_MINT_RATE_WINDOW_MS,
            max_mints_per_user_per_window: MAX_HANDOVER_MINTS_PER_USER_PER_WINDOW,
            max_rate_tracked_users: MAX_MINT_RATE_TRACKED_USERS,
            state: Mutex::new(HandoverStoreState::default()),
        }
    }

    fn lock_state(&self) -> Result<MutexGuard<'_, HandoverStoreState>, HandoverError> {
        self.state
            .lock()
            .map_err(|_| HandoverError::new(HandoverErrorKind::Unauthorized, "vault store unavailable"))
    }

    /// Pending ticket count and active vault session count (counts only; zero secret material).
    pub fn counts(&self) -> (usize, usize) {
        self.state
            .lock()
            .map(|s| (s.tickets.len(), s.vaults.len()))
            .unwrap_or((0, 0))
    }

    /// Mint a single-use 15-second handover ticket after enforcing fresh step-up (`<= 5 min`)
    /// and strict Diary target-path validation.
    pub fn mint_handover_ticket(
        &self,
        req: &HandoverMintRequest,
        now_ms: u64,
    ) -> Result<MintedHandoverTicket, HandoverError> {
        if req.user_id.trim().is_empty()
            || has_control_or_newline(&req.user_id)
            || req.user_id.len() > 128
        {
            return Err(HandoverError::new(
                HandoverErrorKind::InvalidInput,
                "user_id must be non-empty without control characters",
            ));
        }

        // Enforce fresh step-up <= 5 minutes (reject None, stale, and future timestamps).
        let Some(reauth_at) = req.reauth_at_ms else {
            return Err(HandoverError::new(
                HandoverErrorKind::StepUpRequired,
                "fresh reauthentication is required before opening Diary vault",
            ));
        };
        if reauth_at > now_ms || now_ms.saturating_sub(reauth_at) > STEP_UP_MAX_AGE_MS {
            return Err(HandoverError::new(
                HandoverErrorKind::StepUpRequired,
                "reauthentication is older than 5 minutes",
            ));
        }

        validate_handover_target_path(&req.target_path)?;

        let mut state = self.lock_state()?;
        state.prune_expired(now_ms, self.mint_rate_window_ms);
        if let Some(times) = state.mint_history.get(&req.user_id) {
            if times.len() >= self.max_mints_per_user_per_window {
                return Err(HandoverError::new(
                    HandoverErrorKind::CapacityExceeded,
                    "per-user handover mint rate limit exceeded",
                ));
            }
        } else if state.mint_history.len() >= self.max_rate_tracked_users {
            return Err(HandoverError::new(
                HandoverErrorKind::CapacityExceeded,
                "handover mint rate limit table full",
            ));
        }
        let user_ticket_count = state
            .tickets
            .values()
            .filter(|rec| rec.user_id == req.user_id)
            .count();
        if user_ticket_count >= self.max_tickets_per_user {
            return Err(HandoverError::new(
                HandoverErrorKind::CapacityExceeded,
                "per-user pending handover ticket limit reached",
            ));
        }
        if state.tickets.len() >= self.max_tickets {
            return Err(HandoverError::new(
                HandoverErrorKind::CapacityExceeded,
                "pending handover ticket limit reached",
            ));
        }

        let ticket = generate_secret_token();
        let ticket_hash = sha256_bytes(ticket.as_bytes());
        let expires_at_ms = now_ms.saturating_add(self.ticket_ttl_ms);
        state
            .mint_history
            .entry(req.user_id.clone())
            .or_default()
            .push(now_ms);
        state.tickets.insert(
            ticket_hash,
            TicketRecord {
                user_id: req.user_id.clone(),
                session_id_hash: req.session_id_hash,
                credential_epoch: req.credential_epoch,
                target_path: req.target_path.clone(),
                expires_at_ms,
            },
        );
        Ok(MintedHandoverTicket {
            ticket,
            target_path: req.target_path.clone(),
            expires_at_ms,
        })
    }

    /// Atomically consume a single-use handover ticket and mint a host-only
    /// `__Host-noevia_diary_vault` cookie.
    ///
    /// Header checks (`Origin == diary_origin`, `Sec-Fetch-Site` in `{"same-origin", "same-site"}`,
    /// `X-Noevia-Diary-Handover: 1`) and vault capacity checks run BEFORE consuming the ticket so
    /// forged cross-origin requests cannot burn a valid user's ticket.
    pub fn exchange_handover_ticket(
        &self,
        policy: &DiaryOriginPolicy,
        raw_ticket: &str,
        headers: &HeaderMap,
        now_ms: u64,
    ) -> Result<VaultExchangeResult, HandoverError> {
        check_handover_exchange_headers(policy, headers)?;

        if raw_ticket.is_empty()
            || raw_ticket.len() > 128
            || has_control_or_newline(raw_ticket)
            || raw_ticket.chars().any(char::is_whitespace)
        {
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "invalid handover ticket",
            ));
        }

        let ticket_hash = sha256_bytes(raw_ticket.as_bytes());
        let mut state = self.lock_state()?;
        state.prune_expired(now_ms, self.mint_rate_window_ms);
        if state.vaults.len() >= self.max_vault_sessions {
            return Err(HandoverError::new(
                HandoverErrorKind::CapacityExceeded,
                "active Diary vault session limit reached",
            ));
        }

        let matched_key = state
            .tickets
            .keys()
            .find(|k| crate::fork_door::ct_eq_32(k, &ticket_hash))
            .copied();
        let Some(key) = matched_key else {
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "handover ticket missing, expired, or already used",
            ));
        };
        let Some(rec_ref) = state.tickets.get(&key) else {
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "handover ticket missing, expired, or already used",
            ));
        };
        if rec_ref.expires_at_ms <= now_ms {
            state.tickets.remove(&key);
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "handover ticket expired",
            ));
        }
        // Check per-user vault cap BEFORE burning the valid ticket so the user's ticket is not
        // lost on 429 and no single user can exhaust global vault capacity.
        let user_vault_count = state
            .vaults
            .values()
            .filter(|v| v.user_id == rec_ref.user_id)
            .count();
        if user_vault_count >= self.max_vault_sessions_per_user {
            return Err(HandoverError::new(
                HandoverErrorKind::CapacityExceeded,
                "per-user active Diary vault session limit reached",
            ));
        }
        let Some(record) = state.tickets.remove(&key) else {
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "handover ticket missing, expired, or already used",
            ));
        };

        let vault_token = generate_secret_token();
        let vault_hash = sha256_bytes(vault_token.as_bytes());
        let csrf_token = generate_secret_token();
        let csrf_hash = sha256_bytes(csrf_token.as_bytes());
        let vault_expires_at_ms = now_ms.saturating_add(self.vault_ttl_ms);
        let max_age_secs = self.vault_ttl_ms / 1000;
        let cookie_raw = policy
            .format_diary_cookie(
                DIARY_VAULT_COOKIE,
                &vault_token,
                true,
                "Lax",
                Some(max_age_secs),
            )
            .map_err(|_| {
                HandoverError::new(
                    HandoverErrorKind::InvalidInput,
                    "failed to build host-only Diary vault cookie",
                )
            })?;
        let csrf_cookie_raw = policy
            .format_diary_cookie(
                DIARY_CSRF_COOKIE,
                &csrf_token,
                false,
                "Lax",
                Some(max_age_secs),
            )
            .map_err(|_| {
                HandoverError::new(
                    HandoverErrorKind::InvalidInput,
                    "failed to build host-only Diary CSRF cookie",
                )
            })?;
        let set_cookie = Zeroizing::new(cookie_raw);
        let csrf_cookie = Zeroizing::new(csrf_cookie_raw);

        state.vaults.insert(
            vault_hash,
            VaultSessionRecord {
                user_id: record.user_id.clone(),
                session_id_hash: record.session_id_hash,
                credential_epoch: record.credential_epoch,
                csrf_hash,
                expires_at_ms: vault_expires_at_ms,
            },
        );
        Ok(VaultExchangeResult {
            vault_token,
            set_cookie,
            csrf_token,
            csrf_cookie,
            redirect_to: record.target_path,
            user_id: record.user_id,
            session_id_hash: record.session_id_hash,
            credential_epoch: record.credential_epoch,
            expires_at_ms: vault_expires_at_ms,
        })
    }

    /// Verify an active vault session token against `current_epoch` and `now_ms`.
    /// Purges the vault session immediately if expired or if its `credential_epoch` mismatches.
    pub fn verify_vault_token(
        &self,
        raw_token: &str,
        current_epoch: u64,
        now_ms: u64,
    ) -> Result<ActiveVaultSession, HandoverError> {
        if raw_token.is_empty()
            || raw_token.len() > 128
            || has_control_or_newline(raw_token)
            || raw_token.chars().any(char::is_whitespace)
        {
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "invalid vault token",
            ));
        }

        let token_hash = sha256_bytes(raw_token.as_bytes());
        let mut state = self.lock_state()?;
        state.prune_expired(now_ms, self.mint_rate_window_ms);
        let matched_key = state
            .vaults
            .keys()
            .find(|k| crate::fork_door::ct_eq_32(k, &token_hash))
            .copied();
        let Some(key) = matched_key else {
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "vault session missing or expired",
            ));
        };
        let Some(rec) = state.vaults.get(&key) else {
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "vault session missing or expired",
            ));
        };
        if rec.expires_at_ms <= now_ms || rec.credential_epoch != current_epoch {
            state.vaults.remove(&key);
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "vault session expired or revoked",
            ));
        }
        Ok(ActiveVaultSession {
            user_id: rec.user_id.clone(),
            session_id_hash: rec.session_id_hash,
            credential_epoch: rec.credential_epoch,
            csrf_hash: rec.csrf_hash,
            expires_at_ms: rec.expires_at_ms,
        })
    }

    /// Instantly purge all pending tickets and active vault sessions bound to a parent session.
    pub fn revoke_session(&self, session_id_hash: &[u8; 32]) -> (usize, usize) {
        let Ok(mut state) = self.state.lock() else {
            return (0, 0);
        };
        let before_t = state.tickets.len();
        let before_v = state.vaults.len();
        state
            .tickets
            .retain(|_, rec| !crate::fork_door::ct_eq_32(&rec.session_id_hash, session_id_hash));
        state
            .vaults
            .retain(|_, rec| !crate::fork_door::ct_eq_32(&rec.session_id_hash, session_id_hash));
        (
            before_t.saturating_sub(state.tickets.len()),
            before_v.saturating_sub(state.vaults.len()),
        )
    }

    /// Instantly purge all pending tickets and active vault sessions for `user_id`.
    pub fn revoke_user_vaults(&self, user_id: &str) -> (usize, usize) {
        let Ok(mut state) = self.state.lock() else {
            return (0, 0);
        };
        let before_t = state.tickets.len();
        let before_v = state.vaults.len();
        state.tickets.retain(|_, rec| rec.user_id != user_id);
        state.vaults.retain(|_, rec| rec.user_id != user_id);
        (
            before_t.saturating_sub(state.tickets.len()),
            before_v.saturating_sub(state.vaults.len()),
        )
    }

    /// Instantly lock Diary access for `user_id` by purging all pending tickets and active vaults.
    pub fn lock_diary_for_user(&self, user_id: &str) -> (usize, usize) {
        self.revoke_user_vaults(user_id)
    }

    /// Purge all pending tickets and active vault sessions for `user_id` below `new_epoch`.
    pub fn bump_credential_epoch(&self, user_id: &str, new_epoch: u64) -> (usize, usize) {
        let Ok(mut state) = self.state.lock() else {
            return (0, 0);
        };
        let before_t = state.tickets.len();
        let before_v = state.vaults.len();
        state
            .tickets
            .retain(|_, rec| rec.user_id != user_id || rec.credential_epoch >= new_epoch);
        state
            .vaults
            .retain(|_, rec| rec.user_id != user_id || rec.credential_epoch >= new_epoch);
        (
            before_t.saturating_sub(state.tickets.len()),
            before_v.saturating_sub(state.vaults.len()),
        )
    }

    /// Constant-time lookup of an active, unexpired vault session without removing it.
    pub fn lookup_vault_owner(
        &self,
        raw_token: &str,
        now_ms: u64,
    ) -> Result<ActiveVaultSession, HandoverError> {
        if raw_token.is_empty()
            || raw_token.len() > 128
            || has_control_or_newline(raw_token)
            || raw_token.chars().any(char::is_whitespace)
        {
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "invalid vault token",
            ));
        }
        let token_hash = sha256_bytes(raw_token.as_bytes());
        let mut state = self.lock_state()?;
        state.prune_expired(now_ms, self.mint_rate_window_ms);
        let matched_key = state
            .vaults
            .keys()
            .find(|k| crate::fork_door::ct_eq_32(k, &token_hash))
            .copied();
        let Some(key) = matched_key else {
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "vault session missing or expired",
            ));
        };
        let Some(rec) = state.vaults.get(&key) else {
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "vault session missing or expired",
            ));
        };
        if rec.expires_at_ms <= now_ms {
            state.vaults.remove(&key);
            return Err(HandoverError::new(
                HandoverErrorKind::Unauthorized,
                "vault session expired",
            ));
        }
        Ok(ActiveVaultSession {
            user_id: rec.user_id.clone(),
            session_id_hash: rec.session_id_hash,
            credential_epoch: rec.credential_epoch,
            csrf_hash: rec.csrf_hash,
            expires_at_ms: rec.expires_at_ms,
        })
    }

    /// Snapshot `(user_id, session_id_hash, credential_epoch)` for all pending tickets and active
    /// vault sessions so account-revocation hooks can verify liveness against SQLite.
    pub fn active_sessions(&self) -> Vec<(String, [u8; 32], u64)> {
        let Ok(state) = self.state.lock() else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(state.tickets.len().saturating_add(state.vaults.len()));
        for rec in state.tickets.values() {
            out.push((rec.user_id.clone(), rec.session_id_hash, rec.credential_epoch));
        }
        for rec in state.vaults.values() {
            out.push((rec.user_id.clone(), rec.session_id_hash, rec.credential_epoch));
        }
        out
    }
}

/// Top-level host-routing intercept returned by [`classify_for_app`].
/// Always `None` when `NOEVIA_DIARY_ORIGIN` is unset/empty (100% no-op).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppRoute {
    /// Request targets `diary_origin`: dispatch exclusively through [`serve_diary_origin`].
    DiaryHost,
    /// `public_origin` `/api/diary/handover` mint endpoint (when `diary_origin` is active).
    PublicHandoverMint,
    /// Direct `/api/diary*` (or Diary connector API) on any non-`diary_origin` host -> `404 no-store`.
    PublicDiaryRefused,
    /// Missing, duplicate, malformed, or trailing-dot `Host` header while policy is active -> `400`.
    InvalidHost,
}

/// Classify an incoming request against the active Option A policy.
/// Returns `None` immediately when `app.config.diary_origin` is `None`.
pub fn classify_for_app(app: &crate::App, req: &Request<Body>) -> Option<AppRoute> {
    let policy = app.config.diary_origin.as_ref()?;
    let raw_host = match single_header(req.headers(), header::HOST.as_str()) {
        Ok(Some(h)) => h,
        Ok(None) | Err(()) => return Some(AppRoute::InvalidHost),
    };
    let Ok(req_host) = normalize_request_host(raw_host) else {
        return Some(AppRoute::InvalidHost);
    };
    if req_host == policy.diary.host {
        return Some(AppRoute::DiaryHost);
    }
    let raw_path = req.uri().path();
    let norm_path = crate::identity::whatwg_pathname_of(req.uri());
    if req_host == policy.public.host
        && raw_path == DIARY_HANDOVER_MINT_PATH
        && norm_path.as_deref() == Some(DIARY_HANDOVER_MINT_PATH)
    {
        return Some(AppRoute::PublicHandoverMint);
    }
    // Fail closed for Diary API targets on ANY non-`diary_origin` host (including alt hosts).
    if raw_path.len() > MAX_PATH_LEN || is_diary_api_target_any_form(raw_path) {
        return Some(AppRoute::PublicDiaryRefused);
    }
    if norm_path
        .as_deref()
        .is_some_and(is_diary_api_target_any_form)
    {
        return Some(AppRoute::PublicDiaryRefused);
    }
    None
}

/// `400 bad_request` response for missing, duplicate, or malformed `Host` headers when active.
pub fn invalid_host_response() -> Response<Body> {
    let mut res = crate::reply::json(
        StatusCode::BAD_REQUEST,
        &serde_json::json!({ "error": "bad_request", "code": "bad_request" }),
        true,
    );
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_CONTROL_NO_STORE),
    );
    res.headers_mut().insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("DENY"),
    );
    res.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'"),
    );
    res.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    res.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    res
}

/// `404 no-store` response used on `public_origin` when `diary_origin` is active so T3 JS can
/// never reach Diary API endpoints directly.
pub fn public_diary_not_found() -> Response<Body> {
    let mut res = crate::reply::json(
        StatusCode::NOT_FOUND,
        &serde_json::json!({ "error": "not_found", "code": "not_found" }),
        true,
    );
    res.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'"),
    );
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_CONTROL_NO_STORE),
    );
    res.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    res.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    res
}

fn diary_listener_not_found() -> Response<Body> {
    let mut res = crate::reply::json(
        StatusCode::NOT_FOUND,
        &serde_json::json!({ "error": "not_found", "code": "not_found" }),
        true,
    );
    apply_diary_headers_inner(res.headers_mut(), &build_diary_error_csp(), Some("DENY"));
    res
}

/// Fail-closed `404` returned by the main listener when `NOEVIA_DIARY_LISTEN` is enabled and a
/// request arrives with `Host == diary_origin.host` (enforcing strict physical port separation).
pub fn diary_host_on_main_not_found(app: &crate::App) -> Response<Body> {
    match app.config.diary_origin.as_ref() {
        Some(policy) => diary_json_error(policy, StatusCode::NOT_FOUND, "not_found"),
        None => diary_listener_not_found(),
    }
}

/// Append the single exact `NOEVIA_DIARY_ORIGIN` to `frame-src` on `public_origin` HTML shell
/// responses so the shell can mount `<iframe src="<diary_origin>/diary/_handover#<ticket>">`.
///
/// 100% no-op when `NOEVIA_DIARY_ORIGIN` is unset/empty. Always emits a single
/// `Content-Security-Policy` header and never introduces wildcards.
pub fn allow_frame_src_on_html(app: &crate::App, res: &mut Response<Body>) {
    let Some(policy) = app.config.diary_origin.as_ref() else {
        return;
    };
    let is_html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("text/html"));
    if !is_html {
        return;
    }
    let existing = res
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .unwrap_or(crate::reply::CSP);
    let updated = crate::reply::csp_with_frame_src(existing, policy.diary_origin());
    if let Ok(hv) = HeaderValue::from_str(&updated) {
        res.headers_mut().remove(header::CONTENT_SECURITY_POLICY);
        res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, hv);
    }
}

/// Dedicated router for the optional `NOEVIA_DIARY_LISTEN` listener.
///
/// Enforces `code_net`, service-scope, taint context, and strict `diary_origin`-only routing:
/// only `DiaryOriginDecision::{DiaryApi, DiaryPage, DiaryStatic}` on exact `diary_origin` host
/// pass; `public_origin`, `POST /api/diary/handover`, `/t3/*`, `/api/auth/*`, invalid/unknown
/// hosts, and unknown paths all fail closed with `404` + strict `default-src 'none'` CSP +
/// `X-Frame-Options: DENY` + `Cache-Control: no-store`.
pub fn diary_listener_router(app: Arc<crate::App>) -> axum::Router {
    axum::Router::new()
        .fallback(handle_diary_listener_request)
        .with_state(app)
}

async fn handle_diary_listener_request(
    axum::extract::State(app): axum::extract::State<Arc<crate::App>>,
    axum::extract::ConnectInfo(conn): axum::extract::ConnectInfo<crate::serve::Conn>,
    req: Request<Body>,
) -> Response<Body> {
    if app.config.diary_origin.is_none() {
        return diary_listener_not_found();
    }
    let egress_ctx = crate::egress::EgressContext::for_app(&app);
    let lineage_hdr = crate::hermes_diary_bridge::extract_lineage_header(req.headers());
    egress_ctx.set_lineage(lineage_hdr);
    let ctx_check = egress_ctx.clone();
    crate::egress::scope_context(egress_ctx, async move {
        let Some(policy) = app.config.diary_origin.as_ref() else {
            return diary_listener_not_found();
        };
        if app.code_net.enabled() {
            let local = conn.local; // host-hygiene: allow local-hostname -- Rust field access conn.local, not a hostname
            let refused = match local {
                Some(local) => app.code_net.refuses(local).await,
                None => true,
            };
            if refused {
                return app.code_net.deny();
            }
        }
        match crate::identity::service_scope_pre(&req) {
            crate::identity::Pre::Pass => {}
            crate::identity::Pre::Deny => return crate::identity::forbidden(),
            crate::identity::Pre::Check(creds, path, method) => {
                if let Some(refused) =
                    crate::identity::service_scope_check(&app, *creds, path, method).await
                {
                    return refused;
                }
            }
        }
        let raw_path = req.uri().path();
        let raw_query = req.uri().query();
        let decision = policy.classify_request(req.headers(), raw_path, raw_query);
        if !matches!(
            decision,
            DiaryOriginDecision::DiaryApi
                | DiaryOriginDecision::DiaryPage
                | DiaryOriginDecision::DiaryStatic
        ) || raw_path == DIARY_HANDOVER_MINT_PATH
            || raw_path.starts_with("/api/diary/handover/")
            || raw_path.starts_with("/diary/_handover/")
        {
            return diary_json_error(policy, StatusCode::NOT_FOUND, "not_found");
        }
        let res = Box::pin(serve_diary_origin(&app, conn, req)).await;
        if ctx_check.was_taint_refused() && res.status() != StatusCode::FORBIDDEN {
            return crate::hermes_diary_bridge::diary_tainted_refused_response();
        }
        res
    })
    .await
}

fn diary_json_error(
    policy: &DiaryOriginPolicy,
    status: StatusCode,
    code: &'static str,
) -> Response<Body> {
    let mut res = crate::reply::json(
        status,
        &serde_json::json!({ "error": code, "code": code }),
        true,
    );
    policy.apply_diary_error_headers(res.headers_mut());
    res
}

fn apply_diary_static_headers(headers: &mut HeaderMap) {
    headers.remove(header::CONTENT_SECURITY_POLICY);
    headers.remove(HeaderName::from_static("content-security-policy-report-only"));
    for name in CORS_RESPONSE_HEADERS {
        headers.remove(HeaderName::from_static(name));
    }
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
}

/// Serve a request arriving on `diary_origin` (only reached when `config.diary_origin` is `Some`).
pub async fn serve_diary_origin(
    app: &Arc<crate::App>,
    conn: crate::serve::Conn,
    req: Request<Body>,
) -> Response<Body> {
    let Some(policy) = app.config.diary_origin.as_ref() else {
        return public_diary_not_found();
    };
    let raw_path = req.uri().path().to_owned();
    let raw_query = req.uri().query().map(str::to_owned);
    let decision = policy.classify_request(req.headers(), &raw_path, raw_query.as_deref());
    if !decision.is_allowed() {
        let status = decision.status_code().unwrap_or(StatusCode::NOT_FOUND);
        let code = decision.error_code().unwrap_or("not_found");
        return diary_json_error(policy, status, code);
    }

    // Minting a handover ticket is strictly forbidden on `diary_origin`.
    if raw_path == DIARY_HANDOVER_MINT_PATH
        || raw_path.starts_with("/api/diary/handover/")
    {
        return diary_json_error(policy, StatusCode::NOT_FOUND, "not_found");
    }

    // Dedicated single-use handover mount & exchange endpoint on `diary_origin`.
    if raw_path == DIARY_HANDOVER_PATH {
        return serve_diary_handover_endpoint(app, policy, req).await;
    }
    if raw_path.starts_with("/diary/_handover/") {
        return diary_json_error(policy, StatusCode::NOT_FOUND, "not_found");
    }

    let method = req.method().clone();
    // Non-browser authenticated connector endpoint (`POST /api/diary-connector`):
    // - Takes connector credential auth only (no Diary vault cookie).
    // - Strictly forbids ANY browser `Origin` (including `public_origin`, `next.`, `diary_origin`)
    //   and ANY `Sec-Fetch-Site` header so browser JS can never invoke it.
    if raw_path == "/api/diary-connector" {
        if method != Method::POST {
            return diary_json_error(policy, StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed");
        }
        if req.headers().get(header::ORIGIN).is_some()
            || req.headers().get("sec-fetch-site").is_some()
        {
            return diary_json_error(policy, StatusCode::FORBIDDEN, "forbidden_origin");
        }
        let mut res =
            crate::diary_routes::serve_with_vault(app, conn, req, raw_path, None).await;
        if policy.validate_diary_response_cookies(res.headers()).is_err() {
            res.headers_mut().remove(header::SET_COOKIE);
            return diary_json_error(
                policy,
                StatusCode::INTERNAL_SERVER_ERROR,
                "cookie_policy_violation",
            );
        }
        policy.apply_diary_error_headers(res.headers_mut());
        return res;
    }

    if let Err(err) = policy.check_diary_request(&method, decision, req.headers()) {
        return diary_json_error(policy, StatusCode::FORBIDDEN, err.code);
    }

    match decision {
        DiaryOriginDecision::DiaryApi => {
            if !is_rust_owned_diary_api_route(&raw_path) {
                return diary_json_error(policy, StatusCode::NOT_FOUND, "not_found");
            }
            if raw_path == DIARY_LOCK_PATH {
                return serve_diary_lock(app, policy, &method, req.headers()).await;
            }
            if raw_path == "/api/diary/context"
                && !matches!(method, Method::GET | Method::POST)
            {
                return diary_json_error(
                    policy,
                    StatusCode::METHOD_NOT_ALLOWED,
                    "method_not_allowed",
                );
            }
            // Strictly enforce the single-use step-up-gated `__Host-noevia_diary_vault` cookie
            // and live parent session + `credential_epoch` on every browser Diary API call.
            let vault_tok = match extract_single_vault_cookie(req.headers()) {
                Ok(Some(tok)) => tok,
                Ok(None) | Err(()) => {
                    return diary_json_error(policy, StatusCode::UNAUTHORIZED, "unauthorized");
                }
            };
            let now_ms = u64::try_from(crate::identity::now_ms()).unwrap_or(0);
            let Ok(owner) = app
                .diary_vault_handover
                .lookup_vault_owner(&vault_tok, now_ms)
            else {
                return diary_json_error(policy, StatusCode::UNAUTHORIZED, "unauthorized");
            };
            let app_c = Arc::clone(app);
            let sid_hex = encode_hex_32(&owner.session_id_hash);
            let uid = owner.user_id.clone();
            let epoch = owner.credential_epoch;
            let live = tokio::task::spawn_blocking(move || {
                diary_parent_session_live_sync(&app_c, &sid_hex, &uid, epoch)
            })
            .await;
            if !matches!(live, Ok(Ok(true))) {
                app.diary_vault_handover
                    .revoke_session(&owner.session_id_hash);
                return diary_json_error(policy, StatusCode::UNAUTHORIZED, "unauthorized");
            }
            let Ok(verified) = app
                .diary_vault_handover
                .verify_vault_token(&vault_tok, epoch, now_ms)
            else {
                return diary_json_error(policy, StatusCode::UNAUTHORIZED, "unauthorized");
            };
            let vault_auth = crate::diary_routes::VerifiedVaultAuth {
                user_id: verified.user_id,
                session_id_hash_hex: encode_hex_32(&verified.session_id_hash),
                credential_epoch: verified.credential_epoch,
                diary_origin: policy.diary_origin().to_owned(),
                csrf_hash: verified.csrf_hash,
            };

            let mut res = crate::diary_routes::serve_with_vault(
                app,
                conn,
                req,
                raw_path,
                Some(vault_auth),
            )
            .await;
            if policy.validate_diary_response_cookies(res.headers()).is_err() {
                res.headers_mut().remove(header::SET_COOKIE);
                return diary_json_error(
                    policy,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "cookie_policy_violation",
                );
            }
            policy.apply_diary_error_headers(res.headers_mut());
            res
        }
        DiaryOriginDecision::DiaryPage => {
            let statics = app.statics.clone();
            let headers = req.headers().clone();
            let path = raw_path;
            let mut res =
                tokio::task::spawn_blocking(move || statics.serve(&method, &headers, &path))
                    .await
                    .unwrap_or_else(|_| {
                        crate::reply::error(StatusCode::INTERNAL_SERVER_ERROR, "read error", false)
                    });
            if res.status().is_success() {
                policy.apply_diary_response_headers(res.headers_mut());
            } else {
                policy.apply_diary_error_headers(res.headers_mut());
            }
            res
        }
        DiaryOriginDecision::DiaryStatic => {
            let statics = app.statics.clone();
            let headers = req.headers().clone();
            let path = raw_path;
            let mut res =
                tokio::task::spawn_blocking(move || statics.serve(&method, &headers, &path))
                    .await
                    .unwrap_or_else(|_| {
                        crate::reply::error(StatusCode::INTERNAL_SERVER_ERROR, "read error", false)
                    });
            apply_diary_static_headers(res.headers_mut());
            res
        }
        _ => diary_json_error(policy, StatusCode::NOT_FOUND, "not_found"),
    }
}

async fn serve_diary_lock(
    app: &Arc<crate::App>,
    policy: &DiaryOriginPolicy,
    method: &Method,
    headers: &HeaderMap,
) -> Response<Body> {
    if *method != Method::POST {
        return diary_json_error(policy, StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed");
    }
    if has_conflicting_non_vault_creds(headers) {
        return diary_json_error(policy, StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let vault_tok = match extract_single_vault_cookie(headers) {
        Ok(Some(tok)) => tok,
        Ok(None) | Err(()) => {
            return diary_json_error(policy, StatusCode::UNAUTHORIZED, "unauthorized");
        }
    };
    let now_ms = u64::try_from(crate::identity::now_ms()).unwrap_or(0);
    let Ok(owner) = app
        .diary_vault_handover
        .lookup_vault_owner(&vault_tok, now_ms)
    else {
        return diary_json_error(policy, StatusCode::UNAUTHORIZED, "unauthorized");
    };
    let app_c = Arc::clone(app);
    let sid_hex = encode_hex_32(&owner.session_id_hash);
    let uid = owner.user_id.clone();
    let epoch = owner.credential_epoch;
    let live = tokio::task::spawn_blocking(move || {
        diary_parent_session_live_sync(&app_c, &sid_hex, &uid, epoch)
    })
    .await;
    if !matches!(live, Ok(Ok(true))) {
        app.diary_vault_handover
            .revoke_session(&owner.session_id_hash);
        return diary_json_error(policy, StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let Ok(verified) = app
        .diary_vault_handover
        .verify_vault_token(&vault_tok, epoch, now_ms)
    else {
        return diary_json_error(policy, StatusCode::UNAUTHORIZED, "unauthorized");
    };
    // Double-submit CSRF check (Origin == diary_origin and Sec-Fetch-Site: same-origin are
    // already verified by `policy.check_diary_request` before reaching this handler).
    let csrf_hdr = match single_header(headers, "x-csrf-token") {
        Ok(Some(v)) if !v.is_empty() => v,
        _ => return diary_json_error(policy, StatusCode::FORBIDDEN, "invalid_csrf"),
    };
    let csrf_cookie = match extract_single_cookie(headers, DIARY_CSRF_COOKIE) {
        Ok(Some(v)) if !v.is_empty() => v,
        _ => return diary_json_error(policy, StatusCode::FORBIDDEN, "invalid_csrf"),
    };
    let csrf_digest = sha256_bytes(csrf_hdr.as_bytes());
    if !server_auth::js::ct_eq(csrf_hdr, &csrf_cookie)
        || !crate::fork_door::ct_eq_32(&csrf_digest, &verified.csrf_hash)
    {
        return diary_json_error(policy, StatusCode::FORBIDDEN, "invalid_csrf");
    }

    app.diary_vault_handover
        .lock_diary_for_user(&verified.user_id);

    let (Ok(clear_vault), Ok(clear_csrf)) = (
        policy.format_diary_cookie(DIARY_VAULT_COOKIE, "", true, "Lax", Some(0)),
        policy.format_diary_cookie(DIARY_CSRF_COOKIE, "", false, "Lax", Some(0)),
    ) else {
        return diary_json_error(
            policy,
            StatusCode::INTERNAL_SERVER_ERROR,
            "cookie_policy_violation",
        );
    };
    let mut res = crate::reply::json(
        StatusCode::OK,
        &serde_json::json!({ "ok": true, "locked": true }),
        true,
    );
    policy.apply_diary_error_headers(res.headers_mut());
    if let Ok(mut hv) = HeaderValue::from_str(&clear_vault) {
        hv.set_sensitive(true);
        res.headers_mut().append(header::SET_COOKIE, hv);
    }
    if let Ok(mut hv) = HeaderValue::from_str(&clear_csrf) {
        hv.set_sensitive(true);
        res.headers_mut().append(header::SET_COOKIE, hv);
    }
    if policy.validate_diary_response_cookies(res.headers()).is_err() {
        res.headers_mut().remove(header::SET_COOKIE);
        return diary_json_error(
            policy,
            StatusCode::INTERNAL_SERVER_ERROR,
            "cookie_policy_violation",
        );
    }
    res
}

async fn serve_diary_handover_endpoint(
    app: &Arc<crate::App>,
    policy: &DiaryOriginPolicy,
    req: Request<Body>,
) -> Response<Body> {
    match *req.method() {
        Method::GET | Method::HEAD => {
            let html = policy.build_handover_html();
            let mut res = Response::new(if *req.method() == Method::HEAD {
                Body::empty()
            } else {
                Body::from(html.body)
            });
            *res.status_mut() = StatusCode::OK;
            *res.headers_mut() = html.headers;
            res
        }
        Method::POST => {
            let (parts, body) = req.into_parts();
            // Validate Origin / Sec-Fetch-Site / X-Noevia-Diary-Handover BEFORE reading body.
            if let Err(err) = check_handover_exchange_headers(policy, &parts.headers) {
                return diary_json_error(policy, err.status_code(), err.code);
            }
            let Ok(bytes) = axum::body::to_bytes(body, MAX_HANDOVER_BODY_BYTES).await else {
                return diary_json_error(policy, StatusCode::BAD_REQUEST, "invalid_body");
            };
            let parsed: Result<serde_json::Value, _> = serde_json::from_slice(&bytes);
            let Some(ticket) = parsed
                .ok()
                .and_then(|v| v.get("ticket").and_then(serde_json::Value::as_str).map(str::to_owned))
            else {
                return diary_json_error(policy, StatusCode::UNAUTHORIZED, "unauthorized");
            };
            let now_ms = u64::try_from(crate::identity::now_ms()).unwrap_or(0);
            match app
                .diary_vault_handover
                .exchange_handover_ticket(policy, &ticket, &parts.headers, now_ms)
            {
                Ok(exchanged) => {
                    // Re-check parent session liveness / disabled_at / credential_epoch before
                    // emitting vault or CSRF cookies. The ticket is already burned atomically; if
                    // the parent session died within the 15s ticket TTL, purge immediately.
                    let app_c = Arc::clone(app);
                    let sid_hex = encode_hex_32(exchanged.session_id_hash());
                    let uid = exchanged.user_id().to_owned();
                    let epoch = exchanged.credential_epoch();
                    let live = tokio::task::spawn_blocking(move || {
                        diary_parent_session_live_sync(&app_c, &sid_hex, &uid, epoch)
                    })
                    .await;
                    if !matches!(live, Ok(Ok(true))) {
                        app.diary_vault_handover
                            .revoke_session(exchanged.session_id_hash());
                        return diary_json_error(policy, StatusCode::UNAUTHORIZED, "unauthorized");
                    }
                    let mut res = crate::reply::json(
                        StatusCode::OK,
                        &serde_json::json!({
                            "ok": true,
                            "redirectTo": exchanged.redirect_to(),
                        }),
                        true,
                    );
                    policy.apply_diary_error_headers(res.headers_mut());
                    if let Ok(mut hv) = HeaderValue::from_str(exchanged.set_cookie()) {
                        hv.set_sensitive(true);
                        res.headers_mut().append(header::SET_COOKIE, hv);
                    }
                    if let Ok(mut hv) = HeaderValue::from_str(exchanged.csrf_cookie()) {
                        hv.set_sensitive(true);
                        res.headers_mut().append(header::SET_COOKIE, hv);
                    }
                    res
                }
                Err(err) => diary_json_error(policy, err.status_code(), err.code),
            }
        }
        _ => diary_json_error(policy, StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed"),
    }
}

/// Serve `POST /api/diary/handover` on `public_origin` (only reached when `config.diary_origin` is `Some`).
/// Requires same-origin CSRF + verified browser session + fresh step-up (`<= 5 min`).
pub async fn serve_public_handover_mint(
    app: &Arc<crate::App>,
    req: Request<Body>,
) -> Response<Body> {
    let Some(policy) = app.config.diary_origin.as_ref() else {
        return public_diary_not_found();
    };
    if *req.method() != Method::POST {
        let mut res = crate::reply::json(
            StatusCode::METHOD_NOT_ALLOWED,
            &serde_json::json!({ "error": "method_not_allowed", "code": "method_not_allowed" }),
            true,
        );
        res.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(CACHE_CONTROL_NO_STORE),
        );
        return res;
    }

    let (parts, body) = req.into_parts();
    let origin = single_header(&parts.headers, header::ORIGIN.as_str());
    let fetch_site = single_header(&parts.headers, "sec-fetch-site");
    if !matches!(origin, Ok(Some(o)) if o == policy.public_origin())
        || !matches!(fetch_site, Ok(Some("same-origin")))
    {
        return public_json_error(StatusCode::FORBIDDEN, "forbidden_origin");
    }

    let creds = Creds::from_headers(
        parts.method.as_str(),
        parts
            .headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_bytes())),
    );
    let layer = Arc::clone(&app.identity);
    let id = match tokio::task::spawn_blocking(move || {
        layer.gate_current_blocking(&creds, DIARY_HANDOVER_MINT_PATH)
    })
    .await
    {
        Ok(Ok(id)) => id,
        Ok(Err(rej)) => return axum::response::IntoResponse::into_response(rej),
        Err(_) => return public_json_error(StatusCode::SERVICE_UNAVAILABLE, "auth_unavailable"),
    };
    let Credential::Session { id_hash, .. } = &id.credential else {
        return public_json_error(StatusCode::FORBIDDEN, "session_required");
    };
    if !id.user.diary_enabled {
        return public_json_error(StatusCode::FORBIDDEN, "diary_disabled");
    }
    let Some(session_id_hash) = decode_hex_32(id_hash) else {
        return public_json_error(StatusCode::UNAUTHORIZED, "unauthorized");
    };

    let Ok(bytes) = axum::body::to_bytes(body, MAX_HANDOVER_BODY_BYTES).await else {
        return public_json_error(StatusCode::BAD_REQUEST, "invalid_body");
    };
    let target_path = if bytes.trim_ascii().is_empty() {
        "/diary".to_owned()
    } else {
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return public_json_error(StatusCode::BAD_REQUEST, "invalid_json");
        };
        match v.get("targetPath") {
            None | Some(serde_json::Value::Null) => "/diary".to_owned(),
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(_) => return public_json_error(StatusCode::BAD_REQUEST, "invalid_target"),
        }
    };

    let app_c = Arc::clone(app);
    let uid = id.user.id.clone();
    let sid_hex = id_hash.clone();
    let step_up = tokio::task::spawn_blocking(move || {
        read_session_step_up_and_epoch(&app_c, &sid_hex, &uid)
    })
    .await;
    let Ok(Ok((reauth_at_ms, credential_epoch, diary_enabled))) = step_up else {
        return public_json_error(StatusCode::SERVICE_UNAVAILABLE, "auth_unavailable");
    };
    if !diary_enabled {
        return public_json_error(StatusCode::FORBIDDEN, "diary_disabled");
    }

    let now_ms = u64::try_from(crate::identity::now_ms()).unwrap_or(0);
    let minted = match app.diary_vault_handover.mint_handover_ticket(
        &HandoverMintRequest {
            user_id: id.user.id,
            session_id_hash,
            credential_epoch,
            reauth_at_ms,
            target_path,
        },
        now_ms,
    ) {
        Ok(t) => t,
        Err(err) => return public_json_error(err.status_code(), err.code),
    };

    let mut res = crate::reply::json(
        StatusCode::OK,
        &serde_json::json!({
            "ok": true,
            "handoverUrl": minted.handover_url(policy),
            "expiresAtMs": minted.expires_at_ms(),
        }),
        true,
    );
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_CONTROL_NO_STORE),
    );
    res.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    res.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    res
}

fn public_json_error(status: StatusCode, code: &'static str) -> Response<Body> {
    let mut res = crate::reply::json(
        status,
        &serde_json::json!({ "error": code, "code": code }),
        true,
    );
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_CONTROL_NO_STORE),
    );
    res.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    res
}

fn read_session_step_up_and_epoch(
    app: &crate::App,
    session_id_hash_hex: &str,
    user_id: &str,
) -> Result<(Option<u64>, u64, bool), ()> {
    use server_auth::js;
    use server_store::rusqlite::types::Value as SqlValue;
    let store = app.identity.store_blocking().map_err(|_| ())?;
    store
        .read(|r| {
            let has_reauth_col = r
                .row(
                    "SELECT 1 FROM pragma_table_info('sessions') WHERE name='reauth_at'",
                    (),
                    |row| row.get::<_, i64>(0),
                )?
                .is_some();
            let user_row = r.row(
                "SELECT u.credential_epoch, f.diary_enabled \
                 FROM users u LEFT JOIN user_features f ON f.user_id=u.id \
                 WHERE u.id=?1 AND (u.disabled_at IS NULL OR u.disabled_at=0)",
                [user_id],
                |row| Ok((row.get::<_, SqlValue>(0)?, row.get::<_, SqlValue>(1)?)),
            )?;
            let Some((epoch_val, diary_enabled_val)) = user_row else {
                return Ok(None);
            };
            let epoch = match epoch_val {
                SqlValue::Integer(e) if e >= 0 => u64::try_from(e).unwrap_or(0),
                _ => return Ok(None),
            };
            let diary_enabled = js::truthy(&diary_enabled_val);
            let reauth_at = if has_reauth_col {
                match r.row(
                    "SELECT reauth_at FROM sessions WHERE id_hash=?1 AND user_id=?2",
                    (session_id_hash_hex, user_id),
                    |row| row.get::<_, SqlValue>(0),
                )? {
                    Some(SqlValue::Integer(t)) if t >= 0 => u64::try_from(t).ok(),
                    _ => None,
                }
            } else {
                None
            };
            Ok(Some((reauth_at, epoch, diary_enabled)))
        })
        .map_err(|_| ())?
        .ok_or(())
}

/// Sign-out hook for `POST /api/auth/logout` (100% no-op when `diary_origin` is disabled).
pub async fn before_sign_out(app: &Arc<crate::App>, creds: &Creds) -> Option<[u8; 32]> {
    app.config.diary_origin.as_ref()?;
    let layer = Arc::clone(&app.identity);
    let creds = creds.clone();
    let id = tokio::task::spawn_blocking(move || {
        layer.gate_current_blocking(&creds, crate::fork_door::SIGN_OUT_PATH)
    })
    .await
    .ok()?
    .ok()?;
    match id.credential {
        Credential::Session { id_hash, .. } => decode_hex_32(&id_hash),
        _ => None,
    }
}

/// Instantly purge pending tickets and active Diary vault sessions after sign-out completes.
pub fn after_sign_out(app: &Arc<crate::App>, session_id_hash: &[u8; 32]) {
    if app.config.diary_origin.is_some() {
        app.diary_vault_handover.revoke_session(session_id_hash);
    }
}

/// Instantly purge pending tickets and active Diary vault sessions for a deleted user.
/// 100% no-op when `NOEVIA_DIARY_ORIGIN` is unset/empty.
pub fn after_user_deleted(app: &Arc<crate::App>, user_id: &str) {
    if app.config.diary_origin.is_some() {
        app.diary_vault_handover.revoke_user_vaults(user_id);
    }
}

/// Purge Diary vault sessions/tickets for any snapshotted user whose `user_features.diary_enabled`
/// row was explicitly turned off (`0` / falsy) via `PUT /api/profile/features`.
/// Missing `user_features` rows are left untouched here to avoid unintended revocation of accounts
/// that have not yet written a feature row.
pub async fn after_features_updated(
    app: &Arc<crate::App>,
    before: Vec<(String, [u8; 32], u64)>,
) {
    if app.config.diary_origin.is_none() {
        return;
    }
    let mut users: HashSet<String> = HashSet::new();
    for (uid, _, _) in before {
        users.insert(uid);
    }
    if users.is_empty() {
        return;
    }
    let users_fallback: Vec<String> = users.iter().cloned().collect();
    let app_c = Arc::clone(app);
    let disabled_users: Vec<String> = tokio::task::spawn_blocking(move || {
        use server_auth::js;
        use server_store::rusqlite::types::Value as SqlValue;
        let Ok(store) = app_c.identity.store_blocking() else {
            return users.into_iter().collect();
        };
        let mut to_revoke = Vec::new();
        for uid in users {
            let row = store.read(|r| {
                r.row(
                    "SELECT diary_enabled FROM user_features WHERE user_id=?1",
                    [uid.as_str()],
                    |row| row.get::<_, SqlValue>(0),
                )
            });
            match row {
                Ok(Some(val)) if !js::truthy(&val) => to_revoke.push(uid),
                Err(_) => to_revoke.push(uid),
                _ => {}
            }
        }
        to_revoke
    })
    .await
    .unwrap_or(users_fallback);
    for uid in disabled_users {
        app.diary_vault_handover.revoke_user_vaults(&uid);
    }
}

/// Snapshot active Diary vault sessions before account revocation / disable / recovery endpoints.
pub fn before_sessions_ended(app: &Arc<crate::App>) -> Option<Vec<(String, [u8; 32], u64)>> {
    app.config.diary_origin.as_ref()?;
    let sessions = app.diary_vault_handover.active_sessions();
    (!sessions.is_empty()).then_some(sessions)
}

/// Purge any Diary vault session/ticket whose parent session is no longer live or whose
/// `credential_epoch` changed.
pub async fn after_sessions_ended(
    app: &Arc<crate::App>,
    before: Vec<(String, [u8; 32], u64)>,
) {
    if app.config.diary_origin.is_none() {
        return;
    }
    let app_c = Arc::clone(app);
    let before_c = before.clone();
    let dead: Vec<[u8; 32]> = tokio::task::spawn_blocking(move || {
        let mut to_revoke = Vec::new();
        for (uid, sid_hash, epoch) in &before_c {
            let sid_hex = encode_hex_32(sid_hash);
            let live = diary_parent_session_live_sync(&app_c, &sid_hex, uid, *epoch);
            if !matches!(live, Ok(true)) {
                to_revoke.push(*sid_hash);
            }
        }
        to_revoke
    })
    .await
    .unwrap_or_else(|_| before.iter().map(|(_, s, _)| *s).collect());
    for sid_hash in dead {
        app.diary_vault_handover.revoke_session(&sid_hash);
    }
}

fn diary_parent_session_live_sync(
    app: &crate::App,
    session_id_hash_hex: &str,
    expected_user_id: &str,
    expected_epoch: u64,
) -> Result<bool, ()> {
    use server_auth::js;
    use server_store::rusqlite::types::Value as SqlValue;
    let store = app.identity.store_blocking().map_err(|_| ())?;
    let now = crate::identity::now_ms() as f64;
    let found = store
        .read(|r| {
            r.row(
                "SELECT s.expires_at, s.last_seen_at, u.id, u.disabled_at, u.credential_epoch, f.diary_enabled \
                 FROM sessions s JOIN users u ON u.id=s.user_id \
                 LEFT JOIN user_features f ON f.user_id=u.id \
                 WHERE s.id_hash=?1",
                [session_id_hash_hex],
                |row| {
                    Ok((
                        row.get::<_, SqlValue>(0)?,
                        row.get::<_, SqlValue>(1)?,
                        row.get::<_, SqlValue>(2)?,
                        row.get::<_, SqlValue>(3)?,
                        row.get::<_, SqlValue>(4)?,
                        row.get::<_, SqlValue>(5)?,
                    ))
                },
            )
        })
        .map_err(|_| ())?;
    let Some((expires_at, last_seen_at, uid, disabled_at, epoch, diary_enabled)) = found else {
        return Ok(false);
    };
    let epoch_ok = matches!(epoch, SqlValue::Integer(i) if u64::try_from(i).ok() == Some(expected_epoch));
    let exp_ok = js::number(&expires_at).is_some_and(|e| e > now);
    let idle_ok = js::number(&last_seen_at).is_some_and(|l| l + server_auth::identity::IDLE_MS > now);
    let live = js::text(&uid).is_some_and(|u| u == expected_user_id)
        && !js::truthy(&disabled_at)
        && js::truthy(&diary_enabled)
        && exp_ok
        && idle_ok
        && epoch_ok;
    Ok(live)
}

fn decode_hex_32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = [0u8; 32];
    for (idx, slot) in out.iter_mut().enumerate() {
        let hi = hex_val(*bytes.get(idx.saturating_mul(2))?)?;
        let lo = hex_val(*bytes.get(idx.saturating_mul(2).saturating_add(1))?)?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

fn is_rust_owned_diary_api_route(path: &str) -> bool {
    matches!(
        path,
        "/api/diary"
            | "/api/diary/lock"
            | "/api/diary-connector"
            | "/api/diary/context"
            | "/api/diary/local-exchange"
            | "/api/diary/tag-suggestions"
            | "/api/profile/diary-connectors"
    ) || path
        .strip_prefix("/api/profile/diary-connectors/")
        .is_some_and(|id| !id.is_empty() && !id.contains('/'))
        || server_diary::routes::Route::from_path(path).is_some()
}

fn has_conflicting_non_vault_creds(headers: &HeaderMap) -> bool {
    if headers.get(header::AUTHORIZATION).is_some() {
        return true;
    }
    for raw in headers.get_all(header::COOKIE) {
        let Ok(s) = raw.to_str() else {
            return true;
        };
        for pair in s.split(';') {
            if let Some((name, _)) = pair.trim().split_once('=') {
                if matches!(name.trim(), "__Host-noevia_session" | "cowork_session") {
                    return true;
                }
            }
        }
    }
    false
}

fn extract_single_vault_cookie(headers: &HeaderMap) -> Result<Option<String>, ()> {
    extract_single_cookie(headers, DIARY_VAULT_COOKIE)
}

fn extract_single_cookie(headers: &HeaderMap, target: &str) -> Result<Option<String>, ()> {
    let mut found: Option<String> = None;
    for raw_hdr in headers.get_all(header::COOKIE) {
        let s = raw_hdr.to_str().map_err(|_| ())?;
        if has_control_or_newline(s) {
            return Err(());
        }
        for pair in s.split(';') {
            let trimmed = pair.trim();
            if let Some((name, val)) = trimmed.split_once('=') {
                if name.trim() == target {
                    if found.is_some() {
                        return Err(());
                    }
                    let v = val.trim();
                    if v.is_empty() {
                        return Err(());
                    }
                    found = Some(v.to_owned());
                }
            }
        }
    }
    Ok(found)
}

fn encode_hex_32(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        if let Some(&hi) = HEX.get(usize::from(b >> 4)) {
            out.push(hi as char);
        }
        if let Some(&lo) = HEX.get(usize::from(b & 0x0f)) {
            out.push(lo as char);
        }
    }
    out
}

fn sha256_bytes(input: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(input);
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_slice());
    out
}

fn generate_secret_token() -> Zeroizing<String> {
    let mut raw = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(raw.as_mut());
    Zeroizing::new(URL_SAFE_NO_PAD.encode(raw.as_ref()))
}

fn check_handover_exchange_headers(
    policy: &DiaryOriginPolicy,
    headers: &HeaderMap,
) -> Result<(), HandoverError> {
    let origin = single_header(headers, header::ORIGIN.as_str()).map_err(|_| {
        HandoverError::new(
            HandoverErrorKind::ForbiddenOrigin,
            "Origin header must be single valid UTF-8",
        )
    })?;
    if origin != Some(policy.diary.origin.as_str()) {
        return Err(HandoverError::new(
            HandoverErrorKind::ForbiddenOrigin,
            "Origin must exactly match NOEVIA_DIARY_ORIGIN",
        ));
    }

    // Per W3C Fetch Metadata, a same-origin `fetch()` inside `diary_origin` sends
    // `Sec-Fetch-Site: same-origin` (even when framed by `public_origin`). We currently retain
    // `same-site` alongside `same-origin` pending live browser verification, gated by exact
    // `Origin == diary_origin` and the non-safelisted `X-Noevia-Diary-Handover: 1` header.
    let fetch_site = single_header(headers, "sec-fetch-site").map_err(|_| {
        HandoverError::new(
            HandoverErrorKind::ForbiddenOrigin,
            "Sec-Fetch-Site header must be single valid UTF-8",
        )
    })?;
    if !matches!(fetch_site, Some("same-origin") | Some("same-site")) {
        return Err(HandoverError::new(
            HandoverErrorKind::ForbiddenOrigin,
            "Sec-Fetch-Site must be same-origin or same-site",
        ));
    }

    let handover_hdr = single_header(headers, DIARY_HANDOVER_HEADER).map_err(|_| {
        HandoverError::new(
            HandoverErrorKind::MissingHandoverHeader,
            "X-Noevia-Diary-Handover header must be single valid UTF-8",
        )
    })?;
    if handover_hdr != Some(DIARY_HANDOVER_HEADER_VALUE) {
        return Err(HandoverError::new(
            HandoverErrorKind::MissingHandoverHeader,
            "X-Noevia-Diary-Handover: 1 is required",
        ));
    }
    Ok(())
}

fn validate_handover_target_path(target: &str) -> Result<(), HandoverError> {
    if target.is_empty()
        || target.len() > MAX_PATH_LEN
        || target.contains(';')
        || !is_clean_request_path(target)
    {
        return Err(HandoverError::new(
            HandoverErrorKind::InvalidTarget,
            "target_path must be a clean /diary path without query, hash, or traversal",
        ));
    }
    if target != "/diary" && !target.starts_with("/diary/") {
        return Err(HandoverError::new(
            HandoverErrorKind::InvalidTarget,
            "target_path must be /diary or under /diary/",
        ));
    }
    if target == DIARY_HANDOVER_PATH || target.starts_with("/diary/_handover/") {
        return Err(HandoverError::new(
            HandoverErrorKind::InvalidTarget,
            "target_path must not target /diary/_handover",
        ));
    }
    if let Some(rest) = target.strip_prefix("/diary/") {
        for seg in rest.split('/') {
            let lower = seg.to_ascii_lowercase();
            if lower == "t3" || lower == "api" || lower == "_handover" || seg.starts_with('.') {
                return Err(HandoverError::new(
                    HandoverErrorKind::InvalidTarget,
                    "target_path contains a forbidden segment",
                ));
            }
        }
    }
    Ok(())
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

fn strip_port_lowercase(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let without_port = if let Some(rest) = lower.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            lower.get(..=end + 1).unwrap_or(&lower)
        } else {
            &lower
        }
    } else {
        lower.rsplit_once(':').map_or(lower.as_str(), |(h, _)| h)
    };
    without_port.trim_end_matches('.').to_owned()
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
        "/favicon.ico"
            | "/favicon.svg"
            | "/manifest.webmanifest"
            | "/v2-boot.js"
            | "/layout-mode.js"
            | "/viewport.js"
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

    fn mint_req(
        user_id: &str,
        session_hash: [u8; 32],
        epoch: u64,
        reauth_at_ms: Option<u64>,
        target_path: &str,
    ) -> HandoverMintRequest {
        HandoverMintRequest {
            user_id: user_id.to_owned(),
            session_id_hash: session_hash,
            credential_epoch: epoch,
            reauth_at_ms,
            target_path: target_path.to_owned(),
        }
    }

    fn exchange_headers(origin: &str, fetch_site: &str, handover: Option<&str>) -> HeaderMap {
        let mut pairs = vec![("origin", origin), ("sec-fetch-site", fetch_site)];
        if let Some(h) = handover {
            pairs.push((DIARY_HANDOVER_HEADER, h));
        }
        headers_with(&pairs)
    }

    #[test]
    fn handover_step_up_gate_rejects_missing_stale_and_future_reauth(
    ) -> Result<(), DiaryOriginError> {
        let store = DiaryVaultHandoverStore::new();
        let sess = sha256_bytes(b"parent-session-1");
        let now = 1_000_000u64;

        let missing = store.mint_handover_ticket(
            &mint_req("u1", sess, 1, None, "/diary"),
            now,
        );
        assert_eq!(
            missing.err().map(|e| (e.kind, e.code)),
            Some((HandoverErrorKind::StepUpRequired, "step_up_required"))
        );

        let stale = store.mint_handover_ticket(
            &mint_req("u1", sess, 1, Some(now - STEP_UP_MAX_AGE_MS - 1), "/diary"),
            now,
        );
        assert_eq!(
            stale.err().map(|e| e.kind),
            Some(HandoverErrorKind::StepUpRequired)
        );

        let future = store.mint_handover_ticket(
            &mint_req("u1", sess, 1, Some(now + 1), "/diary"),
            now,
        );
        assert_eq!(
            future.err().map(|e| e.kind),
            Some(HandoverErrorKind::StepUpRequired)
        );

        // Exactly at 5 min boundary succeeds.
        let boundary = store.mint_handover_ticket(
            &mint_req("u1", sess, 1, Some(now - STEP_UP_MAX_AGE_MS), "/diary"),
            now,
        );
        assert!(boundary.is_ok());
        // Debug redacts raw ticket.
        if let Ok(t) = boundary {
            assert!(!format!("{t:?}").contains(t.ticket()));
            assert_eq!(t.expires_at_ms(), now + HANDOVER_TICKET_TTL_MS);
        }
        Ok(())
    }

    #[test]
    fn handover_target_path_wall_blocks_non_diary_and_traversal() {
        let store = DiaryVaultHandoverStore::new();
        let sess = sha256_bytes(b"parent-session-2");
        let now = 2_000_000u64;

        for ok_target in ["/diary", "/diary/", "/diary/today", "/diary/2027/01"] {
            let res = store.mint_handover_ticket(
                &mint_req("u1", sess, 1, Some(now), ok_target),
                now,
            );
            assert!(res.is_ok(), "expected ok for {ok_target}: {res:?}");
        }

        for bad_target in [
            "",
            "/",
            "/t3/",
            "/t3",
            "/api/diary/",
            "/api/diary",
            "/diary-other",
            "/diary/../t3",
            "/diary/./today",
            "/diary//today",
            "/diary/%2f/today",
            "/diary/%2e%2e/t3",
            "/diary/_handover",
            "/diary/_handover/x",
            "/diary/t3",
            "/diary/api/x",
            "/diary/.hidden",
            "/diary?next=/t3",
            "/diary#frag",
            "/diary;x=1",
            "/diary\\today",
        ] {
            let res = store.mint_handover_ticket(
                &mint_req("u1", sess, 1, Some(now), bad_target),
                now,
            );
            assert_eq!(
                res.err().map(|e| e.kind),
                Some(HandoverErrorKind::InvalidTarget),
                "expected InvalidTarget for {bad_target:?}"
            );
        }
    }

    #[test]
    fn handover_html_csp_hash_matches_script_and_strips_xfo() -> Result<(), DiaryOriginError> {
        let p = policy()?;
        let html_res = p.build_handover_html();
        let expected_hash = B64_STANDARD.encode(Sha256::digest(DIARY_HANDOVER_SCRIPT.as_bytes()));

        assert_eq!(html_res.script_sha256_b64, expected_hash);
        assert!(html_res
            .body
            .contains(&format!("<script>{DIARY_HANDOVER_SCRIPT}</script>")));
        let csps: Vec<&str> = html_res
            .headers
            .get_all(header::CONTENT_SECURITY_POLICY)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        assert_eq!(csps.len(), 1);
        assert_eq!(
            html_res.csp,
            format!(
                "default-src 'none'; script-src 'sha256-{expected_hash}'; \
connect-src 'self'; base-uri 'none'; form-action 'none'; \
frame-ancestors {PUB}"
            )
        );
        assert!(!html_res.csp.contains("'unsafe-inline'"));
        assert!(html_res.headers.get(header::X_FRAME_OPTIONS).is_none());
        assert_eq!(
            html_res
                .headers
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        assert_eq!(
            html_res
                .headers
                .get(header::REFERRER_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some("no-referrer")
        );
        Ok(())
    }

    #[test]
    fn handover_exchange_validates_origin_fetch_metadata_header_and_single_use(
    ) -> Result<(), DiaryOriginError> {
        let p = policy()?;
        let store = DiaryVaultHandoverStore::new();
        let sess = sha256_bytes(b"parent-session-3");
        let now = 3_000_000u64;

        let Ok(minted) = store.mint_handover_ticket(
            &mint_req("u1", sess, 7, Some(now - 10_000), "/diary/today"),
            now,
        ) else {
            return Err(DiaryOriginError::new("test_error", "mint failed"));
        };
        assert_eq!(
            minted.handover_url(&p),
            format!("{DIARY}{DIARY_HANDOVER_PATH}#{}", minted.ticket())
        );

        // Failed origin / Sec-Fetch-Site / custom header checks MUST fail closed WITHOUT consuming ticket.
        for bad_hdrs in [
            exchange_headers(PUB, "same-site", Some("1")),
            exchange_headers(PUB, "same-origin", Some("1")),
            exchange_headers("null", "same-site", Some("1")),
            exchange_headers(DIARY, "cross-site", Some("1")),
            exchange_headers(DIARY, "none", Some("1")),
            exchange_headers(DIARY, "same-site", None),
            exchange_headers(DIARY, "same-site", Some("0")),
        ] {
            let res = store.exchange_handover_ticket(&p, minted.ticket(), &bad_hdrs, now + 100);
            assert!(res.is_err(), "expected exchange reject");
            assert_eq!(store.counts(), (1, 0), "ticket must not be consumed on header reject");
        }

        // Valid iframe fetch sends Origin: diary_origin + Sec-Fetch-Site: same-site + X-Noevia-Diary-Handover: 1.
        let ok_same_site = exchange_headers(DIARY, "same-site", Some("1"));
        let Ok(exchanged) =
            store.exchange_handover_ticket(&p, minted.ticket(), &ok_same_site, now + 200)
        else {
            return Err(DiaryOriginError::new("test_error", "same-site exchange failed"));
        };
        assert_eq!(store.counts(), (0, 1));
        assert_eq!(exchanged.redirect_to(), "/diary/today");
        assert_eq!(exchanged.user_id(), "u1");
        assert_eq!(exchanged.session_id_hash(), &sess);
        assert_eq!(exchanged.credential_epoch(), 7);
        assert!(!format!("{exchanged:?}").contains(exchanged.vault_token()));

        // Set-Cookie is host-only __Host-noevia_diary_vault with HttpOnly; Secure; SameSite=Lax; Path=/ and zero Domain=.
        assert!(exchanged
            .set_cookie()
            .starts_with(&format!("{DIARY_VAULT_COOKIE}=")));
        assert!(exchanged.set_cookie().contains("HttpOnly"));
        assert!(exchanged.set_cookie().contains("Secure"));
        assert!(exchanged.set_cookie().contains("SameSite=Lax"));
        assert!(exchanged.set_cookie().contains("Path=/"));
        assert!(!exchanged.set_cookie().to_ascii_lowercase().contains("domain="));
        assert!(p.validate_diary_set_cookie(exchanged.set_cookie(), true).is_ok());

        // Single-use replay immediately fails closed.
        let replay = store.exchange_handover_ticket(&p, minted.ticket(), &ok_same_site, now + 300);
        assert_eq!(
            replay.err().map(|e| e.kind),
            Some(HandoverErrorKind::Unauthorized)
        );

        // same-origin also succeeds for a fresh ticket.
        let Ok(minted2) = store.mint_handover_ticket(
            &mint_req("u1", sess, 7, Some(now), "/diary"),
            now + 400,
        ) else {
            return Err(DiaryOriginError::new("test_error", "mint2 failed"));
        };
        let ok_same_origin = exchange_headers(DIARY, "same-origin", Some("1"));
        let ex2 =
            store.exchange_handover_ticket(&p, minted2.ticket(), &ok_same_origin, now + 500);
        assert!(ex2.is_ok());
        assert_eq!(store.counts(), (0, 2));

        // Verify active vault token checks epoch and expiry cleanly.
        assert!(store
            .verify_vault_token(exchanged.vault_token(), 7, now + 1000)
            .is_ok());
        assert_eq!(
            store
                .verify_vault_token(exchanged.vault_token(), 8, now + 1000)
                .err()
                .map(|e| e.kind),
            Some(HandoverErrorKind::Unauthorized)
        );
        // Mismatched epoch also evicted that stale vault session immediately.
        assert_eq!(store.counts(), (0, 1));
        Ok(())
    }

    #[test]
    fn handover_expiry_and_instant_revocation_purge_tickets_and_vaults(
    ) -> Result<(), DiaryOriginError> {
        let p = policy()?;
        let store = DiaryVaultHandoverStore::new();
        let s1 = sha256_bytes(b"sess-1");
        let s2 = sha256_bytes(b"sess-2");
        let now = 5_000_000u64;
        let ok_hdrs = exchange_headers(DIARY, "same-site", Some("1"));

        // 1. TTL expiry at exact boundary (15_000 ms).
        let Ok(t_exp) = store.mint_handover_ticket(
            &mint_req("u1", s1, 1, Some(now), "/diary"),
            now,
        ) else {
            return Err(DiaryOriginError::new("test_error", "mint failed"));
        };
        let expired = store.exchange_handover_ticket(
            &p,
            t_exp.ticket(),
            &ok_hdrs,
            now + HANDOVER_TICKET_TTL_MS,
        );
        assert_eq!(
            expired.err().map(|e| e.kind),
            Some(HandoverErrorKind::Unauthorized)
        );
        assert_eq!(store.counts(), (0, 0));

        // 2. Parent logout revokes only that session's pending ticket and active vault.
        let Ok(t1_active) = store.mint_handover_ticket(
            &mint_req("u1", s1, 1, Some(now), "/diary"),
            now,
        ) else {
            return Err(DiaryOriginError::new("test_error", "mint failed"));
        };
        let Ok(v1) = store.exchange_handover_ticket(&p, t1_active.ticket(), &ok_hdrs, now + 1)
        else {
            return Err(DiaryOriginError::new("test_error", "exchange failed"));
        };
        let Ok(t1_pending) = store.mint_handover_ticket(
            &mint_req("u1", s1, 1, Some(now), "/diary"),
            now + 2,
        ) else {
            return Err(DiaryOriginError::new("test_error", "mint failed"));
        };
        let Ok(t2_active) = store.mint_handover_ticket(
            &mint_req("u1", s2, 1, Some(now), "/diary"),
            now + 3,
        ) else {
            return Err(DiaryOriginError::new("test_error", "mint failed"));
        };
        let Ok(v2) = store.exchange_handover_ticket(&p, t2_active.ticket(), &ok_hdrs, now + 4)
        else {
            return Err(DiaryOriginError::new("test_error", "exchange failed"));
        };
        assert_eq!(store.revoke_session(&s1), (1, 1));
        assert!(store
            .verify_vault_token(v1.vault_token(), 1, now + 5)
            .is_err());
        assert!(store
            .exchange_handover_ticket(&p, t1_pending.ticket(), &ok_hdrs, now + 5)
            .is_err());
        assert!(store
            .verify_vault_token(v2.vault_token(), 1, now + 5)
            .is_ok());

        // 3. Diary lock purges remaining tickets and vaults for user immediately.
        let Ok(t2_pending) = store.mint_handover_ticket(
            &mint_req("u1", s2, 1, Some(now), "/diary"),
            now + 6,
        ) else {
            return Err(DiaryOriginError::new("test_error", "mint failed"));
        };
        assert_eq!(store.lock_diary_for_user("u1"), (1, 1));
        assert!(store
            .verify_vault_token(v2.vault_token(), 1, now + 7)
            .is_err());
        assert!(store
            .exchange_handover_ticket(&p, t2_pending.ticket(), &ok_hdrs, now + 7)
            .is_err());
        assert_eq!(store.counts(), (0, 0));

        // 4. credential_epoch bump purges stale-epoch tickets and vaults for user only.
        let Ok(tu_old) = store.mint_handover_ticket(
            &mint_req("u1", s2, 2, Some(now), "/diary"),
            now + 8,
        ) else {
            return Err(DiaryOriginError::new("test_error", "mint failed"));
        };
        let Ok(vu_old) = store.exchange_handover_ticket(&p, tu_old.ticket(), &ok_hdrs, now + 9)
        else {
            return Err(DiaryOriginError::new("test_error", "exchange failed"));
        };
        let Ok(tu_old_pending) = store.mint_handover_ticket(
            &mint_req("u1", s2, 2, Some(now), "/diary"),
            now + 10,
        ) else {
            return Err(DiaryOriginError::new("test_error", "mint failed"));
        };
        let Ok(other_u) = store.mint_handover_ticket(
            &mint_req("u2", sha256_bytes(b"u2-s"), 1, Some(now), "/diary"),
            now + 11,
        ) else {
            return Err(DiaryOriginError::new("test_error", "mint failed"));
        };
        let Ok(v_other) = store.exchange_handover_ticket(&p, other_u.ticket(), &ok_hdrs, now + 12)
        else {
            return Err(DiaryOriginError::new("test_error", "exchange failed"));
        };
        assert_eq!(store.bump_credential_epoch("u1", 3), (1, 1));
        assert!(store
            .verify_vault_token(vu_old.vault_token(), 2, now + 13)
            .is_err());
        assert!(store
            .exchange_handover_ticket(&p, tu_old_pending.ticket(), &ok_hdrs, now + 13)
            .is_err());
        assert!(store
            .verify_vault_token(v_other.vault_token(), 1, now + 13)
            .is_ok());
        Ok(())
    }

    #[test]
    fn handover_store_enforces_bounded_ticket_capacity() {
        let store = DiaryVaultHandoverStore::new();
        let sess = sha256_bytes(b"cap-sess");
        let now = 9_000_000u64;
        // RS-1: per-user cap (MAX_TICKETS_PER_USER) rejects only that user without affecting others.
        let users_needed = MAX_TICKETS / MAX_TICKETS_PER_USER;
        for u_idx in 0..users_needed {
            let uid = format!("u{u_idx}");
            for _ in 0..MAX_TICKETS_PER_USER {
                assert!(store
                    .mint_handover_ticket(&mint_req(&uid, sess, 1, Some(now), "/diary"), now)
                    .is_ok());
            }
            let per_user_overflow = store.mint_handover_ticket(
                &mint_req(&uid, sess, 1, Some(now), "/diary"),
                now,
            );
            assert_eq!(
                per_user_overflow.err().map(|e| e.kind),
                Some(HandoverErrorKind::CapacityExceeded)
            );
        }
        // Global MAX_TICKETS is now full; a brand-new user hits global capacity.
        let overflow = store.mint_handover_ticket(
            &mint_req("u-overflow", sess, 1, Some(now), "/diary"),
            now,
        );
        assert_eq!(
            overflow.err().map(|e| e.kind),
            Some(HandoverErrorKind::CapacityExceeded)
        );
        assert_eq!(store.counts(), (MAX_TICKETS, 0));

        // Expired tickets prune cleanly to restore capacity.
        let after_ttl = store.mint_handover_ticket(
            &mint_req(
                "u0",
                sess,
                1,
                Some(now + HANDOVER_TICKET_TTL_MS),
                "/diary",
            ),
            now + HANDOVER_TICKET_TTL_MS,
        );
        assert!(after_ttl.is_ok());
        assert_eq!(store.counts(), (1, 0));
    }

    #[test]
    fn rs1_per_user_vault_cap_and_mint_rate_limit_do_not_evict_other_user(
    ) -> Result<(), DiaryOriginError> {
        let p = policy()?;
        let store = DiaryVaultHandoverStore::new();
        let ok_hdrs = exchange_headers(DIARY, "same-origin", Some("1"));
        let s1 = sha256_bytes(b"rs1-s1");
        let s2 = sha256_bytes(b"rs1-s2");
        let now = 10_000_000u64;

        // 1. User u1 opens MAX_VAULT_SESSIONS_PER_USER active vaults.
        let mut u1_vaults = Vec::with_capacity(MAX_VAULT_SESSIONS_PER_USER);
        for _ in 0..MAX_VAULT_SESSIONS_PER_USER {
            let Ok(t) = store.mint_handover_ticket(
                &mint_req("u1", s1, 1, Some(now), "/diary"),
                now,
            ) else {
                return Err(DiaryOriginError::new("test_error", "u1 mint failed"));
            };
            let Ok(v) = store.exchange_handover_ticket(&p, t.ticket(), &ok_hdrs, now) else {
                return Err(DiaryOriginError::new("test_error", "u1 exchange failed"));
            };
            u1_vaults.push(v);
        }
        assert_eq!(store.counts(), (0, MAX_VAULT_SESSIONS_PER_USER));

        // Mint #9 succeeds (pending = 0, mints = 9 <= 16), but exchange #9 fails closed with
        // CapacityExceeded WITHOUT burning the ticket.
        let Ok(t9) = store.mint_handover_ticket(
            &mint_req("u1", s1, 1, Some(now), "/diary"),
            now,
        ) else {
            return Err(DiaryOriginError::new("test_error", "u1 mint #9 failed"));
        };
        let ex9 = store.exchange_handover_ticket(&p, t9.ticket(), &ok_hdrs, now);
        assert_eq!(
            ex9.err().map(|e| e.kind),
            Some(HandoverErrorKind::CapacityExceeded)
        );
        assert_eq!(store.counts(), (1, MAX_VAULT_SESSIONS_PER_USER));

        // Another user u2 is completely unaffected by u1 hitting the per-user vault cap.
        let Ok(u2_t) = store.mint_handover_ticket(
            &mint_req("u2", s2, 1, Some(now), "/diary"),
            now,
        ) else {
            return Err(DiaryOriginError::new("test_error", "u2 mint failed"));
        };
        let Ok(u2_v) = store.exchange_handover_ticket(&p, u2_t.ticket(), &ok_hdrs, now) else {
            return Err(DiaryOriginError::new("test_error", "u2 exchange failed"));
        };
        assert!(store.verify_vault_token(u2_v.vault_token(), 1, now).is_ok());

        // Locking u1 frees u1's pending ticket and vault slots so t9 is gone, but does NOT reset
        // u1's mint rate-limit history (9 mints already spent in this window).
        assert_eq!(store.lock_diary_for_user("u1"), (1, MAX_VAULT_SESSIONS_PER_USER));
        assert!(store.verify_vault_token(u2_v.vault_token(), 1, now).is_ok());
        // The previously unburned ticket t9 is gone after lock.
        assert_eq!(
            store.exchange_handover_ticket(&p, t9.ticket(), &ok_hdrs, now).err().map(|e| e.kind),
            Some(HandoverErrorKind::Unauthorized)
        );

        // Burn remaining rate-limit budget (16 total mints in window; 9 used -> 7 remaining).
        let remaining = MAX_HANDOVER_MINTS_PER_USER_PER_WINDOW - (MAX_VAULT_SESSIONS_PER_USER + 1);
        for _ in 0..remaining {
            assert!(store
                .mint_handover_ticket(&mint_req("u1", s1, 1, Some(now), "/diary"), now)
                .is_ok());
        }
        // Mint #17 within the window hits CapacityExceeded.
        let rate_err = store.mint_handover_ticket(
            &mint_req("u1", s1, 1, Some(now), "/diary"),
            now,
        );
        assert_eq!(
            rate_err.err().map(|e| e.kind),
            Some(HandoverErrorKind::CapacityExceeded)
        );
        // u2 can still mint cleanly while u1 is rate-limited.
        assert!(store
            .mint_handover_ticket(&mint_req("u2", s2, 1, Some(now), "/diary"), now)
            .is_ok());

        // Once the rate window expires, u1 can mint again.
        let later = now + HANDOVER_MINT_RATE_WINDOW_MS;
        assert!(store
            .mint_handover_ticket(&mint_req("u1", s1, 1, Some(later), "/diary"), later)
            .is_ok());
        Ok(())
    }

    #[test]
    fn rs3_check_host_collisions_rejects_fork_door_and_t3_frame_hosts(
    ) -> Result<(), DiaryOriginError> {
        let p = policy()?;
        assert!(p.check_host_collisions(None, None).is_ok());
        assert!(p
            .check_host_collisions(Some("door.example.test"), Some("frame.example.test"))
            .is_ok());

        for bad_door in [
            "diary.example.test",
            "DIARY.EXAMPLE.TEST",
            "diary.example.test:8443",
            "diary.example.test.",
            "noevia.example.test",
            "noevia.example.test:443",
        ] {
            let err = p.check_host_collisions(Some(bad_door), None);
            assert_eq!(
                err.err().map(|e| e.code),
                Some("diary_origin_host_collision"),
                "expected collision reject for fork_door={bad_door}"
            );
        }

        for bad_frame in [
            "diary.example.test",
            "diary.example.test:8444",
            "NOEVIA.EXAMPLE.TEST",
            "noevia.example.test:443",
        ] {
            let err = p.check_host_collisions(None, Some(bad_frame));
            assert_eq!(
                err.err().map(|e| e.code),
                Some("diary_origin_host_collision"),
                "expected collision reject for t3_frame={bad_frame}"
            );
        }
        Ok(())
    }

    #[test]
    fn rs5_public_diary_not_found_emits_strict_csp() {
        let res = public_diary_not_found();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            res.headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some("default-src 'none'; frame-ancestors 'none'")
        );
        assert_eq!(
            res.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some(CACHE_CONTROL_NO_STORE)
        );
    }

    fn setup_wired_app(
        diary_origin_env: Option<&str>,
        reauth_at_ms: Option<i64>,
    ) -> Result<(tempfile::TempDir, Arc<crate::App>, String, String), DiaryOriginError> {
        let Ok(dir) = tempfile::tempdir() else {
            return Err(DiaryOriginError::new("test_error", "tempdir failed"));
        };
        let Ok(db) = server_store::rusqlite::Connection::open(server_store::db_path(dir.path()))
        else {
            return Err(DiaryOriginError::new("test_error", "db open failed"));
        };
        if db
            .execute_batch(include_str!(
                "../../../crates/server-store/tests/fixtures/node-schema.sql"
            ))
            .is_err()
        {
            return Err(DiaryOriginError::new("test_error", "schema failed"));
        }
        let _ = db.execute("ALTER TABLE sessions ADD COLUMN reauth_at INTEGER", []);
        let now = crate::identity::now_ms();
        let sess_raw = "wired-sess-token";
        let csrf_raw = "wired-csrf-token";
        if db
            .execute(
                "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at,credential_epoch)
                 VALUES('u1','qa','qa','QA','admin','unused','wa',?1,?1,2)",
                [now],
            )
            .is_err()
        {
            return Err(DiaryOriginError::new("test_error", "insert user failed"));
        }
        if db
            .execute(
                "INSERT INTO user_features(user_id,diary_enabled,onboarded,updated_at)
                 VALUES('u1',1,1,?1)",
                [now],
            )
            .is_err()
        {
            return Err(DiaryOriginError::new(
                "test_error",
                "insert user_features failed",
            ));
        }
        if db
            .execute(
                "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip,reauth_at)
                 VALUES(?1,'u1',?2,?3,?3,?4,'qa','127.0.0.1',?5)",
                (
                    server_auth::js::digest(sess_raw),
                    server_auth::js::digest(csrf_raw),
                    now,
                    now + 3_600_000,
                    reauth_at_ms,
                ),
            )
            .is_err()
        {
            return Err(DiaryOriginError::new("test_error", "insert session failed"));
        }
        let _ = db.execute(
            "INSERT INTO settings(key,value) VALUES('public_origin',?1)",
            [PUB],
        );
        let data_dir = dir.path().to_string_lossy().into_owned();
        let cfg = crate::config::Config::from_lookup(|k| match k {
            "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
            "UI_DATA_DIR" => Some(data_dir.clone()),
            "NOEVIA_START_ID" => Some("11111111111111111111111111111111".into()),
            "PUBLIC_ORIGIN" => Some(PUB.into()),
            "NOEVIA_DIARY_ORIGIN" => diary_origin_env.map(str::to_owned),
            _ => None,
        })
        .map_err(|msg| DiaryOriginError::new("config_error", msg))?;
        let app = crate::App::new(cfg);
        Ok((dir, app, sess_raw.to_owned(), csrf_raw.to_owned()))
    }

    fn test_conn() -> Result<crate::serve::Conn, DiaryOriginError> {
        let Ok(peer) = "127.0.0.1:41000".parse() else {
            return Err(DiaryOriginError::new("test_error", "bad peer"));
        };
        let Ok(local) = "127.0.0.1:8021".parse() else {
            return Err(DiaryOriginError::new("test_error", "bad local"));
        };
        Ok(crate::serve::Conn {
            peer,
            local: Some(local),
        })
    }

    #[test]
    fn config_from_lookup_off_by_default_and_fails_closed_on_bad_value() {
        let none_lookup = |k: &str| match k {
            "PUBLIC_ORIGIN" => Some(PUB.to_owned()),
            _ => None,
        };
        assert_eq!(DiaryOriginPolicy::from_lookup(&none_lookup), Ok(None));

        let empty_lookup = |k: &str| match k {
            "PUBLIC_ORIGIN" => Some(PUB.to_owned()),
            "NOEVIA_DIARY_ORIGIN" => Some(String::new()),
            _ => None,
        };
        assert_eq!(DiaryOriginPolicy::from_lookup(&empty_lookup), Ok(None));

        let bad_lookup = |k: &str| match k {
            "PUBLIC_ORIGIN" => Some(PUB.to_owned()),
            "NOEVIA_DIARY_ORIGIN" => Some(PUB.to_owned()),
            _ => None,
        };
        assert!(DiaryOriginPolicy::from_lookup(&bad_lookup).is_err());
    }

    #[tokio::test]
    async fn wiring_default_off_leaves_routes_untouched() -> Result<(), DiaryOriginError> {
        let (_d, app, sess, csrf) = setup_wired_app(None, Some(crate::identity::now_ms()))?;
        assert!(app.config.diary_origin.is_none());

        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/diary/handover")
            .header(header::HOST, "noevia.example.test")
            .header(header::ORIGIN, PUB)
            .header("sec-fetch-site", "same-origin")
            .header("x-csrf-token", csrf)
            .header(
                header::COOKIE,
                format!("__Host-noevia_session={sess}; __Host-noevia_csrf=c"),
            )
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        assert_eq!(classify_for_app(&app, &req), None);

        let diary_req = Request::builder()
            .method(Method::GET)
            .uri("/api/diary/today")
            .header(header::HOST, "noevia.example.test")
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        assert_eq!(classify_for_app(&app, &diary_req), None);
        Ok(())
    }

    async fn call_app(
        app: &Arc<crate::App>,
        conn: crate::serve::Conn,
        req: Request<Body>,
    ) -> Response<Body> {
        Box::pin(crate::handle_request(
            axum::extract::State(Arc::clone(app)),
            axum::extract::ConnectInfo(conn),
            req,
        ))
        .await
    }

    #[tokio::test]
    async fn wiring_enabled_end_to_end_handover_replay_and_instant_revocation(
    ) -> Result<(), DiaryOriginError> {
        let now = crate::identity::now_ms();
        let conn = test_conn()?;

        // 1. Stale/missing reauth_at -> 403 step_up_required.
        let (_ds, stale_app, s_stale, c_stale) =
            setup_wired_app(Some(DIARY), Some(now - i64::try_from(STEP_UP_MAX_AGE_MS).unwrap_or(0) - 5_000))?;
        let stale_req = Request::builder()
            .method(Method::POST)
            .uri("/api/diary/handover")
            .header(header::HOST, "noevia.example.test")
            .header(header::ORIGIN, PUB)
            .header("sec-fetch-site", "same-origin")
            .header("x-csrf-token", &c_stale)
            .header(
                header::COOKIE,
                format!("__Host-noevia_session={s_stale}; __Host-noevia_csrf={c_stale}"),
            )
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        let stale_res = call_app(&stale_app, conn, stale_req).await;
        assert_eq!(stale_res.status(), StatusCode::FORBIDDEN);
        let stale_bytes = axum::body::to_bytes(stale_res.into_body(), 4096)
            .await
            .map_err(|_| DiaryOriginError::new("test_error", "body read failed"))?;
        assert!(String::from_utf8_lossy(&stale_bytes).contains("step_up_required"));

        // 2. Fresh step-up enabled app.
        let (_d, app, sess, csrf) = setup_wired_app(Some(DIARY), Some(now))?;

        // public_origin /api/diary/today -> 404 no-store.
        let pub_diary = Request::builder()
            .method(Method::GET)
            .uri("/api/diary/today")
            .header(header::HOST, "noevia.example.test")
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        let pub_diary_res = call_app(&app, conn, pub_diary).await;
        assert_eq!(pub_diary_res.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            pub_diary_res
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );

        // diary_origin /t3/ -> 404 no-store with XFO DENY + frame-ancestors 'none'.
        let diary_t3 = Request::builder()
            .method(Method::GET)
            .uri("/t3/")
            .header(header::HOST, "diary.example.test")
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        let diary_t3_res = call_app(&app, conn, diary_t3).await;
        assert_eq!(diary_t3_res.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            diary_t3_res
                .headers()
                .get(header::X_FRAME_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("DENY")
        );

        // Mint ticket on public_origin -> 200 with fragment URL.
        let mint_req = Request::builder()
            .method(Method::POST)
            .uri("/api/diary/handover")
            .header(header::HOST, "noevia.example.test")
            .header(header::ORIGIN, PUB)
            .header("sec-fetch-site", "same-origin")
            .header("x-csrf-token", &csrf)
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::COOKIE,
                format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}"),
            )
            .body(Body::from(r#"{"targetPath":"/diary/today"}"#))
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        let mint_res = call_app(&app, conn, mint_req).await;
        assert_eq!(mint_res.status(), StatusCode::OK);
        let mint_bytes = axum::body::to_bytes(mint_res.into_body(), 4096)
            .await
            .map_err(|_| DiaryOriginError::new("test_error", "body read failed"))?;
        let mint_json: serde_json::Value = serde_json::from_slice(&mint_bytes)
            .map_err(|_| DiaryOriginError::new("test_error", "json parse failed"))?;
        let Some(handover_url) = mint_json.get("handoverUrl").and_then(serde_json::Value::as_str)
        else {
            return Err(DiaryOriginError::new("test_error", "missing handoverUrl"));
        };
        let prefix = format!("{DIARY}{DIARY_HANDOVER_PATH}#");
        let Some(ticket) = handover_url.strip_prefix(&prefix) else {
            return Err(DiaryOriginError::new("test_error", "bad handoverUrl prefix"));
        };

        // GET diary_origin/diary/_handover -> 200 hashed-CSP, zero X-Frame-Options.
        let get_handover = Request::builder()
            .method(Method::GET)
            .uri(DIARY_HANDOVER_PATH)
            .header(header::HOST, "diary.example.test")
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        let get_res = call_app(&app, conn, get_handover).await;
        assert_eq!(get_res.status(), StatusCode::OK);
        assert!(get_res.headers().get(header::X_FRAME_OPTIONS).is_none());
        let csp = get_res
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok());
        assert!(csp.is_some_and(|s| s.contains(&format!("frame-ancestors {PUB}"))));

        // POST diary_origin/diary/_handover -> 200 + __Host-noevia_diary_vault Set-Cookie.
        let body = serde_json::json!({ "ticket": ticket }).to_string();
        let ex_req = Request::builder()
            .method(Method::POST)
            .uri(DIARY_HANDOVER_PATH)
            .header(header::HOST, "diary.example.test")
            .header(header::ORIGIN, DIARY)
            .header("sec-fetch-site", "same-site")
            .header(DIARY_HANDOVER_HEADER, "1")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.clone()))
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        let ex_res = call_app(&app, conn, ex_req).await;
        assert_eq!(ex_res.status(), StatusCode::OK);
        let cookie_hdr = ex_res
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let Some(cookie_str) = cookie_hdr else {
            return Err(DiaryOriginError::new("test_error", "missing Set-Cookie"));
        };
        assert!(cookie_str.starts_with(&format!("{DIARY_VAULT_COOKIE}=")));
        assert!(cookie_str.contains("HttpOnly"));
        assert!(cookie_str.contains("Secure"));
        assert!(cookie_str.contains("SameSite=Lax"));
        assert!(!cookie_str.to_ascii_lowercase().contains("domain="));
        let vault_tok = cookie_str
            .split(';')
            .next()
            .and_then(|nv| nv.split_once('=').map(|(_, v)| v.to_owned()))
            .unwrap_or_default();

        // Replay -> 401 unauthorized.
        let replay_req = Request::builder()
            .method(Method::POST)
            .uri(DIARY_HANDOVER_PATH)
            .header(header::HOST, "diary.example.test")
            .header(header::ORIGIN, DIARY)
            .header("sec-fetch-site", "same-site")
            .header(DIARY_HANDOVER_HEADER, "1")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        let replay_res = call_app(&app, conn, replay_req).await;
        assert_eq!(replay_res.status(), StatusCode::UNAUTHORIZED);

        // Logout -> instant cut of active vault session.
        let logout_req = Request::builder()
            .method(Method::POST)
            .uri("/api/auth/logout")
            .header(header::HOST, "noevia.example.test")
            .header(header::ORIGIN, PUB)
            .header("sec-fetch-site", "same-origin")
            .header("x-csrf-token", &csrf)
            .header(
                header::COOKIE,
                format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}"),
            )
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        let logout_res = call_app(&app, conn, logout_req).await;
        assert_eq!(logout_res.status(), StatusCode::OK);
        let now_u64 = u64::try_from(crate::identity::now_ms()).unwrap_or(0);
        assert!(app
            .diary_vault_handover
            .verify_vault_token(&vault_tok, 2, now_u64)
            .is_err());

        // Lock Diary hook -> instant cut of active vault session.
        let Ok(t_lock) = app.diary_vault_handover.mint_handover_ticket(
            &HandoverMintRequest {
                user_id: "u1".to_owned(),
                session_id_hash: sha256_bytes(b"s-lock"),
                credential_epoch: 2,
                reauth_at_ms: Some(now_u64),
                target_path: "/diary".to_owned(),
            },
            now_u64,
        ) else {
            return Err(DiaryOriginError::new("test_error", "mint lock ticket failed"));
        };
        let Ok(v_lock) = app.diary_vault_handover.exchange_handover_ticket(
            &policy()?,
            t_lock.ticket(),
            &exchange_headers(DIARY, "same-site", Some("1")),
            now_u64,
        ) else {
            return Err(DiaryOriginError::new("test_error", "exchange lock ticket failed"));
        };
        assert_eq!(app.diary_vault_handover.lock_diary_for_user("u1"), (0, 1));
        assert!(app
            .diary_vault_handover
            .verify_vault_token(v_lock.vault_token(), 2, now_u64)
            .is_err());

        // Blocking-fix regressions:
        // (a) Missing / duplicate / malformed / trailing-dot Host headers fail closed (400).
        for bad_host in [None, Some("noevia.example.test."), Some("bad host")] {
            let mut b = Request::builder().method(Method::GET).uri("/api/diary/today");
            if let Some(h) = bad_host {
                b = b.header(header::HOST, h);
            }
            let r = b
                .body(Body::empty())
                .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
            assert_eq!(classify_for_app(&app, &r), Some(AppRoute::InvalidHost));
        }
        let dup_host_req = Request::builder()
            .method(Method::GET)
            .uri("/api/diary/today")
            .header(header::HOST, "noevia.example.test")
            .header(header::HOST, "diary.example.test")
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        assert_eq!(
            classify_for_app(&app, &dup_host_req),
            Some(AppRoute::InvalidHost)
        );

        // (b) Alternate valid host cannot bypass PublicDiaryRefused.
        let alt_host_req = Request::builder()
            .method(Method::GET)
            .uri("/api/diary/today")
            .header(header::HOST, "127.0.0.1:8021")
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        assert_eq!(
            classify_for_app(&app, &alt_host_req),
            Some(AppRoute::PublicDiaryRefused)
        );

        // (c) DiaryApi requires valid __Host-noevia_diary_vault (401 without or after revoke).
        let unauth_api = Request::builder()
            .method(Method::GET)
            .uri("/api/diary/today")
            .header(header::HOST, "diary.example.test")
            .header("sec-fetch-site", "same-origin")
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        let unauth_res = call_app(&app, conn, unauth_api).await;
        assert_eq!(unauth_res.status(), StatusCode::UNAUTHORIZED);

        // (d) Unknown /api/diary/* subpath returns 404 (never proxied to Node).
        let unknown_api = Request::builder()
            .method(Method::GET)
            .uri("/api/diary/nonexistent-subpath")
            .header(header::HOST, "diary.example.test")
            .header("sec-fetch-site", "same-origin")
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        let unknown_res = call_app(&app, conn, unknown_api).await;
        assert_eq!(unknown_res.status(), StatusCode::NOT_FOUND);

        // (e) Trailing-slash /diary/_handover/ returns 404.
        let slash_handover = Request::builder()
            .method(Method::GET)
            .uri("/diary/_handover/")
            .header(header::HOST, "diary.example.test")
            .header("sec-fetch-site", "same-origin")
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        let slash_res = call_app(&app, conn, slash_handover).await;
        assert_eq!(slash_res.status(), StatusCode::NOT_FOUND);

        // (f) POST /diary/_handover checks Origin/headers BEFORE parsing malformed JSON (403).
        let bad_origin_json = Request::builder()
            .method(Method::POST)
            .uri(DIARY_HANDOVER_PATH)
            .header(header::HOST, "diary.example.test")
            .header(header::ORIGIN, PUB)
            .header("sec-fetch-site", "same-site")
            .header(DIARY_HANDOVER_HEADER, "1")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{not-json"))
            .map_err(|_| DiaryOriginError::new("test_error", "req build failed"))?;
        let bad_origin_res = call_app(&app, conn, bad_origin_json).await;
        assert_eq!(bad_origin_res.status(), StatusCode::FORBIDDEN);
        Ok(())
    }

    async fn mint_and_exchange_vault(
        app: &Arc<crate::App>,
        conn: crate::serve::Conn,
        sess: &str,
        csrf: &str,
    ) -> Result<(String, String), DiaryOriginError> {
        let mint_req = Request::builder()
            .method(Method::POST)
            .uri("/api/diary/handover")
            .header(header::HOST, "noevia.example.test")
            .header(header::ORIGIN, PUB)
            .header("sec-fetch-site", "same-origin")
            .header("x-csrf-token", csrf)
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::COOKIE,
                format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}"),
            )
            .body(Body::from(r#"{"targetPath":"/diary"}"#))
            .map_err(|_| DiaryOriginError::new("test_error", "mint req build failed"))?;
        let mint_res = call_app(app, conn, mint_req).await;
        assert_eq!(mint_res.status(), StatusCode::OK);
        let mint_bytes = axum::body::to_bytes(mint_res.into_body(), 4096)
            .await
            .map_err(|_| DiaryOriginError::new("test_error", "mint body failed"))?;
        let mint_json: serde_json::Value = serde_json::from_slice(&mint_bytes)
            .map_err(|_| DiaryOriginError::new("test_error", "mint json failed"))?;
        let Some(url) = mint_json.get("handoverUrl").and_then(serde_json::Value::as_str) else {
            return Err(DiaryOriginError::new("test_error", "missing handoverUrl"));
        };
        let prefix = format!("{DIARY}{DIARY_HANDOVER_PATH}#");
        let Some(ticket) = url.strip_prefix(&prefix) else {
            return Err(DiaryOriginError::new("test_error", "bad handoverUrl"));
        };
        let ex_req = Request::builder()
            .method(Method::POST)
            .uri(DIARY_HANDOVER_PATH)
            .header(header::HOST, "diary.example.test")
            .header(header::ORIGIN, DIARY)
            .header("sec-fetch-site", "same-site")
            .header(DIARY_HANDOVER_HEADER, "1")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::json!({ "ticket": ticket }).to_string()))
            .map_err(|_| DiaryOriginError::new("test_error", "ex req build failed"))?;
        let ex_res = call_app(app, conn, ex_req).await;
        assert_eq!(ex_res.status(), StatusCode::OK);
        let mut vault_tok = String::new();
        let mut diary_csrf = String::new();
        for hv in ex_res.headers().get_all(header::SET_COOKIE) {
            let Ok(s) = hv.to_str() else {
                continue;
            };
            assert!(!s.to_ascii_lowercase().contains("domain="), "no Domain= allowed: {s}");
            if let Some(pair) = s.split(';').next() {
                if let Some((n, v)) = pair.split_once('=') {
                    if n.trim() == DIARY_VAULT_COOKIE {
                        assert!(s.contains("HttpOnly"));
                        vault_tok = v.trim().to_owned();
                    } else if n.trim() == DIARY_CSRF_COOKIE {
                        assert!(!s.contains("HttpOnly"));
                        diary_csrf = v.trim().to_owned();
                    }
                }
            }
        }
        if vault_tok.is_empty() || diary_csrf.is_empty() {
            return Err(DiaryOriginError::new("test_error", "missing vault or csrf cookie"));
        }
        Ok((vault_tok, diary_csrf))
    }

    #[tokio::test]
    async fn stage4_vault_auth_binds_diary_routes_and_reconciles_connector_and_origins(
    ) -> Result<(), DiaryOriginError> {
        let now = crate::identity::now_ms();
        let conn = test_conn()?;
        let (dir, app, sess, csrf) = setup_wired_app(Some(DIARY), Some(now))?;
        let (vault_tok, diary_csrf) = mint_and_exchange_vault(&app, conn, &sess, &csrf).await?;
        let cookie_pair = format!("{DIARY_VAULT_COOKIE}={vault_tok}; {DIARY_CSRF_COOKIE}={diary_csrf}");

        // 1. Vault cookie ALONE (no public __Host-noevia_session!) authenticates GET /api/diary
        //    through diary_routes::bare -> 404 "not found" (NOT 401 unauthorized).
        let bare_req = Request::builder()
            .method(Method::GET)
            .uri("/api/diary")
            .header(header::HOST, "diary.example.test")
            .header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, &cookie_pair)
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "bare req failed"))?;
        let bare_res = call_app(&app, conn, bare_req).await;
        assert_eq!(bare_res.status(), StatusCode::NOT_FOUND);
        let bare_body = axum::body::to_bytes(bare_res.into_body(), 4096)
            .await
            .map_err(|_| DiaryOriginError::new("test_error", "bare body failed"))?;
        assert!(String::from_utf8_lossy(&bare_body).contains("not found"));

        // 2. Anti-confusion: vault cookie paired with conflicting service token (403 from
        //    `service_scope_pre`), non-service Bearer, public session, or legacy session (401 from
        //    `gate_with_vault`).
        for (hdr, val, expected_status) in [
            (header::AUTHORIZATION, "Bearer nvs_fake", StatusCode::FORBIDDEN),
            (header::AUTHORIZATION, "Bearer other-token", StatusCode::UNAUTHORIZED),
            (header::COOKIE, "__Host-noevia_session=other-session", StatusCode::UNAUTHORIZED),
            (header::COOKIE, "cowork_session=legacy-session", StatusCode::UNAUTHORIZED),
        ] {
            let r = Request::builder()
                .method(Method::GET)
                .uri("/api/diary")
                .header(header::HOST, "diary.example.test")
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, &cookie_pair)
                .header(hdr, val)
                .body(Body::empty())
                .map_err(|_| DiaryOriginError::new("test_error", "anti-confusion req failed"))?;
            let res = call_app(&app, conn, r).await;
            assert_eq!(res.status(), expected_status, "val={val}");
        }

        // 3. Mutating request on diary_origin with exact Origin == diary_origin + matching CSRF
        //    authenticates past gate and hits handler (400 missing name, NOT 401/403).
        let mut_ok = Request::builder()
            .method(Method::POST)
            .uri("/api/profile/diary-connectors")
            .header(header::HOST, "diary.example.test")
            .header(header::ORIGIN, DIARY)
            .header("sec-fetch-site", "same-origin")
            .header("x-csrf-token", &diary_csrf)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, &cookie_pair)
            .body(Body::from("{}"))
            .map_err(|_| DiaryOriginError::new("test_error", "mut_ok req failed"))?;
        let mut_ok_res = call_app(&app, conn, mut_ok).await;
        assert_ne!(mut_ok_res.status(), StatusCode::UNAUTHORIZED);
        assert_ne!(mut_ok_res.status(), StatusCode::FORBIDDEN);

        // 4. Spoofed origins (public, next., evil) & bad/missing CSRF on Diary mutations -> 403.
        for spoof in [PUB, "https://next.example.test", "https://evil.example.test"] {
            let r = Request::builder()
                .method(Method::POST)
                .uri("/api/profile/diary-connectors")
                .header(header::HOST, "diary.example.test")
                .header(header::ORIGIN, spoof)
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", &diary_csrf)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::from("{}"))
                .map_err(|_| DiaryOriginError::new("test_error", "spoof req failed"))?;
            assert_eq!(call_app(&app, conn, r).await.status(), StatusCode::FORBIDDEN);
        }
        let bad_csrf = Request::builder()
            .method(Method::POST)
            .uri("/api/profile/diary-connectors")
            .header(header::HOST, "diary.example.test")
            .header(header::ORIGIN, DIARY)
            .header("sec-fetch-site", "same-origin")
            .header("x-csrf-token", "wrong-csrf")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, &cookie_pair)
            .body(Body::from("{}"))
            .map_err(|_| DiaryOriginError::new("test_error", "bad_csrf req failed"))?;
        assert_eq!(call_app(&app, conn, bad_csrf).await.status(), StatusCode::FORBIDDEN);

        let no_csrf_cookie = Request::builder()
            .method(Method::POST)
            .uri("/api/profile/diary-connectors")
            .header(header::HOST, "diary.example.test")
            .header(header::ORIGIN, DIARY)
            .header("sec-fetch-site", "same-origin")
            .header("x-csrf-token", &diary_csrf)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, format!("{DIARY_VAULT_COOKIE}={vault_tok}"))
            .body(Body::from("{}"))
            .map_err(|_| DiaryOriginError::new("test_error", "no_csrf_cookie req failed"))?;
        assert_eq!(
            call_app(&app, conn, no_csrf_cookie).await.status(),
            StatusCode::FORBIDDEN
        );

        // 5. POST /api/diary-connector reconciliation:
        //    non-browser (no Origin, no Sec-Fetch-Site, no vault cookie) reaches connector_endpoint;
        //    browser Origins (diary, public, next.) & Sec-Fetch-Site -> 403; GET -> 405.
        let conn_nonbrowser = Request::builder()
            .method(Method::POST)
            .uri("/api/diary-connector")
            .header(header::HOST, "diary.example.test")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .map_err(|_| DiaryOriginError::new("test_error", "conn req failed"))?;
        let conn_res = call_app(&app, conn, conn_nonbrowser).await;
        assert_ne!(conn_res.status(), StatusCode::FORBIDDEN);
        assert_ne!(conn_res.status(), StatusCode::NOT_FOUND);

        for origin in ["", DIARY, PUB, "https://next.example.test"] {
            let r = Request::builder()
                .method(Method::POST)
                .uri("/api/diary-connector")
                .header(header::HOST, "diary.example.test")
                .header(header::ORIGIN, origin)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .map_err(|_| DiaryOriginError::new("test_error", "conn origin req failed"))?;
            assert_eq!(call_app(&app, conn, r).await.status(), StatusCode::FORBIDDEN);
        }
        // Duplicate Origin: empty first header followed by non-empty second header -> 403.
        for second in [DIARY, PUB] {
            let r = Request::builder()
                .method(Method::POST)
                .uri("/api/diary-connector")
                .header(header::HOST, "diary.example.test")
                .header(header::ORIGIN, "")
                .header(header::ORIGIN, second)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .map_err(|_| DiaryOriginError::new("test_error", "conn dup origin req failed"))?;
            assert_eq!(call_app(&app, conn, r).await.status(), StatusCode::FORBIDDEN);
        }
        let conn_sfs = Request::builder()
            .method(Method::POST)
            .uri("/api/diary-connector")
            .header(header::HOST, "diary.example.test")
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .map_err(|_| DiaryOriginError::new("test_error", "conn sfs req failed"))?;
        assert_eq!(call_app(&app, conn, conn_sfs).await.status(), StatusCode::FORBIDDEN);

        let conn_get = Request::builder()
            .method(Method::GET)
            .uri("/api/diary-connector")
            .header(header::HOST, "diary.example.test")
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "conn get req failed"))?;
        assert_eq!(
            call_app(&app, conn, conn_get).await.status(),
            StatusCode::METHOD_NOT_ALLOWED
        );

        // 6. Zero ADDITIONAL_TRUSTED_ORIGINS widening: diary_origin CANNOT mutate public_origin!
        let cross_logout = Request::builder()
            .method(Method::POST)
            .uri("/api/auth/logout")
            .header(header::HOST, "noevia.example.test")
            .header(header::ORIGIN, DIARY)
            .header("sec-fetch-site", "same-origin")
            .header("x-csrf-token", &csrf)
            .header(
                header::COOKIE,
                format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}"),
            )
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "cross logout failed"))?;
        assert_eq!(
            call_app(&app, conn, cross_logout).await.status(),
            StatusCode::FORBIDDEN
        );

        // 7. Planted-fault test: bumping credential_epoch in SQLite instantly kills DiaryApi (401).
        let db = server_store::rusqlite::Connection::open(server_store::db_path(dir.path()))
            .map_err(|_| DiaryOriginError::new("test_error", "db open failed for epoch bump"))?;
        db.execute("UPDATE users SET credential_epoch=3 WHERE id='u1'", [])
            .map_err(|_| DiaryOriginError::new("test_error", "epoch bump update failed"))?;
        let after_epoch = Request::builder()
            .method(Method::GET)
            .uri("/api/diary")
            .header(header::HOST, "diary.example.test")
            .header("sec-fetch-site", "same-origin")
            .header(header::COOKIE, &cookie_pair)
            .body(Body::empty())
            .map_err(|_| DiaryOriginError::new("test_error", "after epoch req failed"))?;
        assert_eq!(
            call_app(&app, conn, after_epoch).await.status(),
            StatusCode::UNAUTHORIZED
        );
        Ok(())
    }
}
