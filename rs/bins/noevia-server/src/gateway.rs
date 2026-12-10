//! The inbound OpenAI-compatible gateway (`/v1/*`), so n8n, Hermes, T3 and scripts can use Noevia as
//! their one model endpoint (plan: noevia-gateway.md, step B). Behind `NOEVIA_GATEWAY=1` (strict 0/1,
//! default off): off, `/v1/*` is not this front's and nothing here runs.
//!
//! What this step does: the bearer check (a service token with the `inference` scope, L8's
//! `verify_service_bearer`), OpenAI-shaped errors, a per-token request rate limit, and `GET /v1/models`
//! (the account's configured roles and `auto`; never a model name, file, path or machine). Chat
//! completions and embeddings answer 501 until their steps land.
//!
//! The token's account is the account whose roles are listed. No request body is read or logged here.
//!
//! Key rules (verify_service_bearer): the header may carry the token with or without the `Bearer ` prefix
//! (a bare `Authorization: nvs_...` works); a token whose grant was revoked is deleted, so it is the same 401
//! as an unknown one (403 is for a good token that lacks the scope, or whose account is disabled or expired).
//! `/v1/models` has no `auto` entry when the account has no role configured (an empty list).

use crate::{identity, reply, App};
use axum::body::Body;
use axum::http::{header, HeaderValue, Method, Request, Response, StatusCode};
use js_json::JValue;
use serde_json::json;
use server_auth::service::{verify_service_bearer, Scope, ServiceTokenDenied, ServiceTokenInfo};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The switch (strict: unset, empty or `0` is off, `1` is on, anything else refuses startup).
pub const SWITCH: &str = "NOEVIA_GATEWAY";
/// Requests a minute one token may make (default [`DEFAULT_RPM`]).
pub const RPM: &str = "NOEVIA_GATEWAY_RPM";
pub const DEFAULT_RPM: u32 = 120;

/// The chat roles a request may name as a model, in the order the app lists them.
const ROLES: [&str; 5] = ["fast", "smart", "code", "creative", "vision"];

pub fn parse_switch(raw: Option<&str>) -> Result<bool, String> {
    match raw {
        None | Some("") | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(format!("{SWITCH} must be unset, 0 or 1")),
    }
}

pub fn parse_rpm(raw: Option<&str>) -> Result<u32, String> {
    match raw.map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(DEFAULT_RPM),
        Some(v) => v
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=100_000).contains(n))
            .ok_or_else(|| format!("{RPM} must be a number from 1 to 100000")),
    }
}

/// Whether this front answers `path` as the gateway.
pub fn owns(app: &App, path: &str) -> bool {
    app.config.gateway && (path == "/v1" || path.starts_with("/v1/"))
}

/// An OpenAI-shaped error: `{"error":{"message","type","code"}}`.
pub(crate) fn error(status: StatusCode, kind: &str, code: &str, message: &str) -> Response<Body> {
    reply::json(
        status,
        &json!({"error": {"message": message, "type": kind, "code": code}}),
        true,
    )
}

fn denied(why: ServiceTokenDenied) -> Response<Body> {
    match why {
        ServiceTokenDenied::Missing => error(
            StatusCode::UNAUTHORIZED,
            "invalid_request_error",
            "invalid_api_key",
            "No API key was sent. Send the token as `Authorization: Bearer <token>`.",
        ),
        ServiceTokenDenied::Invalid => error(
            StatusCode::UNAUTHORIZED,
            "invalid_request_error",
            "invalid_api_key",
            "The API key is not valid.",
        ),
        ServiceTokenDenied::WrongScope
        | ServiceTokenDenied::Revoked
        | ServiceTokenDenied::Expired => error(
            StatusCode::FORBIDDEN,
            "permission_error",
            "permission_denied",
            "This key may not use the inference endpoint.",
        ),
        ServiceTokenDenied::Unavailable => unavailable(),
    }
}

pub(crate) fn unavailable() -> Response<Body> {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "server_error",
        "service_unavailable",
        "The endpoint is not available right now.",
    )
}

/// The most tokens whose windows are kept at once. A token seen when the table is full and nothing has
/// expired is refused (429) until a window ends: the table never grows past this, and a lookup is one hash.
const MAX_TOKENS: usize = 4096;
const WINDOW_MS: i64 = 60_000;
/// Expired windows are swept at most this often, only when the table is full.
const SWEEP_MS: i64 = 1_000;

/// The per-token request counts: fixed one-minute windows.
#[derive(Default)]
struct Windows {
    map: HashMap<String, (i64, u32)>,
    last_sweep: i64,
}

/// The gateway's counters, one set per running front: per-token and per-account windows, and the requests each
/// account has running.
#[derive(Default)]
pub struct State {
    tokens: Mutex<Windows>,
    accounts: Mutex<Windows>,
    pub live: Arc<crate::gateway_chat::Live>,
}

/// `Ok` when `token` may make a request at `now_ms`; `Err(seconds)` to wait otherwise (its rate is spent, or the
/// table is full of live windows and this token has none yet).
fn take(w: &mut Windows, token: &str, rpm: u32, now_ms: i64) -> Result<(), u64> {
    if !w.map.contains_key(token) && w.map.len() >= MAX_TOKENS {
        if now_ms.saturating_sub(w.last_sweep) >= SWEEP_MS || now_ms < w.last_sweep {
            w.last_sweep = now_ms;
            w.map
                .retain(|_, (start, _)| now_ms.saturating_sub(*start) < WINDOW_MS);
        }
        if w.map.len() >= MAX_TOKENS {
            return Err(60);
        }
    }
    let entry = w.map.entry(token.to_owned()).or_insert((now_ms, 0));
    if now_ms.saturating_sub(entry.0) >= WINDOW_MS || now_ms < entry.0 {
        *entry = (now_ms, 0);
    }
    if entry.1 >= rpm {
        let left = WINDOW_MS.saturating_sub(now_ms.saturating_sub(entry.0));
        return Err(u64::try_from(left.saturating_add(999) / 1000).unwrap_or(60));
    }
    entry.1 = entry.1.saturating_add(1);
    Ok(())
}

fn too_many(retry_after: u64) -> Response<Body> {
    let mut res = error(
        StatusCode::TOO_MANY_REQUESTS,
        "rate_limit_error",
        "rate_limit_exceeded",
        "Too many requests for this key. Retry after the time in `Retry-After`.",
    );
    if let Ok(v) = HeaderValue::from_str(&retry_after.to_string()) {
        res.headers_mut().insert(header::RETRY_AFTER, v);
    }
    res
}

/// Checks the bearer: the token is looked up on a reader connection and takes the writer only to stamp its use.
async fn authenticate(
    app: &Arc<App>,
    bearer: String,
) -> Result<ServiceTokenInfo, ServiceTokenDenied> {
    let app = Arc::clone(app);
    tokio::task::spawn_blocking(move || {
        let store = app
            .identity
            .store_blocking()
            .map_err(|_| ServiceTokenDenied::Unavailable)?;
        let writer = app
            .writes
            .writer()
            .map_err(|_| ServiceTokenDenied::Unavailable)?;
        verify_service_bearer(
            &store,
            &writer,
            &bearer,
            Scope::Inference,
            identity::now_ms(),
        )
    })
    .await
    .unwrap_or(Err(ServiceTokenDenied::Unavailable))
}

/// `GET /v1/models`: `auto` and every role the account has configured. Each entry says what it can do; none names
/// a model, a file or a machine.
pub fn models_body(roles: &JValue) -> serde_json::Value {
    let configured: Vec<&str> = ROLES
        .iter()
        .copied()
        .filter(|r| roles.get(r).as_str().is_some_and(|m| !m.is_empty()))
        .collect();
    let entry = |id: &str, capabilities: &[&str]| {
        json!({
            "id": id,
            "object": "model",
            "created": 0,
            "owned_by": "noevia",
            "noevia": {"kind": "role", "capabilities": capabilities},
        })
    };
    let mut data = Vec::new();
    if !configured.is_empty() {
        data.push(entry("auto", &["chat", "tools", "streaming"]));
    }
    for role in configured {
        let capabilities: &[&str] = if role == "vision" {
            &["chat", "vision", "streaming"]
        } else {
            &["chat", "tools", "streaming"]
        };
        data.push(entry(role, capabilities));
    }
    json!({"object": "list", "data": data})
}

async fn roles_of(app: &Arc<App>, info: &ServiceTokenInfo) -> Option<JValue> {
    let data = app.config.data_dir.clone()?;
    let user = info.user_id.clone();
    tokio::task::spawn_blocking(move || {
        let dir = server_projects::store::user_dir(&data, &user).ok()?;
        Some(crate::auto_roles_routes::read_effective_roles(&dir))
    })
    .await
    .ok()
    .flatten()
}

fn not_found(what: &str) -> Response<Body> {
    error(
        StatusCode::NOT_FOUND,
        "invalid_request_error",
        "not_found",
        &format!("{what} is not an endpoint of this server."),
    )
}

fn method_not_allowed(allow: &'static str) -> Response<Body> {
    let mut res = error(
        StatusCode::METHOD_NOT_ALLOWED,
        "invalid_request_error",
        "method_not_allowed",
        "This method is not allowed here.",
    );
    res.headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static(allow));
    res
}

/// The `Authorization` header's text (empty when there is none or it is not text).
pub fn bearer_of(req: &Request<Body>) -> String {
    req.headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned()
}

/// Whether this request carries a body the gateway reads (only the chat call does).
pub fn wants_body(method: &Method, path: &str) -> bool {
    *method == Method::POST && path.trim_end_matches('/') == "/v1/chat/completions"
}

/// A request body past the cap.
pub fn too_large() -> Response<Body> {
    error(
        StatusCode::PAYLOAD_TOO_LARGE,
        "invalid_request_error",
        "request_too_large",
        "The request body is too large.",
    )
}

/// The chat limits of a gateway that is on: `(max wait s, keep-alive ms, streams per account, account RPM)`.
pub const DEFAULT_MAX_WAIT_S: u64 = 300;
pub const DEFAULT_KEEPALIVE_MS: u64 = 10_000;
pub const DEFAULT_STREAMS: u32 = 4;
pub const DEFAULT_ACCOUNT_RPM: u32 = 60;

pub fn default_chat_limits() -> (u64, u64, u32, u32) {
    (
        DEFAULT_MAX_WAIT_S,
        DEFAULT_KEEPALIVE_MS,
        DEFAULT_STREAMS,
        DEFAULT_ACCOUNT_RPM,
    )
}

/// `NOEVIA_GATEWAY_TOTAL_S` (a whole stream, 1..=7200, default 1800) and `NOEVIA_GATEWAY_IDLE_S` (silence from the
/// engine, 1..=3600, default 120).
pub fn parse_deadlines(get: &impl Fn(&str) -> Option<String>) -> Result<(u64, u64), String> {
    Ok((
        bounded(get, "NOEVIA_GATEWAY_TOTAL_S", 1800, 1, 7200)?,
        bounded(get, "NOEVIA_GATEWAY_IDLE_S", 120, 1, 3600)?,
    ))
}

fn bounded<T: std::str::FromStr + PartialOrd + Copy>(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    default: T,
    lo: T,
    hi: T,
) -> Result<T, String> {
    match get(name)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
    {
        None => Ok(default),
        Some(v) => v
            .parse::<T>()
            .ok()
            .filter(|n| *n >= lo && *n <= hi)
            .ok_or_else(|| format!("{name} must be a whole number in its allowed range")),
    }
}

/// Reads the chat limits (only when the gateway is on): `NOEVIA_GATEWAY_MAX_WAIT_S` 1..=3600,
/// `NOEVIA_GATEWAY_KEEPALIVE_MS` 1000..=60000, `NOEVIA_GATEWAY_STREAMS` 1..=64, `NOEVIA_GATEWAY_ACCOUNT_RPM` 1..=100000.
pub fn parse_chat_limits(
    get: &impl Fn(&str) -> Option<String>,
) -> Result<(u64, u64, u32, u32), String> {
    Ok((
        bounded(
            get,
            "NOEVIA_GATEWAY_MAX_WAIT_S",
            DEFAULT_MAX_WAIT_S,
            1,
            3600,
        )?,
        bounded(
            get,
            "NOEVIA_GATEWAY_KEEPALIVE_MS",
            DEFAULT_KEEPALIVE_MS,
            1000,
            60_000,
        )?,
        bounded(get, "NOEVIA_GATEWAY_STREAMS", DEFAULT_STREAMS, 1, 64)?,
        bounded(
            get,
            "NOEVIA_GATEWAY_ACCOUNT_RPM",
            DEFAULT_ACCOUNT_RPM,
            1,
            100_000,
        )?,
    ))
}

/// The key, then the per-token rate: `Ok(token info)` for a caller let in. A poisoned limiter fails closed.
pub async fn admit(
    app: &Arc<App>,
    bearer: String,
) -> Result<ServiceTokenInfo, Box<Response<Body>>> {
    let info = authenticate(app, bearer)
        .await
        .map_err(|why| Box::new(denied(why)))?;
    let verdict = match app.gateway.tokens.lock() {
        Ok(mut w) => take(
            &mut w,
            &info.token_id,
            app.config.gateway_rpm,
            identity::now_ms(),
        ),
        Err(_) => return Err(Box::new(unavailable())),
    };
    verdict.map_err(|wait| Box::new(too_many(wait)))?;
    Ok(info)
}

/// Answers a checked request under `/v1/`. `info` is the token `admit` let in; `body` is empty except for chat.
pub async fn serve(
    app: &Arc<App>,
    info: &ServiceTokenInfo,
    method: Method,
    path: String,
    body: bytes::Bytes,
) -> Response<Body> {
    let path = path.trim_end_matches('/').to_owned();
    match (method, path.as_str()) {
        (Method::GET, "/v1/models") => match roles_of(app, info).await {
            Some(roles) => reply::json(StatusCode::OK, &models_body(&roles), true),
            None => unavailable(),
        },
        (_, "/v1/models") => method_not_allowed("GET"),
        (Method::GET, p) if p.starts_with("/v1/models/") => {
            let id = p.strip_prefix("/v1/models/").unwrap_or("");
            let Some(roles) = roles_of(app, info).await else {
                return unavailable();
            };
            let body = models_body(&roles);
            let found = body
                .get("data")
                .and_then(|d| d.as_array())
                .and_then(|list| {
                    list.iter()
                        .find(|m| m.get("id").and_then(|i| i.as_str()) == Some(id))
                })
                .cloned();
            match found {
                Some(model) => reply::json(StatusCode::OK, &model, true),
                None => error(
                    StatusCode::NOT_FOUND,
                    "invalid_request_error",
                    "model_not_found",
                    "No such model.",
                ),
            }
        }
        (Method::POST, "/v1/chat/completions") => {
            // Per ACCOUNT, across all its tokens, on top of the per-token rate; closed when the table is poisoned.
            let verdict = match app.gateway.accounts.lock() {
                Ok(mut w) => take(
                    &mut w,
                    &format!("acct:{}", info.user_id),
                    app.config.gateway_account_rpm,
                    identity::now_ms(),
                ),
                Err(_) => return unavailable(),
            };
            if let Err(wait) = verdict {
                return too_many(wait);
            }
            let Some(roles) = roles_of(app, info).await else {
                return unavailable();
            };
            crate::gateway_chat::chat(app, &info.user_id, &roles, &body).await
        }
        (Method::POST, "/v1/embeddings") => error(
            StatusCode::NOT_IMPLEMENTED,
            "server_error",
            "not_implemented",
            "This endpoint is not available yet.",
        ),
        (_, "/v1/chat/completions" | "/v1/embeddings") => method_not_allowed("POST"),
        _ => not_found("This path"),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_strict() {
        assert_eq!(parse_switch(None), Ok(false));
        assert_eq!(parse_switch(Some("")), Ok(false));
        assert_eq!(parse_switch(Some("0")), Ok(false));
        assert_eq!(parse_switch(Some("1")), Ok(true));
        for bad in ["true", "2", " 1", "yes"] {
            assert!(parse_switch(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_rate_is_a_bounded_number() {
        assert_eq!(parse_rpm(None), Ok(DEFAULT_RPM));
        assert_eq!(parse_rpm(Some(" 30 ")), Ok(30));
        for bad in ["0", "-1", "abc", "100001", "1.5"] {
            assert!(parse_rpm(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_token_gets_its_rate_a_minute_and_a_new_window_after() {
        let mut w = Windows::default();
        for _ in 0..3 {
            assert!(take(&mut w, "a", 3, 1_000).is_ok());
        }
        // The fourth is refused until the window ends; another token is not held up.
        assert_eq!(take(&mut w, "a", 3, 1_000), Err(60));
        assert_eq!(take(&mut w, "a", 3, 31_000), Err(30));
        assert!(take(&mut w, "b", 3, 1_000).is_ok());
        assert!(take(&mut w, "a", 3, 61_000).is_ok());
    }

    #[test]
    fn the_table_never_grows_past_its_cap_and_new_tokens_wait_when_it_is_full_of_live_windows() {
        let mut w = Windows::default();
        for i in 0..MAX_TOKENS {
            assert!(take(&mut w, &format!("t{i}"), 5, 1_000).is_ok());
        }
        // Full of live windows: a new token waits, a known one still counts.
        assert_eq!(take(&mut w, "new", 5, 2_000), Err(60));
        assert!(take(&mut w, "t0", 5, 2_000).is_ok());
        assert_eq!(w.map.len(), MAX_TOKENS);
        // Once the windows have ended, the table is swept and the new token is let in.
        assert!(take(&mut w, "new", 5, 61_001).is_ok());
        assert!(w.map.len() <= MAX_TOKENS);
        // Sweeps are at most once a second: a new token right after finds the room the sweep made.
        assert!(take(&mut w, "another", 5, 61_002).is_ok());
    }

    fn roles(pairs: &[(&str, &str)]) -> JValue {
        JValue::Obj(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), JValue::from(*v)))
                .collect(),
        )
    }

    #[test]
    fn the_list_has_auto_and_the_configured_roles_and_names_no_model() {
        let body = models_body(&roles(&[
            ("fast", "qa-secret-model-a.gguf"),
            ("smart", ""),
            ("vision", "qa-secret-model-b"),
        ]));
        let ids: Vec<&str> = body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["auto", "fast", "vision"]);
        let text = body.to_string();
        assert!(!text.contains("qa-secret"), "{text}");
        assert!(!text.contains(".gguf"));
        assert_eq!(body["object"], "list");
        assert_eq!(body["data"][2]["noevia"]["capabilities"][1], "vision");
    }

    #[test]
    fn with_no_role_set_the_list_is_empty() {
        assert_eq!(models_body(&roles(&[]))["data"], json!([]));
    }
}
