//! `GET /api/admin/usage-router`: read-only deterministic usage, measured-strength, and
//! burn-rate autorouter decision backed by `autorouter::usage_router` (H39) and `quota_hub_routes`.
//!
//! Hard invariants:
//! 1. **Fail-closed, OFF by default:** gated by `NOEVIA_USAGE_ROUTER_API` (unset/empty/`"0"` = off,
//!    `"1"` = on, anything else refuses startup). When off, returns `404` (`Cache-Control: no-store`)
//!    even for an administrator.
//! 2. **Strict auth & method wall:** `GET` only (`405` with `Allow: GET` otherwise). Strictly
//!    authenticated admin person browser session (`Credential::Session { .. }` + `Role::Admin` +
//!    `account_role == Role::Admin` + `!disabled`). Unauthenticated -> `401`; non-admin, disabled,
//!    device, service, or legacy token -> `403`.
//! 3. **Deterministic, privacy-safe routing:** allowlisted query params (`task`, `privacy`,
//!    `search`); unknown/duplicate/malformed values fail closed with `400`. `quota_hub` readings are
//!    filtered strictly to `scope: null` and finite `used_pct` in `0.0..=100.0` (unknown is never
//!    zero). Hard stop is `97.0%` (`DEFAULT_HARD_STOP_PCT`), `resetCreditsPolicy` is
//!    `"never_spend"`, zero dollar costs, zero Diary/Novie/OpenCloud paths or data.

use crate::{identity, reply, App};
use autorouter::usage_router::{
    parse_rfc3339_epoch_s, route_deterministic, select_tools_for_small_model, ModelProfile,
    ProviderWindowUsage, RoutingDecision, RoutingRequest, TaskKind, DEFAULT_HARD_STOP_PCT,
    DEFAULT_LOCAL_SEARCH_TOOL, DEFAULT_SMALL_MODEL_MAX_PARAMS_B, DEFAULT_SMALL_MODEL_TOOL_CAP,
};
use axum::{
    body::Body,
    http::{header, HeaderValue, Method, Request, Response, StatusCode},
    response::IntoResponse,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, Role};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const SWITCH: &str = "NOEVIA_USAGE_ROUTER_API";
pub const PATH: &str = "/api/admin/usage-router";
pub const RESET_CREDITS_POLICY: &str = "never_spend";

const MAX_QUERY_BYTES: usize = 256;
const MAX_PROVIDERS: usize = 16;
const MAX_METERS_PER_PROVIDER: usize = 32;
const MAX_NAME_LEN: usize = 64;
const SMALL_MODEL_CAP_USIZE: usize = DEFAULT_SMALL_MODEL_TOOL_CAP;
const CANDIDATE_TOOLS: &[&str] = &[
    DEFAULT_LOCAL_SEARCH_TOOL,
    "read_file",
    "edit_file",
    "grep",
    "git_diff",
    "run_tests",
    "note_search",
    "doc_index",
    "list_tasks",
    "web_search",
];

/// Strict opt-in parser for [`SWITCH`]: unset, empty or `0` is off; `1` is on; any other value
/// refuses startup without echoing the value.
pub fn parse_switch(raw: Option<&str>) -> Result<bool, String> {
    crate::node_presence::parse_strict(SWITCH, raw)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct QueryParams {
    task_kind: TaskKind,
    privacy_local_only: bool,
    search_first: bool,
}

impl Default for QueryParams {
    fn default() -> Self {
        Self {
            task_kind: TaskKind::Code,
            privacy_local_only: false,
            search_first: false,
        }
    }
}

fn parse_task_kind(value: &str) -> Result<TaskKind, &'static str> {
    match value {
        "code" => Ok(TaskKind::Code),
        "chat" => Ok(TaskKind::Chat),
        "research" => Ok(TaskKind::Research),
        "writing" => Ok(TaskKind::Writing),
        "ops" => Ok(TaskKind::Orchestrate),
        _ => Err("invalid task query parameter"),
    }
}

fn parse_privacy(value: &str) -> Result<bool, &'static str> {
    match value {
        "standard" => Ok(false),
        "private" => Ok(true),
        _ => Err("invalid privacy query parameter"),
    }
}

fn parse_search(value: &str) -> Result<bool, &'static str> {
    match value {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err("invalid search query parameter"),
    }
}

/// Strictly parses allowlisted query parameters (`task`, `privacy`, `search`).
/// Rejects unknown keys, duplicate keys, empty segments, control characters, and malformed values.
fn parse_query(raw: Option<&str>) -> Result<QueryParams, &'static str> {
    let Some(query) = raw else {
        return Ok(QueryParams::default());
    };
    if query.is_empty() {
        return Ok(QueryParams::default());
    }
    if query.len() > MAX_QUERY_BYTES {
        return Err("query string too long");
    }
    if query
        .bytes()
        .any(|b| !b.is_ascii_graphic() || b == b'%' || b == b'+')
    {
        return Err("invalid query encoding");
    }

    let mut params = QueryParams::default();
    let mut seen_task = false;
    let mut seen_privacy = false;
    let mut seen_search = false;

    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            return Err("malformed query parameter");
        };
        if key.is_empty() || value.is_empty() {
            return Err("malformed query parameter");
        }
        match key {
            "task" => {
                if seen_task {
                    return Err("duplicate task query parameter");
                }
                seen_task = true;
                params.task_kind = parse_task_kind(value)?;
            }
            "privacy" => {
                if seen_privacy {
                    return Err("duplicate privacy query parameter");
                }
                seen_privacy = true;
                params.privacy_local_only = parse_privacy(value)?;
            }
            "search" => {
                if seen_search {
                    return Err("duplicate search query parameter");
                }
                seen_search = true;
                params.search_first = parse_search(value)?;
            }
            _ => return Err("unknown query parameter"),
        }
    }

    Ok(params)
}

fn is_admin_browser_session(id: &Identity) -> bool {
    matches!(id.credential, Credential::Session { .. })
        && id.user.role == Role::Admin
        && id.account_role == Role::Admin
        && !id.user.disabled
}

fn method_not_allowed() -> Response<Body> {
    let mut res = reply::error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed", true);
    res.headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("GET"));
    res
}

fn clean_label(value: Option<&Value>) -> Option<String> {
    let raw = value?.as_str()?.trim();
    if raw.is_empty() || raw.len() > MAX_NAME_LEN {
        return None;
    }
    if !raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
    {
        return None;
    }
    Some(raw.to_owned())
}

fn finite_pct(value: Option<&Value>) -> Option<f64> {
    let pct = value?.as_f64()?;
    if pct.is_finite() && (0.0..=100.0).contains(&pct) {
        Some(pct)
    } else {
        None
    }
}

fn estimate_burn_pct_per_hour(
    used_pct: f64,
    window_minutes: Option<i64>,
    resets_at_epoch_s: i64,
    now_epoch_s: i64,
) -> f64 {
    let Some(mins) = window_minutes.filter(|m| *m > 0) else {
        return 0.0;
    };
    if resets_at_epoch_s <= now_epoch_s {
        return 0.0;
    }
    let window_secs = mins.saturating_mul(60);
    let secs_left = resets_at_epoch_s.saturating_sub(now_epoch_s);
    if secs_left >= window_secs {
        return 0.0;
    }
    let elapsed_secs = window_secs.saturating_sub(secs_left).max(60);
    let elapsed_hours = (elapsed_secs as f64) / 3600.0;
    let rate = used_pct / elapsed_hours;
    if rate.is_finite() {
        rate.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

struct UsageRow<'a> {
    provider: &'a str,
    window_name: String,
    used_pct: f64,
    resets_at_epoch_s: i64,
    now_epoch_s: i64,
    burn_pct_per_hour: f64,
}

fn push_usage_row(
    usages: &mut Vec<ProviderWindowUsage>,
    summaries: &mut Vec<Value>,
    row: UsageRow<'_>,
) {
    let mut usage = ProviderWindowUsage::new(
        row.provider.to_owned(),
        row.window_name.clone(),
        row.used_pct,
        row.resets_at_epoch_s,
        row.now_epoch_s,
        row.burn_pct_per_hour,
    );
    usage.hard_stop_pct = DEFAULT_HARD_STOP_PCT;
    let hard_stopped = row.used_pct >= usage.effective_hard_stop_pct();
    summaries.push(json!({
        "provider": row.provider,
        "window": row.window_name,
        "usedPct": row.used_pct,
        "resetsAtEpochS": (row.resets_at_epoch_s > 0).then_some(row.resets_at_epoch_s),
        "burnPctPerHour": row.burn_pct_per_hour,
        "hardStopPct": DEFAULT_HARD_STOP_PCT,
        "hardStopped": hard_stopped,
    }));
    usages.push(usage);
}

/// Converts a `quota_hub_routes::Hub::read()` JSON snapshot into deterministic
/// `ProviderWindowUsage` entries and sanitized screen summaries.
///
/// Strictly enforces:
/// - `scope: null` (or absent) only; scoped sub-limits are dropped.
/// - `used_pct: null` (or missing/out-of-range) is skipped; unknown is never zero.
/// - Every window carries the `97.0%` hard-stop ceiling.
fn quota_hub_to_usages(
    hub_reading: Option<&Value>,
    now_epoch_s: i64,
) -> (bool, Vec<ProviderWindowUsage>, Vec<Value>) {
    let Some(root) = hub_reading else {
        return (false, Vec::new(), Vec::new());
    };
    if root.get("available").and_then(Value::as_bool) != Some(true) {
        return (false, Vec::new(), Vec::new());
    }
    let Some(providers) = root.get("providers").and_then(Value::as_array) else {
        return (false, Vec::new(), Vec::new());
    };

    let mut usages = Vec::new();
    let mut summaries = Vec::new();

    for provider_obj in providers.iter().take(MAX_PROVIDERS) {
        let Some(provider_name) = clean_label(provider_obj.get("provider")) else {
            continue;
        };

        let meters = provider_obj.get("meters").and_then(Value::as_array);
        let mut added_from_meters = false;

        if let Some(meter_list) = meters {
            for meter in meter_list.iter().take(MAX_METERS_PER_PROVIDER) {
                // Strictly accept only unscoped (`scope: null` or absent) meters.
                if !matches!(meter.get("scope"), None | Some(Value::Null)) {
                    continue;
                }
                // Unknown usage is never treated as zero.
                let Some(used_pct) = finite_pct(meter.get("used_pct")) else {
                    continue;
                };
                let window_minutes = meter
                    .get("window_minutes")
                    .and_then(Value::as_i64)
                    .filter(|m| *m > 0);
                let window_name = match window_minutes {
                    Some(m) => format!("{m}m"),
                    None => "default".to_owned(),
                };
                let resets_at_epoch_s = meter
                    .get("resets_at")
                    .and_then(Value::as_str)
                    .and_then(parse_rfc3339_epoch_s)
                    .unwrap_or(0);
                let burn = estimate_burn_pct_per_hour(
                    used_pct,
                    window_minutes,
                    resets_at_epoch_s,
                    now_epoch_s,
                );
                push_usage_row(
                    &mut usages,
                    &mut summaries,
                    UsageRow {
                        provider: &provider_name,
                        window_name,
                        used_pct,
                        resets_at_epoch_s,
                        now_epoch_s,
                        burn_pct_per_hour: burn,
                    },
                );
                added_from_meters = true;
            }
        }

        // Fall back to provider-level `used_pct` only when no meter list was supplied.
        let has_meters = meters.is_some_and(|m| !m.is_empty());
        if !added_from_meters && !has_meters {
            if let Some(used_pct) = finite_pct(provider_obj.get("used_pct")) {
                push_usage_row(
                    &mut usages,
                    &mut summaries,
                    UsageRow {
                        provider: &provider_name,
                        window_name: "default".to_owned(),
                        used_pct,
                        resets_at_epoch_s: 0,
                        now_epoch_s,
                        burn_pct_per_hour: 0.0,
                    },
                );
            }
        }
    }

    (true, usages, summaries)
}

fn strengths(code: f64, chat: f64, research: f64, writing: f64, ops: f64) -> BTreeMap<TaskKind, f64> {
    let mut map = BTreeMap::new();
    map.insert(TaskKind::Code, code);
    map.insert(TaskKind::Chat, chat);
    map.insert(TaskKind::Research, research);
    map.insert(TaskKind::Writing, writing);
    map.insert(TaskKind::Orchestrate, ops);
    map
}

/// Built-in local + cloud profile catalog (zero secrets, zero dollar costs, zero Diary data).
fn built_in_catalog() -> Vec<ModelProfile> {
    vec![
        ModelProfile {
            model_id: "local-fast-8b".to_owned(),
            provider: "local".to_owned(),
            is_local: true,
            param_billions: 8.0,
            strengths: strengths(0.62, 0.72, 0.60, 0.66, 0.68),
            supports_tools: true,
            requires_private_search_first: true,
        },
        ModelProfile {
            model_id: "local-coder-14b".to_owned(),
            provider: "local".to_owned(),
            is_local: true,
            param_billions: DEFAULT_SMALL_MODEL_MAX_PARAMS_B,
            strengths: strengths(0.78, 0.70, 0.68, 0.64, 0.70),
            supports_tools: true,
            requires_private_search_first: true,
        },
        ModelProfile {
            model_id: "cloud-anthropic-main".to_owned(),
            provider: "anthropic".to_owned(),
            is_local: false,
            param_billions: 0.0,
            strengths: strengths(0.95, 0.91, 0.92, 0.94, 0.90),
            supports_tools: true,
            requires_private_search_first: false,
        },
        ModelProfile {
            model_id: "cloud-openai-main".to_owned(),
            provider: "openai".to_owned(),
            is_local: false,
            param_billions: 0.0,
            strengths: strengths(0.94, 0.90, 0.93, 0.90, 0.92),
            supports_tools: true,
            requires_private_search_first: false,
        },
        ModelProfile {
            model_id: "cloud-google-main".to_owned(),
            provider: "google".to_owned(),
            is_local: false,
            param_billions: 0.0,
            strengths: strengths(0.90, 0.89, 0.94, 0.89, 0.88),
            supports_tools: true,
            requires_private_search_first: false,
        },
    ]
}

fn build_routing_request(params: QueryParams, now_epoch_s: i64) -> RoutingRequest {
    RoutingRequest {
        task_kind: params.task_kind,
        requires_privacy_local_only: params.privacy_local_only,
        diary_tainted: false,
        allow_cloud: !params.privacy_local_only,
        now_epoch_s,
        candidate_tools: CANDIDATE_TOOLS.iter().map(|t| (*t).to_owned()).collect(),
    }
}

fn small_model_profile_for_search_selection(
    decision: &RoutingDecision,
    catalog: &[ModelProfile],
) -> ModelProfile {
    if let Some(chosen_id) = decision.chosen_model_id.as_deref() {
        if let Some(found) = catalog.iter().find(|m| m.model_id == chosen_id) {
            let mut profile = found.clone();
            profile.supports_tools = true;
            profile.requires_private_search_first = true;
            return profile;
        }
    }
    ModelProfile {
        model_id: "local-search-selector".to_owned(),
        provider: "local".to_owned(),
        is_local: true,
        param_billions: DEFAULT_SMALL_MODEL_MAX_PARAMS_B,
        strengths: BTreeMap::new(),
        supports_tools: true,
        requires_private_search_first: true,
    }
}

fn build_response_json(
    params: QueryParams,
    hub_reading: Option<&Value>,
    now_epoch_ms: i64,
    catalog: &[ModelProfile],
) -> Value {
    let now_epoch_s = now_epoch_ms.div_euclid(1_000);
    let (quota_hub_available, usages, providers) = quota_hub_to_usages(hub_reading, now_epoch_s);
    let req = build_routing_request(params, now_epoch_s);
    let decision = route_deterministic(&req, catalog, &usages);

    let (selected_tools, search_first_enforced) = if params.search_first {
        let profile = small_model_profile_for_search_selection(&decision, catalog);
        let selection = select_tools_for_small_model(
            &profile,
            params.task_kind,
            &req.candidate_tools,
            SMALL_MODEL_CAP_USIZE,
        );
        (selection.selected_tools, selection.search_first_enforced)
    } else {
        (decision.selected_tools, decision.search_first_enforced)
    };

    json!({
        "enabled": true,
        "generatedAtMs": now_epoch_ms,
        "hardStopPct": DEFAULT_HARD_STOP_PCT,
        "resetCreditsPolicy": RESET_CREDITS_POLICY,
        "quotaHubAvailable": quota_hub_available,
        "providers": providers,
        "decision": {
            "chosenModelId": decision.chosen_model_id,
            "chosenProvider": decision.provider,
            "reasonCode": decision.reason_code,
            "pacingStatus": decision.pacing_status,
            "privacyWallActive": params.privacy_local_only,
            "searchFirstEnforced": search_first_enforced,
            "selectedTools": selected_tools,
            "candidates": decision.score_breakdown,
        }
    })
}

fn authorize_and_serve(
    enabled: bool,
    method: &Method,
    query: Option<&str>,
    auth_result: Result<Identity, identity::Rejection>,
    hub_reading: Option<&Value>,
    now_epoch_ms: i64,
    catalog: &[ModelProfile],
) -> Response<Body> {
    if !enabled {
        return reply::error(StatusCode::NOT_FOUND, "not found", true);
    }
    let id = match auth_result {
        Ok(id) => id,
        Err(rejection) => return rejection.into_response(),
    };
    if !is_admin_browser_session(&id) {
        return reply::error(
            StatusCode::FORBIDDEN,
            "Browser admin session required.",
            true,
        );
    }
    if method != Method::GET {
        return method_not_allowed();
    }
    let params = match parse_query(query) {
        Ok(params) => params,
        Err(message) => return reply::error(StatusCode::BAD_REQUEST, message, true),
    };
    let payload = build_response_json(params, hub_reading, now_epoch_ms, catalog);
    reply::json_text(StatusCode::OK, payload.to_string(), true)
}

pub async fn serve(app: &Arc<App>, req: Request<Body>, path: String) -> Response<Body> {
    if req.uri().path() != path {
        return identity::Rejection::BadUrl.into_response();
    }
    if !app.config.usage_router_api {
        return reply::error(StatusCode::NOT_FOUND, "not found", true);
    }
    let (parts, _) = req.into_parts();
    let creds = identity::creds_of(&parts);
    let layer = Arc::clone(&app.identity);
    let now = identity::now_ms();
    let gate_path = path.clone();
    let auth_result =
        match tokio::task::spawn_blocking(move || layer.gate_blocking(&creds, &gate_path, now))
            .await
        {
            Ok(res) => res,
            Err(_) => Err(identity::Rejection::Unavailable),
        };
    let method = parts.method.clone();
    let query = parts.uri.query();

    // Gate auth, method, and query validation BEFORE touching the quota hub.
    let id = match auth_result {
        Ok(id) => id,
        Err(rejection) => return rejection.into_response(),
    };
    if !is_admin_browser_session(&id) {
        return reply::error(
            StatusCode::FORBIDDEN,
            "Browser admin session required.",
            true,
        );
    }
    if method != Method::GET {
        return method_not_allowed();
    }
    if let Err(message) = parse_query(query) {
        return reply::error(StatusCode::BAD_REQUEST, message, true);
    }

    let hub_reading = match app.config.quota_hub.clone() {
        Some(hub) => Some(hub.read().await),
        None => None,
    };
    let catalog = built_in_catalog();
    authorize_and_serve(
        app.config.usage_router_api,
        &method,
        query,
        Ok(id),
        hub_reading.as_ref(),
        now,
        &catalog,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use server_auth::{PublicUser, Refusal};

    const NOW_MS: i64 = 1_800_000_000_000;

    fn admin_session() -> Identity {
        Identity {
            user: PublicUser {
                id: "admin-1".to_owned(),
                username: "admin".to_owned(),
                display_name: "Admin".to_owned(),
                role: Role::Admin,
                disabled: false,
                diary_enabled: false,
                onboarded: true,
            },
            account_role: Role::Admin,
            credential: Credential::Session {
                id_hash: "h".to_owned(),
                csrf_hash: "c".to_owned(),
                credential_epoch: Some(1),
            },
        }
    }

    fn member_session() -> Identity {
        Identity {
            user: PublicUser {
                role: Role::Member,
                ..admin_session().user
            },
            account_role: Role::Member,
            ..admin_session()
        }
    }

    fn device_token(client_name: &str) -> Identity {
        Identity {
            user: PublicUser {
                role: Role::Admin,
                ..admin_session().user
            },
            account_role: Role::Admin,
            credential: Credential::Device {
                grant_id: "g-1".to_owned(),
                client_name: client_name.to_owned(),
                expires_at: NOW_MS + 60_000,
            },
        }
    }

    fn legacy_token() -> Identity {
        Identity {
            credential: Credential::Legacy,
            ..admin_session()
        }
    }

    fn healthy_hub() -> Value {
        json!({
            "available": true,
            "providers": [
                {
                    "provider": "anthropic",
                    "used_pct": 12.0,
                    "meters": [
                        {
                            "window_minutes": 300,
                            "scope": null,
                            "used_pct": 12.0,
                            "resets_at": "2027-01-15T12:00:00Z"
                        }
                    ]
                },
                {
                    "provider": "openai",
                    "used_pct": 25.0,
                    "meters": [
                        {
                            "window_minutes": 300,
                            "scope": null,
                            "used_pct": 25.0,
                            "resets_at": "2027-01-15T12:00:00Z"
                        }
                    ]
                },
                {
                    "provider": "google",
                    "used_pct": 18.0,
                    "meters": [
                        {
                            "window_minutes": 300,
                            "scope": null,
                            "used_pct": 18.0,
                            "resets_at": "2027-01-15T12:00:00Z"
                        }
                    ]
                }
            ]
        })
    }

    async fn read_json_body(res: Response<Body>) -> (StatusCode, axum::http::HeaderMap, Value) {
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
        let json = serde_json::from_slice(&bytes).unwrap();
        (status, headers, json)
    }

    #[tokio::test]
    async fn off_by_default_returns_404_even_for_admin() {
        for raw in [None, Some(""), Some("0")] {
            let enabled = parse_switch(raw).unwrap();
            let res = authorize_and_serve(
                enabled,
                &Method::GET,
                None,
                Ok(admin_session()),
                Some(&healthy_hub()),
                NOW_MS,
                &built_in_catalog(),
            );
            let (status, headers, _body) = read_json_body(res).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "raw={raw:?}");
            assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
        }
        assert!(parse_switch(Some("1")).unwrap());
        for bad in ["true", "on", "2", " 1", "01", "false"] {
            assert!(parse_switch(Some(bad)).is_err(), "bad={bad:?}");
        }
    }

    #[tokio::test]
    async fn auth_and_method_walls_fail_closed() {
        let catalog = built_in_catalog();
        // Unauthenticated -> 401
        let res = authorize_and_serve(
            true,
            &Method::GET,
            None,
            Err(identity::Rejection::Refused(Refusal::Unauthorized)),
            Some(&healthy_hub()),
            NOW_MS,
            &catalog,
        );
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(res.headers().get(header::CACHE_CONTROL).unwrap(), "no-store");

        // Non-admin browser session -> 403
        let res = authorize_and_serve(
            true,
            &Method::GET,
            None,
            Ok(member_session()),
            Some(&healthy_hub()),
            NOW_MS,
            &catalog,
        );
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // Admin user.role but member account_role -> 403
        let mut mismatched = admin_session();
        mismatched.account_role = Role::Member;
        let res = authorize_and_serve(
            true,
            &Method::GET,
            None,
            Ok(mismatched),
            Some(&healthy_hub()),
            NOW_MS,
            &catalog,
        );
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // Disabled admin session -> 403
        let mut disabled = admin_session();
        disabled.user.disabled = true;
        let res = authorize_and_serve(
            true,
            &Method::GET,
            None,
            Ok(disabled),
            Some(&healthy_hub()),
            NOW_MS,
            &catalog,
        );
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // Non-session tokens -> 403
        for non_session in [
            device_token("phone-client"),
            device_token("service:ops:read"),
            legacy_token(),
        ] {
            let res = authorize_and_serve(
                true,
                &Method::GET,
                None,
                Ok(non_session),
                Some(&healthy_hub()),
                NOW_MS,
                &catalog,
            );
            assert_eq!(res.status(), StatusCode::FORBIDDEN);
        }

        // Wrong methods -> 405 with Allow: GET
        for method in [
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::PATCH,
            Method::HEAD,
        ] {
            let res = authorize_and_serve(
                true,
                &method,
                None,
                Ok(admin_session()),
                Some(&healthy_hub()),
                NOW_MS,
                &catalog,
            );
            assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED, "{method}");
            assert_eq!(res.headers().get(header::ALLOW).unwrap(), "GET");
            assert_eq!(res.headers().get(header::CACHE_CONTROL).unwrap(), "no-store");
        }
    }

    #[tokio::test]
    async fn invalid_query_params_return_400() {
        let catalog = built_in_catalog();
        for bad in [
            "foo=bar",
            "task=unknown",
            "privacy=public",
            "search=true",
            "task=code&task=chat",
            "privacy=private&privacy=standard",
            "search=1&search=0",
            "task=",
            "=code",
            "task=code&",
            "&task=code",
            "task=code%20",
            "task=code+x",
        ] {
            let res = authorize_and_serve(
                true,
                &Method::GET,
                Some(bad),
                Ok(admin_session()),
                Some(&healthy_hub()),
                NOW_MS,
                &catalog,
            );
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "bad={bad:?}");
            assert_eq!(res.headers().get(header::CACHE_CONTROL).unwrap(), "no-store");
        }
    }

    #[tokio::test]
    async fn admin_session_gets_deterministic_200_with_policy_headers() {
        let catalog = built_in_catalog();
        let hub = healthy_hub();
        let first = authorize_and_serve(
            true,
            &Method::GET,
            Some("task=code"),
            Ok(admin_session()),
            Some(&hub),
            NOW_MS,
            &catalog,
        );
        let second = authorize_and_serve(
            true,
            &Method::GET,
            Some("task=code"),
            Ok(admin_session()),
            Some(&hub),
            NOW_MS,
            &catalog,
        );
        let (status, headers, body1) = read_json_body(first).await;
        let (_status2, _headers2, body2) = read_json_body(second).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
        assert_eq!(
            headers.get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
            "nosniff"
        );
        assert_eq!(body1, body2);
        assert_eq!(body1["enabled"], true);
        assert_eq!(body1["generatedAtMs"], NOW_MS);
        assert_eq!(body1["hardStopPct"], 97.0);
        assert_eq!(body1["resetCreditsPolicy"], "never_spend");
        assert_eq!(body1["quotaHubAvailable"], true);
        assert_eq!(body1["decision"]["privacyWallActive"], false);
        assert!(body1["decision"]["chosenModelId"].is_string());
        assert!(body1["decision"]["candidates"].as_array().unwrap().len() == catalog.len());

        // Zero dollar costs and zero Diary/Novie/OpenCloud paths.
        let serialized = body1.to_string().to_ascii_lowercase();
        for forbidden in ["$", "cost", "price", "usd", "diary", "novie", "opencloud"] {
            assert!(!serialized.contains(forbidden), "leaked {forbidden:?}");
        }

        // All allowlisted task values succeed.
        for task in ["code", "chat", "research", "writing", "ops"] {
            let res = authorize_and_serve(
                true,
                &Method::GET,
                Some(&format!("task={task}")),
                Ok(admin_session()),
                Some(&hub),
                NOW_MS,
                &catalog,
            );
            assert_eq!(res.status(), StatusCode::OK, "task={task}");
        }
    }

    #[tokio::test]
    async fn privacy_private_forces_local_only_wall() {
        let catalog = built_in_catalog();
        let res = authorize_and_serve(
            true,
            &Method::GET,
            Some("task=code&privacy=private"),
            Ok(admin_session()),
            Some(&healthy_hub()),
            NOW_MS,
            &catalog,
        );
        let (status, _headers, body) = read_json_body(res).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["decision"]["privacyWallActive"], true);
        assert_eq!(body["decision"]["chosenProvider"], "local");
        let chosen = body["decision"]["chosenModelId"].as_str().unwrap();
        assert!(chosen.starts_with("local-"), "chosen={chosen}");
        for cand in body["decision"]["candidates"].as_array().unwrap() {
            if cand["is_local"] == false {
                assert_eq!(cand["eligible"], false);
                assert_eq!(cand["rejected_reason"], "privacy_local_only");
            }
        }
    }

    #[tokio::test]
    async fn provider_at_or_above_97_pct_is_hard_stopped() {
        let catalog = built_in_catalog();
        let hub = json!({
            "available": true,
            "providers": [
                {
                    "provider": "anthropic",
                    "used_pct": 97.0,
                    "meters": [
                        {
                            "window_minutes": 300,
                            "scope": null,
                            "used_pct": 97.0,
                            "resets_at": "2027-01-15T12:00:00Z"
                        }
                    ]
                },
                {
                    "provider": "openai",
                    "used_pct": 98.5,
                    "meters": [
                        {
                            "window_minutes": 300,
                            "scope": null,
                            "used_pct": 98.5,
                            "resets_at": "2027-01-15T12:00:00Z"
                        }
                    ]
                },
                {
                    "provider": "google",
                    "used_pct": 15.0,
                    "meters": [
                        {
                            "window_minutes": 300,
                            "scope": null,
                            "used_pct": 15.0,
                            "resets_at": "2027-01-15T12:00:00Z"
                        }
                    ]
                }
            ]
        });
        let res = authorize_and_serve(
            true,
            &Method::GET,
            Some("task=code&privacy=standard"),
            Ok(admin_session()),
            Some(&hub),
            NOW_MS,
            &catalog,
        );
        let (status, _headers, body) = read_json_body(res).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["decision"]["chosenProvider"], "google");
        for cand in body["decision"]["candidates"].as_array().unwrap() {
            let prov = cand["provider"].as_str().unwrap();
            if prov == "anthropic" || prov == "openai" {
                assert_eq!(cand["eligible"], false);
                assert_eq!(cand["rejected_reason"], "quota_hard_stop");
                assert_eq!(cand["pacing_status"], "hard_stopped");
            }
        }
        let providers = body["providers"].as_array().unwrap();
        assert!(providers
            .iter()
            .any(|p| p["provider"] == "anthropic" && p["hardStopped"] == true));
        assert!(providers
            .iter()
            .any(|p| p["provider"] == "openai" && p["hardStopped"] == true));
    }

    #[tokio::test]
    async fn search_1_enforces_private_search_first_and_small_model_tool_cap() {
        let catalog = built_in_catalog();
        for query in ["task=code&search=1", "task=research&privacy=private&search=1"] {
            let res = authorize_and_serve(
                true,
                &Method::GET,
                Some(query),
                Ok(admin_session()),
                Some(&healthy_hub()),
                NOW_MS,
                &catalog,
            );
            let (status, _headers, body) = read_json_body(res).await;
            assert_eq!(status, StatusCode::OK, "query={query}");
            assert_eq!(body["decision"]["searchFirstEnforced"], true, "query={query}");
            let tools = body["decision"]["selectedTools"].as_array().unwrap();
            assert!(!tools.is_empty() && tools.len() <= DEFAULT_SMALL_MODEL_TOOL_CAP);
            assert_eq!(tools[0], "local_search");
            assert!(!tools.iter().any(|t| t == "web_search"));
        }
    }

    #[test]
    fn quota_hub_filters_to_scope_null_and_skips_unknown_used_pct() {
        let hub = json!({
            "available": true,
            "providers": [
                {
                    "provider": "anthropic",
                    "used_pct": 10.0,
                    "meters": [
                        {
                            "window_minutes": 300,
                            "scope": "opus-only",
                            "used_pct": 99.0
                        },
                        {
                            "window_minutes": 300,
                            "scope": null,
                            "used_pct": null
                        },
                        {
                            "window_minutes": 60,
                            "scope": null,
                            "used_pct": 42.5
                        }
                    ]
                }
            ]
        });
        let (avail, usages, summaries) = quota_hub_to_usages(Some(&hub), NOW_MS / 1_000);
        assert!(avail);
        assert_eq!(usages.len(), 1);
        assert_eq!(summaries.len(), 1);
        assert_eq!(usages[0].window_name, "60m");
        assert!((usages[0].used_pct - 42.5).abs() < f64::EPSILON);

        let (avail_none, usages_none, summaries_none) = quota_hub_to_usages(None, NOW_MS / 1_000);
        assert!(!avail_none);
        assert!(usages_none.is_empty());
        assert!(summaries_none.is_empty());
    }

    #[tokio::test]
    async fn unavailable_quota_hub_still_returns_200_with_local_model() {
        let res = authorize_and_serve(
            true,
            &Method::GET,
            Some("task=code"),
            Ok(admin_session()),
            None,
            NOW_MS,
            &built_in_catalog(),
        );
        let (status, _headers, body) = read_json_body(res).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["quotaHubAvailable"], false);
        assert_eq!(body["decision"]["chosenProvider"], "local");
        assert_eq!(body["providers"].as_array().unwrap().len(), 0);
    }
}
