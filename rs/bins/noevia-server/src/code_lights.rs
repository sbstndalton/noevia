//! Read-only Code-box thread lights proxy (`GET /api/code/threads/lights`).
//!
//! Security and honesty invariants:
//! - Off by default (`NOEVIA_CODE_LIGHTS` unset, empty, or `0` -> `404`).
//! - `GET` only (`405` for non-`GET`); every response sets `Cache-Control: no-store`.
//! - Requires either a signed-in owner admin session or an admin `orchestration:read` service token
//!   (and respects configured account pinning).
//! - Proxies ONLY title-free compact rows `{ source, id, state, since, seq }`, dropping any `title`
//!   or extra fields even if an upstream sends them.
//! - Zero caching of prior `"working"` rows: upstream `502`/`503`/`504`, timeout, unreachable, or
//!   malformed payloads map strictly to `state: "unknown"` with `freshness: "stale"` and `threads: []`.

use crate::{identity, reply, App};
use axum::body::Body;
use axum::http::{header, HeaderValue, Method, Request, Response, StatusCode};
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
use serde_json::json;
use server_auth::service::Scope;
use server_auth::{Credential, Role};
use std::collections::HashSet;
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

pub const ROUTE_PATH: &str = "/api/code/threads/lights";
pub const UPSTREAM_LIGHTS_PATH: &str = "/api/orchestration/thread-lights";
pub const FLAG: &str = "codeLights";

pub const ENABLE_ENV: &str = "NOEVIA_CODE_LIGHTS";
pub const UPSTREAM_ENV: &str = "NOEVIA_CODE_LIGHTS_UPSTREAM";
pub const ACCOUNT_ENV: &str = "NOEVIA_CODE_LIGHTS_ACCOUNT";
pub const TOKEN_ENV: &str = "NOEVIA_CODE_LIGHTS_TOKEN";
pub const TOKEN_FILE_ENV: &str = "NOEVIA_CODE_LIGHTS_TOKEN_FILE";
pub const TIMEOUT_MS_ENV: &str = "NOEVIA_CODE_LIGHTS_TIMEOUT_MS";

pub const MAX_ROWS: usize = 50;
pub const MAX_ID_LEN: usize = 128;
pub const MAX_UPSTREAM_BYTES: usize = 256 * 1024;
pub const DEFAULT_TIMEOUT_MS: u64 = 3_000;
pub const MIN_TIMEOUT_MS: u64 = 50;
pub const MAX_TIMEOUT_MS: u64 = 15_000;
pub const ORCHESTRATION_PROTOCOL_HEADER: &str = "x-t3-orchestration-protocol";
pub const ORCHESTRATION_PROTOCOL_VERSION: &str = "2";

/// True only for exact `/api/code/threads/lights`.
pub fn owns(path: &str) -> bool {
    path == ROUTE_PATH
}

#[derive(Clone)]
pub struct Settings {
    /// Loopback upstream URL pointing at the Code box's `/api/orchestration/thread-lights` endpoint.
    pub upstream_url: String,
    /// Optional pinned owner admin account ID (defaults to `fork_door.account` when configured).
    pub account: Option<String>,
    /// Optional server-side bearer token for the Code box (never logged or returned to clients).
    pub upstream_token: Option<Zeroizing<String>>,
    /// Per-request upstream HTTP timeout.
    pub timeout: Duration,
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("code_lights::Settings(..)")
    }
}

impl Settings {
    pub fn read(
        get: &dyn Fn(&str) -> Option<String>,
        fork_door: Option<&crate::fork_door::Settings>,
    ) -> Result<Option<Self>, String> {
        let enabled = get(ENABLE_ENV).unwrap_or_default();
        match enabled.trim() {
            "" | "0" => return Ok(None),
            "1" => {}
            _ => return Err(format!("{ENABLE_ENV}: expected 0, 1, or empty")),
        }

        let upstream_raw = get(UPSTREAM_ENV).unwrap_or_default();
        let upstream_url = parse_upstream_url(upstream_raw.trim())?;

        let account = get(ACCOUNT_ENV)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .or_else(|| fork_door.map(|fd| fd.account.clone()));

        let upstream_token = read_optional_token(get)?;

        let timeout_ms = match get(TIMEOUT_MS_ENV)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
        {
            None => DEFAULT_TIMEOUT_MS,
            Some(raw) => raw
                .parse::<u64>()
                .map_err(|_| format!("{TIMEOUT_MS_ENV}: expected integer milliseconds"))?
                .clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
        };

        Ok(Some(Self {
            upstream_url,
            account,
            upstream_token,
            timeout: Duration::from_millis(timeout_ms),
        }))
    }

    pub fn permits_account(&self, user_id: &str) -> bool {
        match self.account.as_deref() {
            Some(owner) => user_id == owner,
            None => true,
        }
    }
}

fn read_optional_token(
    get: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<Zeroizing<String>>, String> {
    if let Some(path_raw) = get(TOKEN_FILE_ENV)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
    {
        let path = Path::new(&path_raw);
        if !path.is_absolute() {
            return Err(format!("{TOKEN_FILE_ENV}: must be an absolute path"));
        }
        let raw = std::fs::read_to_string(path)
            .map_err(|_| format!("{TOKEN_FILE_ENV}: could not read token file"))?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(format!("{TOKEN_FILE_ENV}: token file is empty"));
        }
        return Ok(Some(Zeroizing::new(trimmed.to_owned())));
    }
    Ok(get(TOKEN_ENV)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .map(Zeroizing::new))
}

fn parse_upstream_url(raw: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Err(format!("{UPSTREAM_ENV}: required when {ENABLE_ENV}=1"));
    }
    let parsed = url::Url::parse(raw)
        .map_err(|_| format!("{UPSTREAM_ENV}: must be a valid loopback http:// URL"))?;
    if parsed.scheme() != "http" {
        return Err(format!(
            "{UPSTREAM_ENV}: only loopback http:// is allowed for local Code-box proxy"
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(format!("{UPSTREAM_ENV}: must not contain credentials"));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(format!("{UPSTREAM_ENV}: must not contain query or fragment"));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| format!("{UPSTREAM_ENV}: missing host"))?;
    if !matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1") {
        return Err(format!(
            "{UPSTREAM_ENV}: host must be loopback (127.0.0.1, localhost, or ::1)"
        ));
    }
    let base = raw.trim_end_matches('/');
    if base.ends_with(UPSTREAM_LIGHTS_PATH) {
        Ok(base.to_owned())
    } else {
        Ok(format!("{base}{UPSTREAM_LIGHTS_PATH}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodeLightState {
    Needs,
    Stuck,
    Failed,
    Ready,
    Working,
    #[serde(other)]
    Unknown,
}

impl CodeLightState {
    fn rank(self) -> u8 {
        match self {
            Self::Needs => 0,
            Self::Stuck => 1,
            Self::Failed => 2,
            Self::Ready => 3,
            Self::Working => 4,
            Self::Unknown => 5,
        }
    }
}

/// Strictly title-free compact row emitted by `GET /api/code/threads/lights`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompactCodeLightRow {
    pub source: &'static str,
    pub id: String,
    pub state: CodeLightState,
    pub since: String,
    pub seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeLightsLiveResponse {
    pub ok: bool,
    pub state: &'static str,
    pub freshness: &'static str,
    pub environment_id: String,
    pub threads: Vec<CompactCodeLightRow>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpstreamLightsPayload {
    environment_id: String,
    threads: Vec<UpstreamLightRow>,
}

#[derive(Debug, Deserialize)]
struct UpstreamLightRow {
    #[serde(default)]
    source: Option<String>,
    id: String,
    state: CodeLightState,
    since: String,
    #[serde(default)]
    seq: u64,
}

pub fn is_safe_code_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= MAX_ID_LEN
        && raw.bytes().all(|b| {
            b > 0x20 && b != 0x7f && !matches!(b, b'/' | b'?' | b'#' | b'\\')
        })
}

/// Parses and strictly allowlists the upstream Code-box response into title-free
/// `{ source, id, state, since, seq }` rows. Any `title` or extra field is discarded.
pub fn parse_and_sanitize_upstream_body(
    bytes: &[u8],
) -> Result<CodeLightsLiveResponse, &'static str> {
    let parsed: UpstreamLightsPayload = serde_json::from_slice(bytes).map_err(|_| "invalid_json")?;
    if !is_safe_code_id(&parsed.environment_id) {
        return Err("invalid_environment_id");
    }

    let mut seen = HashSet::new();
    let mut rows: Vec<(CompactCodeLightRow, i64)> = Vec::new();
    let total_input = parsed.threads.len();

    for row in parsed.threads {
        if let Some(src) = row.source.as_deref() {
            if src != "code" {
                continue;
            }
        }
        if !is_safe_code_id(&row.id) {
            continue;
        }
        let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&row.since) else {
            continue;
        };
        if !seen.insert(row.id.clone()) {
            continue;
        }
        rows.push((
            CompactCodeLightRow {
                source: "code",
                id: row.id,
                state: row.state,
                since: row.since,
                seq: row.seq,
            },
            dt.timestamp_millis(),
        ));
    }

    if total_input > 0 && rows.is_empty() {
        return Err("no_valid_rows");
    }

    rows.sort_by(|(a, a_ms), (b, b_ms)| {
        a.state
            .rank()
            .cmp(&b.state.rank())
            .then_with(|| b_ms.cmp(a_ms))
            .then_with(|| a.id.cmp(&b.id))
    });

    let threads = rows
        .into_iter()
        .take(MAX_ROWS)
        .map(|(row, _)| row)
        .collect();

    Ok(CodeLightsLiveResponse {
        ok: true,
        state: "live",
        freshness: "live",
        environment_id: parsed.environment_id,
        threads,
    })
}

fn unknown_stale_response(status: StatusCode) -> Response<Body> {
    reply::json(
        status,
        &json!({
            "ok": false,
            "state": "unknown",
            "freshness": "stale",
            "environmentId": null,
            "threads": []
        }),
        true,
    )
}

fn method_not_allowed() -> Response<Body> {
    let mut res = reply::error(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed", true);
    res.headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("GET"));
    res
}

fn caller_authorized(identity: &server_auth::Identity, settings: &Settings) -> bool {
    if !settings.permits_account(&identity.user.id) {
        return false;
    }
    match &identity.credential {
        Credential::Session { .. } => {
            identity.user.role == Role::Admin && identity.account_role == Role::Admin
        }
        Credential::Device { .. } if identity.is_service() => {
            identity.account_role == Role::Admin
                && identity
                    .service_scopes()
                    .is_some_and(|scopes| scopes == [Scope::OrchestrationRead])
        }
        Credential::Device { .. } | Credential::Legacy => false,
    }
}

/// Handles `GET /api/code/threads/lights`.
pub async fn serve(app: &Arc<App>, req: Request<Body>) -> Response<Body> {
    let Some(settings) = app.config.code_lights.as_ref() else {
        return reply::error(StatusCode::NOT_FOUND, "Not found", true);
    };

    if req.method() != Method::GET {
        return method_not_allowed();
    }

    let (parts, _body) = req.into_parts();
    let creds = identity::creds_of(&parts);
    let layer = Arc::clone(&app.identity);
    let identity = match tokio::task::spawn_blocking(move || {
        layer.gate_current_blocking(&creds, ROUTE_PATH)
    })
    .await
    {
        Ok(Ok(id)) => id,
        Ok(Err(rejected)) => return rejected.into_response(),
        Err(_) => return identity::Rejection::Unavailable.into_response(),
    };

    if !caller_authorized(&identity, settings) {
        return reply::error(StatusCode::FORBIDDEN, "Forbidden", true);
    }

    fetch_upstream_lights(settings).await
}

async fn fetch_upstream_lights(settings: &Settings) -> Response<Body> {
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(settings.timeout)
        .build()
    else {
        return unknown_stale_response(StatusCode::BAD_GATEWAY);
    };

    let mut req_builder = client
        .get(&settings.upstream_url)
        .header(ORCHESTRATION_PROTOCOL_HEADER, ORCHESTRATION_PROTOCOL_VERSION)
        .header(header::ACCEPT, "application/json");

    if let Some(token) = settings.upstream_token.as_ref() {
        req_builder = req_builder.header(header::AUTHORIZATION, format!("Bearer {}", token.as_str()));
    }

    let mut upstream_res = match req_builder.send().await {
        Ok(res) => res,
        Err(err) if err.is_timeout() => {
            return unknown_stale_response(StatusCode::GATEWAY_TIMEOUT);
        }
        Err(_) => {
            return unknown_stale_response(StatusCode::BAD_GATEWAY);
        }
    };

    match upstream_res.status() {
        StatusCode::OK => {}
        StatusCode::SERVICE_UNAVAILABLE => {
            return unknown_stale_response(StatusCode::SERVICE_UNAVAILABLE);
        }
        StatusCode::GATEWAY_TIMEOUT => {
            return unknown_stale_response(StatusCode::GATEWAY_TIMEOUT);
        }
        _ => {
            return unknown_stale_response(StatusCode::BAD_GATEWAY);
        }
    }

    let mut body = Vec::new();
    loop {
        match upstream_res.chunk().await {
            Ok(Some(chunk)) => {
                if body.len().saturating_add(chunk.len()) > MAX_UPSTREAM_BYTES {
                    return unknown_stale_response(StatusCode::BAD_GATEWAY);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(err) if err.is_timeout() => {
                return unknown_stale_response(StatusCode::GATEWAY_TIMEOUT);
            }
            Err(_) => {
                return unknown_stale_response(StatusCode::BAD_GATEWAY);
            }
        }
    }

    match parse_and_sanitize_upstream_body(&body) {
        Ok(live) => match serde_json::to_string(&live) {
            Ok(serialized) => reply::json_text(StatusCode::OK, serialized, true),
            Err(_) => unknown_stale_response(StatusCode::BAD_GATEWAY),
        },
        Err(_) => unknown_stale_response(StatusCode::BAD_GATEWAY),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn settings_default_off_and_reject_non_loopback_upstream() {
        let empty = HashMap::<String, String>::new();
        assert!(Settings::read(&|k| empty.get(k).cloned(), None)
            .ok()
            .flatten()
            .is_none());

        let remote = HashMap::from([
            (ENABLE_ENV.to_owned(), "1".to_owned()),
            (
                UPSTREAM_ENV.to_owned(),
                "http://evil.example:3773".to_owned(),
            ),
        ]);
        assert!(Settings::read(&|k| remote.get(k).cloned(), None).is_err());

        let ok_map = HashMap::from([
            (ENABLE_ENV.to_owned(), "1".to_owned()),
            (UPSTREAM_ENV.to_owned(), "http://127.0.0.1:3773".to_owned()),
            (TIMEOUT_MS_ENV.to_owned(), "250".to_owned()),
        ]);
        let parsed = Settings::read(&|k| ok_map.get(k).cloned(), None)
            .ok()
            .flatten();
        assert!(parsed.is_some());
        if let Some(cfg) = parsed {
            assert_eq!(
                cfg.upstream_url,
                "http://127.0.0.1:3773/api/orchestration/thread-lights"
            );
            assert_eq!(cfg.timeout, Duration::from_millis(250));
        }
    }

    #[test]
    fn strips_titles_preserves_failed_stuck_and_maps_future_states_to_unknown() {
        let payload = br#"{
            "environmentId": "env-01",
            "extraTop": "SECRET_TOP",
            "threads": [
                {
                    "source": "code",
                    "id": "thr-failed",
                    "title": "SECRET_TITLE_FAILED",
                    "state": "failed",
                    "since": "2026-12-31T10:00:00Z",
                    "seq": 9,
                    "extraRow": "SECRET_ROW"
                },
                {
                    "source": "code",
                    "id": "thr-stuck",
                    "title": "SECRET_TITLE_STUCK",
                    "state": "stuck",
                    "since": "2026-12-31T10:01:00Z",
                    "seq": 10
                },
                {
                    "source": "code",
                    "id": "thr-future",
                    "title": "SECRET_TITLE_FUTURE",
                    "state": "future_v9",
                    "since": "2026-12-31T10:02:00Z",
                    "seq": 11
                }
            ]
        }"#;
        let parsed = parse_and_sanitize_upstream_body(payload);
        assert!(parsed.is_ok());
        if let Ok(resp) = parsed {
            assert_eq!(resp.freshness, "live");
            assert_eq!(resp.threads.len(), 3);
            let serialized = serde_json::to_string(&resp).unwrap_or_default();
            assert!(!serialized.contains("SECRET_TITLE"));
            assert!(!serialized.contains("SECRET_TOP"));
            assert!(!serialized.contains("SECRET_ROW"));
            assert!(!serialized.contains("\"title\""));
            assert_eq!(resp.threads.first().map(|r| r.state), Some(CodeLightState::Stuck));
            assert_eq!(resp.threads.get(1).map(|r| r.state), Some(CodeLightState::Failed));
            assert_eq!(resp.threads.get(2).map(|r| r.state), Some(CodeLightState::Unknown));
        }
    }
}
