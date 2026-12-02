//! Admin-only provider discovery (`POST /api/providers/discover`, behind `aiProviders`).
//!
//! Probes each registered machine's driver-table default ports (`GET /v1/models`) through the
//! shared probe (`provider_test_routes::probe_with`: no redirects, no proxy, reply cap), strictly
//! restricted to loopback, RFC1918, and link-local addresses. Hostnames are resolved before
//! connecting, every resolved IP must be in an allowed range, and the probe connects directly to
//! the checked IP to prevent DNS rebinding between check and connect.

use crate::provider_drivers::DRIVERS;
use crate::provider_routes;
use crate::provider_status::extract_models;
use crate::provider_test_routes::{probe_with, Probe};
use crate::App;
use js_json::JValue;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const CONCURRENCY: usize = 8;
const PER_TARGET_DEADLINE: Duration = Duration::from_secs(2);
const OVERALL_CAP: Duration = Duration::from_secs(10);

const METADATA_V4: Ipv4Addr = Ipv4Addr::new(169, 254, 169, 254);
const METADATA_V6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254);

fn is_allowed_ipv4(v4: Ipv4Addr) -> bool {
    if v4 == METADATA_V4 {
        return false;
    }
    v4.is_loopback() || v4.is_private() || v4.is_link_local()
}

pub fn is_allowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_allowed_ipv4(v4),
        IpAddr::V6(v6) => {
            if v6 == METADATA_V6 {
                return false;
            }
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_allowed_ipv4(v4);
            }
            v6.is_loopback() || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

async fn resolve_domain_inner(data_dir: &Path, domain: &str) -> Vec<IpAddr> {
    #[cfg(debug_assertions)]
    {
        let delay = provider_routes::hooks::DISCOVER_RESOLVER_DELAY
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|(d, _)| d == data_dir)
            .map(|(_, dur)| *dur);
        if let Some(dur) = delay {
            tokio::time::sleep(dur).await;
        }
        let guard = provider_routes::hooks::DISCOVER_RESOLVER
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some((_, entries)) = guard.iter().find(|(d, _)| d == data_dir) {
            if let Some((_, ips)) = entries.iter().find(|(h, _)| h.eq_ignore_ascii_case(domain)) {
                return ips.clone();
            }
        }
    }
    let _ = data_dir;
    match tokio::net::lookup_host((domain, 0u16)).await {
        Ok(addrs) => addrs.map(|a| a.ip()).collect(),
        Err(_) => Vec::new(),
    }
}

async fn resolve_domain(data_dir: &Path, domain: &str) -> Vec<IpAddr> {
    tokio::time::timeout(PER_TARGET_DEADLINE, resolve_domain_inner(data_dir, domain))
        .await
        .unwrap_or_default()
}

fn discover_ports(data_dir: &Path) -> Vec<(&'static str, u16)> {
    #[cfg(debug_assertions)]
    {
        let guard = provider_routes::hooks::DISCOVER_PORTS
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some((_, ports)) = guard.iter().find(|(d, _)| d == data_dir) {
            return ports.clone();
        }
    }
    let _ = data_dir;
    DRIVERS
        .iter()
        .filter_map(|d| d.default_port.map(|p| (d.id, p)))
        .collect()
}

struct TargetHost {
    machine_id: String,
    address: String,
    scheme: String,
    host_str: String,
    domain_to_pin: Option<String>,
    checked_ip: IpAddr,
}

async fn validate_machine(
    data_dir: &Path,
    machine_id: String,
    address: String,
) -> Option<TargetHost> {
    let parsed = url::Url::parse(&address).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some_and(|p| !p.is_empty()) {
        return None;
    }
    let (host_str, domain_to_pin, checked_ip) = match parsed.host()? {
        url::Host::Ipv4(v4) => {
            let ip = IpAddr::V4(v4);
            if !is_allowed_ip(ip) {
                return None;
            }
            (v4.to_string(), None, ip)
        }
        url::Host::Ipv6(v6) => {
            let ip = IpAddr::V6(v6);
            if !is_allowed_ip(ip) {
                return None;
            }
            (format!("[{v6}]"), None, ip)
        }
        url::Host::Domain(domain) => {
            let ips = resolve_domain(data_dir, domain).await;
            let first = ips.first().copied()?;
            if !ips.iter().all(|ip| is_allowed_ip(*ip)) {
                return None;
            }
            (domain.to_owned(), Some(domain.to_owned()), first)
        }
    };
    Some(TargetHost {
        machine_id,
        address,
        scheme: parsed.scheme().to_owned(),
        host_str,
        domain_to_pin,
        checked_ip,
    })
}

pub async fn discover(app: &Arc<App>, data_dir: PathBuf) -> JValue {
    let app_clone = Arc::clone(app);
    let machines = tokio::task::spawn_blocking(move || {
        let state = provider_routes::read_machines_state(&app_clone);
        let mut out: Vec<(String, String)> = state
            .get("machines")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let id = m["id"].as_str()?.to_owned();
                let addr = m["address"].as_str()?.to_owned();
                Some((id, addr))
            })
            .collect();
        let host_id = crate::inference_machines::HostIdentity::from_env(
            &|k| std::env::var(k).ok(),
            None,
            HashMap::new(),
        );
        if host_id.merged_added_machine_id(&state).is_none() {
            if let (Some(engine_addr), _) = host_id.resolved_engine_target() {
                out.push(("engine".to_owned(), engine_addr));
            }
        }
        out
    })
    .await
    .unwrap_or_default();

    let ports = discover_ports(&data_dir);
    if machines.is_empty() || ports.is_empty() {
        return JValue::Arr(Vec::new());
    }

    let deadline = tokio::time::Instant::now() + OVERALL_CAP;
    let sem = Arc::new(Semaphore::new(CONCURRENCY));

    let mut val_set = JoinSet::new();
    for (machine_id, address) in machines {
        let sem = Arc::clone(&sem);
        let dir = data_dir.clone();
        val_set.spawn(async move {
            let Ok(_permit) = sem.acquire().await else {
                return None;
            };
            validate_machine(&dir, machine_id, address).await
        });
    }

    let mut targets = Vec::new();
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                val_set.abort_all();
                break;
            }
            next = val_set.join_next() => {
                match next {
                    Some(Ok(Some(t))) => targets.push(t),
                    Some(_) => {}
                    None => break,
                }
            }
        }
    }
    if targets.is_empty() {
        return JValue::Arr(Vec::new());
    }

    let mut set = JoinSet::new();
    for target in targets {
        let target = Arc::new(target);
        for &(driver_guess, port) in &ports {
            let sem = Arc::clone(&sem);
            let target = Arc::clone(&target);
            set.spawn(async move {
                let Ok(_permit) = sem.acquire().await else {
                    return None;
                };
                let url = format!("{}://{}:{}/v1/models", target.scheme, target.host_str, port);
                let pinned = target
                    .domain_to_pin
                    .as_deref()
                    .map(|h| (h, SocketAddr::new(target.checked_ip, port)));
                match probe_with(&url, "", PER_TARGET_DEADLINE, pinned).await {
                    Probe::Reply { ok: true, body, .. } => {
                        let models = extract_models(&body, false)
                            .into_iter()
                            .map(|m| {
                                JValue::obj([
                                    ("id", JValue::Str(m.id)),
                                    ("kind", JValue::Str(m.kind.into())),
                                ])
                            })
                            .collect();
                        Some(JValue::obj([
                            ("machineId", JValue::Str(target.machine_id.clone())),
                            ("address", JValue::Str(target.address.clone())),
                            ("port", JValue::Num(f64::from(port))),
                            ("driverGuess", JValue::Str(driver_guess.into())),
                            ("models", JValue::Arr(models)),
                        ]))
                    }
                    _ => None,
                }
            });
        }
    }

    let mut found = Vec::new();
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                set.abort_all();
                break;
            }
            next = set.join_next() => {
                match next {
                    Some(Ok(Some(item))) => found.push(item),
                    Some(_) => {}
                    None => break,
                }
            }
        }
    }
    JValue::Arr(found)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn allowed_ip_checks_loopback_rfc1918_and_link_local_only() {
        assert!(is_allowed_ip(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))));
        assert!(is_allowed_ip(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5))));
        assert!(is_allowed_ip(IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1))));
        assert!(is_allowed_ip(IpAddr::V4(Ipv4Addr::new(172, 31, 255, 254))));
        assert!(is_allowed_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20))));
        assert!(is_allowed_ip(IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1))));
        assert!(is_allowed_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(is_allowed_ip(IpAddr::V6("fe80::1".parse().unwrap())));
        assert!(is_allowed_ip(IpAddr::V6(
            "::ffff:10.0.0.1".parse().unwrap()
        )));

        assert!(!is_allowed_ip(IpAddr::V4(Ipv4Addr::UNSPECIFIED)));
        assert!(!is_allowed_ip(IpAddr::V6(Ipv6Addr::UNSPECIFIED)));
        assert!(!is_allowed_ip(IpAddr::V4(Ipv4Addr::BROADCAST)));
        assert!(!is_allowed_ip(IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1))));
        assert!(!is_allowed_ip(IpAddr::V6("ff02::1".parse().unwrap())));
        assert!(!is_allowed_ip(IpAddr::V4(Ipv4Addr::new(
            169, 254, 169, 254
        ))));
        assert!(!is_allowed_ip(IpAddr::V6("fd00:ec2::254".parse().unwrap())));
        assert!(!is_allowed_ip(IpAddr::V6(
            "::ffff:169.254.169.254".parse().unwrap()
        )));
        assert!(!is_allowed_ip(IpAddr::V6(
            "::ffff:8.8.8.8".parse().unwrap()
        )));
        assert!(!is_allowed_ip(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))));
        assert!(!is_allowed_ip(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))));
        assert!(!is_allowed_ip(IpAddr::V4(Ipv4Addr::new(172, 32, 0, 1))));
        assert!(!is_allowed_ip(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))));
        assert!(!is_allowed_ip(IpAddr::V6("2001:db8::1".parse().unwrap())));
    }
}
