//! Admin-only provider discovery (`POST /api/providers/discover`, behind `aiProviders`).
//!
//! Probes each registered machine's driver-table default ports (`GET /v1/models`) through the
//! shared probe ([`crate::provider_probe`]) as registered-machine addresses: loopback, RFC1918,
//! carrier-grade NAT and IPv6 ULA only, never link-local (cloud metadata) or a public address.
//! Each machine's name is resolved and every address it gives is checked once
//! ([`provider_probe::check_target`], 2 s); every port is then probed with the connection pinned
//! to those checked addresses (2 s each, at most 8 at a time, 10 s for the whole scan).

use crate::provider_drivers::DRIVERS;
use crate::provider_probe::{self, Probe, Scope, Target};
use crate::provider_status::extract_models;
use crate::App;
use js_json::JValue;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::Instant;

const CONCURRENCY: usize = 8;
const PER_TARGET_DEADLINE: Duration = Duration::from_secs(2);
const OVERALL_CAP: Duration = Duration::from_secs(10);

fn discover_ports(data_dir: &Path) -> Vec<(&'static str, u16)> {
    #[cfg(debug_assertions)]
    {
        let guard = crate::provider_routes::hooks::DISCOVER_PORTS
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

struct Machine {
    machine_id: String,
    address: String,
    target: Target,
}

/// A registered machine's scheme and host, checked by the shared probe's policy.
async fn check_machine(app: &Arc<App>, machine_id: String, address: String) -> Option<Machine> {
    let parsed = url::Url::parse(&address).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    let base = format!("{}://{}", parsed.scheme(), parsed.host_str()?);
    let url = provider_probe::models_url(&base)?;
    let deadline = Instant::now() + PER_TARGET_DEADLINE;
    let target = provider_probe::check_target(app, url, Scope::RegisteredMachine, deadline)
        .await
        .ok()?;
    Some(Machine {
        machine_id,
        address,
        target,
    })
}

pub async fn discover(app: &Arc<App>, data_dir: PathBuf) -> JValue {
    let reg = Arc::clone(app);
    let machines = tokio::task::spawn_blocking(move || provider_probe::registered_machines(&reg))
        .await
        .unwrap_or_default();

    let ports = discover_ports(&data_dir);
    if machines.is_empty() || ports.is_empty() {
        return JValue::Arr(Vec::new());
    }

    let deadline = Instant::now() + OVERALL_CAP;
    let sem = Arc::new(Semaphore::new(CONCURRENCY));

    let mut val_set = JoinSet::new();
    for (machine_id, address) in machines {
        let sem = Arc::clone(&sem);
        let app = Arc::clone(app);
        val_set.spawn(async move {
            let Ok(_permit) = sem.acquire().await else {
                return None;
            };
            check_machine(&app, machine_id, address).await
        });
    }

    let mut checked = Vec::new();
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                val_set.abort_all();
                break;
            }
            next = val_set.join_next() => {
                match next {
                    Some(Ok(Some(m))) => checked.push(m),
                    Some(_) => {}
                    None => break,
                }
            }
        }
    }
    if checked.is_empty() {
        return JValue::Arr(Vec::new());
    }

    let mut set = JoinSet::new();
    for machine in checked {
        let machine = Arc::new(machine);
        for &(driver_guess, port) in &ports {
            let sem = Arc::clone(&sem);
            let machine = Arc::clone(&machine);
            set.spawn(async move {
                let Ok(_permit) = sem.acquire().await else {
                    return None;
                };
                let target = machine.target.on_port(port);
                let until = Instant::now() + PER_TARGET_DEADLINE;
                match provider_probe::fetch_models(&target, "", until).await {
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
                            ("machineId", JValue::Str(machine.machine_id.clone())),
                            ("address", JValue::Str(machine.address.clone())),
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
