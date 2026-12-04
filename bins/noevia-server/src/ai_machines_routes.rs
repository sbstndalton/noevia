//! `GET /api/ai/machines` (plan 2026-12-02 §7.4, behind `aiProviders`): the machines' names for any
//! signed-in account, `{machines: [{id, name, roles: ["web" | "engine"]}]}`, so a member's AI pane
//! can say where a provider runs. `/api/models/machines` stays administrators-only.
//!
//! Names only, never addresses: each machine is built field by field from the registry
//! (`inference:machines`) and the deployment's host identity, and a name that reads as an address
//! (an IP, `host:port`, a URL) is replaced by a neutral one. The ids are the ones the provider rows'
//! `machineId` uses: `web`, the engine host (`engine`, or the added machine merged with it), and
//! every added machine.
//!
//! `aiProviders` off: `404 not found` for everyone; signed out: 401; any method but GET: 405.

use crate::inference_machines::{self as registry, HostIdentity};
use crate::{identity, reply, App};
use axum::body::Body;
use axum::http::{Method, Request, Response, StatusCode};
use axum::response::IntoResponse;
use serde_json::{json, Value};
use std::sync::Arc;

pub const PATH: &str = "/api/ai/machines";

fn answer(status: u16, body: &Value) -> Response<Body> {
    reply::json(
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        body,
        true,
    )
}

/// A display name that is not an address, or none.
pub(crate) fn plain_name(raw: &str) -> Option<String> {
    let name = registry::sanitize_hostname(raw)?;
    let addressy = name.contains("://")
        || name.parse::<std::net::IpAddr>().is_ok()
        || name.parse::<std::net::SocketAddr>().is_ok()
        || name
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::Ipv6Addr>()
            .is_ok()
        || name
            .rsplit_once(':')
            .is_some_and(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
    (!addressy).then_some(name)
}

/// The member view of the machines, from the registry state and the host identity.
pub(crate) fn machines_view(state: &Value, id: &HostIdentity) -> Value {
    let web_name = state
        .get("webName")
        .and_then(Value::as_str)
        .and_then(plain_name)
        .or_else(|| plain_name(&id.web_name))
        .unwrap_or_else(|| "Web server".to_owned());
    let mut machines = vec![json!({"id": "web", "name": web_name, "roles": ["web"]})];
    if id.merged_added_machine_id(state).is_none() {
        let name = id
            .engine_name_env
            .as_deref()
            .and_then(plain_name)
            .unwrap_or_else(|| "Engine".to_owned());
        machines.push(json!({"id": "engine", "name": name, "roles": ["engine"]}));
    }
    for m in state["machines"].as_array().into_iter().flatten() {
        let Some(mid) = m["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let name = m["name"]
            .as_str()
            .and_then(plain_name)
            .unwrap_or_else(|| "Machine".to_owned());
        machines.push(json!({"id": mid, "name": name, "roles": ["engine"]}));
    }
    json!({ "machines": machines })
}

pub async fn serve(app: &Arc<App>, req: Request<Body>) -> Response<Body> {
    if !app.config.ai_providers {
        return answer(404, &json!({"error": "not found"}));
    }
    let method = req.method().clone();
    let (parts, _body) = req.into_parts();
    let creds = identity::creds_of(&parts);
    let layer = Arc::clone(&app.identity);
    let now = identity::now_ms();
    match tokio::task::spawn_blocking(move || layer.gate_blocking(&creds, PATH, now)).await {
        Ok(Ok(_)) => {}
        Ok(Err(rejection)) => return rejection.into_response(),
        Err(_) => return identity::Rejection::Unavailable.into_response(),
    }
    if method != Method::GET && method != Method::HEAD {
        let mut res = answer(405, &json!({"error": "Method not allowed"}));
        res.headers_mut().insert(
            axum::http::header::ALLOW,
            axum::http::HeaderValue::from_static("GET"),
        );
        return res;
    }
    let app_clone = Arc::clone(app);
    let body = tokio::task::spawn_blocking(move || {
        let state = crate::provider_routes::read_machines_state(&app_clone);
        let env = |k: &str| {
            app_clone
                .config
                .host_identity_env
                .get(k)
                .or_else(|| std::env::var(k).ok())
        };
        let id = HostIdentity::from_env(&env, None, std::collections::HashMap::new());
        machines_view(&state, &id)
    })
    .await;
    match body {
        Ok(b) => answer(200, &b),
        Err(_) => answer(500, &json!({"error": "Internal error"})),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_reads_as_an_address_is_not_a_name() {
        assert_eq!(plain_name("MS02").as_deref(), Some("MS02"));
        assert_eq!(plain_name("daserver.lan").as_deref(), Some("daserver.lan"));
        for addr in [
            "10.69.0.133",
            "10.69.0.133:18000",
            "http://10.0.0.1",
            "fe80::1",
            "[::1]:80",
            "engine.lan:8080",
        ] {
            assert_eq!(plain_name(addr), None, "{addr}");
        }
    }

    #[test]
    fn the_view_holds_ids_names_and_roles_only() {
        let state = json!({"machines": [
            {"id": "ms02", "name": "MS02", "address": "http://10.69.0.133:18000"},
            {"id": "box", "name": "10.0.0.9", "address": "http://10.0.0.9"}
        ]});
        let id = HostIdentity {
            web_name: "daserver".into(),
            engine_address_env: Some("http://10.69.0.133:18000".into()),
            ..HostIdentity::default()
        };
        let v = machines_view(&state, &id);
        let text = v.to_string();
        assert!(
            !text.contains("10.69.0.133") && !text.contains("10.0.0.9"),
            "{text}"
        );
        assert_eq!(
            v,
            json!({"machines": [
                {"id": "web", "name": "daserver", "roles": ["web"]},
                {"id": "ms02", "name": "MS02", "roles": ["engine"]},
                {"id": "box", "name": "Machine", "roles": ["engine"]}
            ]})
        );
    }
}
