//! Native `GET /api/stats` (M6, sbstndalton/noevia#1650): the engine statistics every open page
//! polls (crates/server-stats). Node's session gate first (signed out 401; any signed-in member or
//! admin is answered, as in Node), then the shared answer: concurrent polls share one engine read,
//! and it is kept for 2 s after it lands (routes/models.cjs `statsRead`). Only GET is owned
//! (routes.toml); every other method, a trailing-slash path and every request without
//! NOEVIA_RUST_AUTH=1 go to Node (its old switch NOEVIA_RUST_STATS is retired, #1071).
//!
//! A write Node would let through to its model routes (any method but GET/HEAD under
//! `/api/models`, `/api/model-manager`, `/api/auto-roles`, past the session and CSRF gate) drops
//! the shared answer before it is proxied, as Node's handler drops its own before the write runs;
//! a request the gate refuses drops nothing, so a signed-out client cannot force engine reads.
//! Those gate reads are bounded too ([`INVALIDATION_PERMITS`]); past the bound the drop is skipped,
//! which costs at most one answer up to [`STATS_TTL`] old, never an engine read.
//!
//! A request with no credential at all (no `cowork_session` cookie, no Authorization header) gets
//! Node's 401 before it takes a gate permit, so signed-out polls can neither see 503 nor use up the
//! permits signed-in polls need.
//!
//! HEAD stays Node's on purpose (sbstndalton/noevia#1654): nothing in the app sends it, Node's gate
//! refuses it signed out, and owning it would add a second contract for no caller.
//!
//! The engine address is configuration (config.rs); nothing from the request reaches it.
//!
//! Host figures (sbstndalton/noevia#3417): the llama.cpp router reports no CPU, GPU or memory use,
//! so for that kind `cpuPercent`, `gpuPercent`, `vramGb` and `memoryGb` come from the model
//! manager's backend sampler (`MODEL_LOADER_URL` `GET /api/v1/backends`, the read the budget watch
//! already makes), restricted to the main engine containers ([`host_from_backends`]). That read is
//! bounded ([`HOST_TIMEOUT`]) and shared for [`HOST_TTL`], so the polls of every open page cost the
//! model manager one read per [`HOST_TTL`]; without a model manager, or when it does not answer in
//! time, the four fields are `null` as before.
use crate::{identity, reply, App};
use axum::{
    body::Body,
    http::{Method, Request, Response, StatusCode},
    response::IntoResponse,
};
use js_json::JValue;
use server_stats::compose::Host;
use server_stats::{Engine, Reply, SharedRead, STATS_TTL};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// How long one model manager reading of the host figures is shared.
pub const HOST_TTL: Duration = Duration::from_secs(10);
/// The longest an answer waits for the host figures (the engine read runs alongside).
pub const HOST_TIMEOUT: Duration = Duration::from_millis(1500);

const ROUTE: &str = "/api/stats";

/// Identity checks (blocking SQLite reads) in flight at once; a poll past that is refused with
/// 503 rather than queued (every open page polls every 2-3 s and simply asks again).
const GATE_PERMITS: usize = 32;

/// Gate reads in flight at once for model and role writes (see the module documentation).
pub const INVALIDATION_PERMITS: usize = 4;

pub struct StatsLayer {
    engine: Arc<Engine>,
    read: SharedRead<Arc<Reply>>,
    gate: Arc<Semaphore>,
    invalidation_gate: Arc<Semaphore>,
    /// How many times the shared answer was dropped (tests read it through [`Self::drops`]).
    drops: std::sync::atomic::AtomicU64,
    /// Where the llama.cpp kind's host figures come from (sbstndalton/noevia#3417).
    host: Option<Arc<HostSource>>,
}

/// The model manager and which of its backends are the main engine.
struct HostSource {
    loader: crate::model_manager_scan::Loader,
    containers: Vec<String>,
    read: SharedRead<Host>,
}

impl HostSource {
    async fn read(self: Arc<Self>) -> Host {
        let me = Arc::clone(&self);
        self.read
            .get(move || async move {
                match tokio::time::timeout(HOST_TIMEOUT, me.loader.backends()).await {
                    Ok(Some(backends)) => host_from_backends(&backends, &me.containers),
                    _ => Host::default(),
                }
            })
            .await
            .unwrap_or_default()
    }
}

fn finite(v: &JValue) -> Option<f64> {
    v.as_num().filter(|n| n.is_finite())
}

/// The host figures from a model manager `/api/v1/backends` list (sbstndalton/noevia#3417). Only the
/// main engine's backends count: the ones `INFERENCE_ENGINE_CONTAINER` names, else the `llama`
/// container naming rule (the budget watch's `is_engine_container`), and only those whose sample
/// succeeded (`stats.ok`). CPU percent and memory are the containers' own (summed over them); GPU
/// busy percent and GPU memory (VRAM plus the shared GTT an integrated GPU loads models into) are
/// device-wide readings that every container on the device repeats, so the largest is taken, and
/// only from a GPU sample the manager marks `measured`. A figure nothing reported stays `None`.
pub fn host_from_backends(backends: &[JValue], containers: &[String]) -> Host {
    let mut host = Host::default();
    let add = |slot: &mut Option<f64>, v: Option<f64>| {
        if let Some(v) = v {
            *slot = Some(slot.unwrap_or(0.0) + v);
        }
    };
    let max = |slot: &mut Option<f64>, v: Option<f64>| {
        if let Some(v) = v {
            *slot = Some(slot.map_or(v, |s| s.max(v)));
        }
    };
    for b in backends {
        let name = b.get("name").as_str().unwrap_or_default();
        let stats = b.get("stats");
        if name.is_empty()
            || stats.get("ok").as_bool() != Some(true)
            || !crate::model_maint::budget_watch::is_engine_container(name, containers)
        {
            continue;
        }
        let container = stats.get("container");
        add(&mut host.cpu_percent, finite(container.get("cpu_pct")));
        add(&mut host.memory_gb, finite(container.get("mem_used_gb")));
        let gpu = stats.get("gpu");
        if gpu.get("measured").as_bool() == Some(true) {
            max(&mut host.gpu_percent, finite(gpu.get("util_pct")));
            let vram = finite(gpu.get("vram_used_gb"));
            let shared = finite(gpu.get("shared_used_gb"));
            let used = match (vram, shared) {
                (None, None) => None,
                (v, s) => Some(v.unwrap_or(0.0) + s.unwrap_or(0.0)),
            };
            max(&mut host.vram_gb, used);
        }
    }
    let round2 = |v: Option<f64>| v.map(|n| (n * 100.0).round() / 100.0);
    Host {
        cpu_percent: round2(host.cpu_percent),
        gpu_percent: round2(host.gpu_percent),
        vram_gb: round2(host.vram_gb),
        memory_gb: round2(host.memory_gb),
    }
}

impl StatsLayer {
    pub fn new(engine: Arc<Engine>) -> Self {
        StatsLayer {
            engine,
            read: SharedRead::new(STATS_TTL),
            gate: Arc::new(Semaphore::new(GATE_PERMITS)),
            invalidation_gate: Arc::new(Semaphore::new(INVALIDATION_PERMITS)),
            drops: std::sync::atomic::AtomicU64::new(0),
            host: None,
        }
    }

    /// The llama.cpp kind's host figures come from this model manager (none configured: they stay
    /// `null`), from the backends `containers` names (empty: the naming rule).
    #[must_use]
    pub fn with_host(
        mut self,
        loader: crate::model_manager_scan::Loader,
        containers: Vec<String>,
    ) -> Self {
        self.host = loader.configured().then(|| {
            Arc::new(HostSource {
                loader,
                containers,
                read: SharedRead::new(HOST_TTL),
            })
        });
        self
    }

    /// The shared answer (or a fresh one when there is none in flight or still fresh).
    pub async fn answer(&self) -> Option<Arc<Reply>> {
        let engine = Arc::clone(&self.engine);
        let host = self.host.clone();
        self.read
            .get(move || async move {
                Arc::new(
                    engine
                        .read_with_host(async move {
                            match host {
                                Some(h) => h.read().await,
                                None => Host::default(),
                            }
                        })
                        .await,
                )
            })
            .await
    }

    /// Drops the shared answer.
    pub fn clear(&self) {
        self.drops.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.read.clear();
    }

    /// How many times the shared answer has been dropped: lets tests tell a drop from the TTL
    /// running out on a slow runner (sbstndalton/noevia#1970).
    #[doc(hidden)]
    pub fn drops(&self) -> u64 {
        self.drops.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Takes every gate permit (poll and invalidation) until the returned guards drop: what a
    /// burst of slow identity reads looks like, for tests.
    #[doc(hidden)]
    pub fn hold_every_permit(&self) -> Vec<tokio::sync::OwnedSemaphorePermit> {
        [&self.gate, &self.invalidation_gate]
            .into_iter()
            .filter_map(|g| {
                let n = u32::try_from(g.available_permits()).ok()?;
                Arc::clone(g).try_acquire_many_owned(n).ok()
            })
            .collect()
    }
}

fn busy() -> Response<Body> {
    reply::error(
        StatusCode::SERVICE_UNAVAILABLE,
        "Engine statistics are busy. Try again shortly.",
        true,
    )
}

pub async fn serve(
    app: &Arc<App>,
    conn: crate::serve::Conn,
    req: Request<Body>,
    path: String,
) -> Response<Body> {
    let Some(stats) = app.stats.as_ref().map(Arc::clone) else {
        return app.proxy.forward(conn.peer, req).await;
    };
    // Node matches the exact pathname only; routes.toml matching also accepts a trailing slash.
    if path != ROUTE || req.method() != Method::GET {
        return app.proxy.forward(conn.peer, req).await;
    }
    let (parts, _body) = req.into_parts();
    let creds = identity::creds_of(&parts);
    if app.identity.authenticator().is_some() && !server_auth::request::could_authenticate(&creds) {
        return identity::Rejection::Refused(server_auth::Refusal::Unauthorized).into_response();
    }
    let Ok(permit) = Arc::clone(&stats.gate).try_acquire_owned() else {
        return busy();
    };
    let layer = Arc::clone(&app.identity);
    let now = identity::now_ms();
    let gated = tokio::task::spawn_blocking(move || {
        let _p = permit;
        layer.gate_blocking(&creds, ROUTE, now)
    })
    .await;
    match gated {
        Ok(Ok(_identity)) => {}
        Ok(Err(r)) => return r.into_response(),
        Err(_) => return identity::Rejection::Unavailable.into_response(),
    }
    match stats.answer().await {
        Some(r) => reply::json_text(
            StatusCode::from_u16(r.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            r.body.clone(),
            true,
        ),
        None => reply::error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error", true),
    }
}

/// A model or role write the shared answer may have to be dropped for: Node drops it only for a
/// write its gate lets through (see the module documentation), so [`Invalidation::run`] runs the
/// same gate first.
pub struct Invalidation {
    stats: Arc<StatsLayer>,
    creds: server_auth::Creds,
    path: String,
}

/// Called for every request before it is dispatched (synchronously, so no borrow of the request is
/// held across an await).
pub fn invalidation(app: &App, req: &Request<Body>, whatwg: Option<&str>) -> Option<Invalidation> {
    let stats = app.stats.as_ref()?;
    let path = whatwg?;
    if !server_stats::write_invalidates(req.method().as_str(), path) {
        return None;
    }
    Some(Invalidation {
        stats: Arc::clone(stats),
        creds: server_auth::Creds::from_headers(
            req.method().as_str(),
            req.headers()
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_bytes())),
        ),
        path: path.to_string(),
    })
}

impl Invalidation {
    pub async fn run(self, app: &Arc<App>) {
        if !server_auth::request::could_authenticate(&self.creds) {
            return;
        }
        let Ok(permit) = Arc::clone(&self.stats.invalidation_gate).try_acquire_owned() else {
            return;
        };
        let layer = Arc::clone(&app.identity);
        let (creds, path) = (self.creds, self.path);
        let now = identity::now_ms();
        let passed = tokio::task::spawn_blocking(move || {
            let _p = permit;
            layer.gate_blocking(&creds, &path, now)
        })
        .await
        .is_ok_and(|r| r.is_ok());
        if passed {
            self.stats.clear();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use js_json::wtf16;

    fn backends(text: &str) -> Vec<JValue> {
        match wtf16::parse(text).unwrap() {
            JValue::Arr(items) => items,
            _ => panic!("not an array"),
        }
    }

    /// sbstndalton/noevia#3417: the engine containers' figures, from a synthetic backends list.
    #[test]
    fn host_figures_come_from_the_engine_backends_only() {
        let list = backends(
            r#"[
            {"name":"syn-llama-1","stats":{"ok":true,"gpu":{"measured":true,"util_pct":37,"vram_used_gb":0.5,"shared_used_gb":11.25},"container":{"cpu_pct":140.5,"mem_used_gb":3.5}}},
            {"name":"syn-llama-2","stats":{"ok":true,"gpu":{"measured":true,"util_pct":12,"vram_used_gb":0.5,"shared_used_gb":11.25},"container":{"cpu_pct":2,"mem_used_gb":0.25}}},
            {"name":"syn-embed-1","stats":{"ok":true,"gpu":{"measured":true,"util_pct":99,"vram_used_gb":40},"container":{"cpu_pct":300,"mem_used_gb":30}}},
            {"name":"syn-llama-3","stats":{"ok":false,"error":"x","gpu":null,"container":null}},
            {"stats":{"ok":true,"container":{"cpu_pct":1000}}}
        ]"#,
        );
        let host = host_from_backends(&list, &[]);
        assert_eq!(
            host,
            Host {
                cpu_percent: Some(142.5),
                gpu_percent: Some(37.0),
                vram_gb: Some(11.75),
                memory_gb: Some(3.75),
            }
        );
        // A configured name list replaces the naming rule.
        let only = host_from_backends(&list, &["syn-llama-2".to_owned()]);
        assert_eq!(only.cpu_percent, Some(2.0));
        assert_eq!(only.memory_gb, Some(0.25));
    }

    #[test]
    fn an_unmeasured_gpu_and_missing_figures_stay_null() {
        // The manager marks a GPU it could not read (no sysfs profile) measured:false with zeros.
        let list = backends(
            r#"[{"name":"llama","stats":{"ok":true,"gpu":{"measured":false,"util_pct":0,"vram_used_gb":0},"container":{"cpu_pct":5.5,"mem_used_gb":"3"}}}]"#,
        );
        assert_eq!(
            host_from_backends(&list, &[]),
            Host {
                cpu_percent: Some(5.5),
                gpu_percent: None,
                vram_gb: None,
                memory_gb: None,
            }
        );
        assert_eq!(host_from_backends(&[], &[]), Host::default());
        assert_eq!(
            host_from_backends(
                &backends(
                    r#"[{"name":"cowork-model-loader-1","stats":{"ok":true,"container":{"cpu_pct":9}}}]"#
                ),
                &[]
            ),
            Host::default(),
            "only engine containers count"
        );
    }
}
