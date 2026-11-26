//! Retrieval status for a front that runs without Node (`NOEVIA_FRONT_ONLY=1`, noevia#2988).
//!
//! Beside Node, `GET /api/health` reads `ragAvailable` and `retrieval` from `rag-status.json`, which
//! Node publishes (core `rust-health.cjs`, `rag.cjs` `retrievalStatus`). With Node stopped that file
//! goes stale and health says `ragAvailable: false, retrieval: "unavailable"` although the embedder
//! answers. A front-only front computes the same two values itself, with Node's rules:
//! - `ragAvailable`: the native index dependency loads (sqlite-vec), as `!loadDeps().broken`;
//! - `unavailable` without it, `off` when the model manager runs the embedding service, it is not known
//!   to be enabled and the active target embeds on it (`embeddingOff`);
//! - else one bounded probe of the active target, cached for `RETRIEVAL_PROBE_TTL_MS` (45 s) and shared by
//!   concurrent askers: a dedicated address gets one synthetic embedding request (a fixed string, never
//!   project or chat text), the shared engine a `/v1/models` listing that must name the model; an unknown
//!   profile is `degraded`; an answer is `available`, anything else `degraded`. While model maintenance
//!   holds the engine nothing is probed and the last finding stands (`available` before the first).
//!
//! Node-on behaviour is untouched: this is used only when `front_only` is set.

use crate::App;
use embedding_worker::{http::Http, runtime, Target};
use project_retrieval::policy::{current_snapshot, embedding_off, observe, Observation};
use prompt_framing::embedding_input::{self, Kind, Profile};
use prompt_framing::js::units;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The fixed probe text (`RETRIEVAL_PROBE_TEXT`).
const PROBE_TEXT: &str = "noevia health probe";

#[derive(Default)]
pub struct State {
    /// The embedding service as last seen in the worker's status file (`embedding-service.cjs` `last`).
    observed: Mutex<Option<Observation>>,
    /// The last probe's finding and when it was made.
    cache: Mutex<Option<(&'static str, Instant)>>,
    /// One live probe at a time; the others wait for its finding.
    probing: tokio::sync::Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match m.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// `clampInt(v, dflt, lo, hi)`: `parseInt`, else the default, then clamped.
fn clamp_int(v: Option<&str>, dflt: u64, lo: u64, hi: u64) -> u64 {
    let digits: String = v
        .map(str::trim_start)
        .unwrap_or_default()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse::<u64>().map_or(dflt, |n| n.clamp(lo, hi))
}

/// `(ragAvailable, retrieval)` for this front, from its own files and one bounded probe.
pub async fn status(app: &Arc<App>) -> (bool, &'static str) {
    let Some(data_dir) = app.config.data_dir.clone() else {
        return (false, "unavailable");
    };
    let st = &app.retrieval_health;
    let env = |k: &str| std::env::var(k).ok();
    let vec_ok =
        tokio::task::spawn_blocking(|| embedding_worker::sqlite_vec_loader::register().is_ok())
            .await
            .unwrap_or(false);
    if !vec_ok {
        return (false, "unavailable");
    }
    let start = app.config.start_id.clone().unwrap_or_default();
    let seed = runtime::seed(env).unwrap_or_else(|_| runtime::invalid_seed());
    let dir = data_dir.clone();
    let disk = tokio::task::spawn_blocking(move || {
        let status = std::fs::read(dir.join("embedding-worker-status.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
        (runtime::load_config(&dir, &seed), status)
    })
    .await;
    let Ok((config, status)) = disk else {
        return (true, "degraded");
    };
    let now_ms = crate::identity::now_ms() as f64;
    let last = {
        let snapshot = status
            .as_ref()
            .and_then(|s| current_snapshot(s, &start, now_ms));
        let mut observed = lock(&st.observed);
        *observed = observe(observed.take(), snapshot, now_ms);
        observed.clone()
    };
    // A damaged saved configuration names no usable target: the probe cannot find an embedder.
    let Ok(config) = config else {
        return (true, "degraded");
    };
    let target = config.active;
    let service_url = env("EMBEDDING_SERVICE_URL");
    if embedding_off(
        last.as_ref(),
        now_ms,
        service_url.as_deref(),
        target.base_url.as_deref(),
    ) {
        return (true, "off");
    }
    let ttl = Duration::from_millis(clamp_int(
        env("RETRIEVAL_PROBE_TTL_MS").as_deref(),
        45_000,
        200,
        300_000,
    ));
    let fresh = |c: &Option<(&'static str, Instant)>| {
        c.filter(|(_, at)| at.elapsed() < ttl).map(|(word, _)| word)
    };
    if let Some(word) = fresh(&lock(&st.cache)) {
        return (true, word);
    }
    let _one = st.probing.lock().await;
    if let Some(word) = fresh(&lock(&st.cache)) {
        return (true, word);
    }
    let timeout = Duration::from_millis(clamp_int(
        env("RETRIEVAL_PROBE_TIMEOUT_MS").as_deref(),
        2500,
        200,
        5000,
    ));
    let held =
        target.base_url.as_deref().is_none_or(str::is_empty) && app.config.maint.maintenance_held();
    let word = if held {
        // Nothing was probed: keep the last finding, or assume available until one runs.
        lock(&st.cache).map_or("available", |(word, _)| word)
    } else if probe(&target, timeout, &env).await {
        "available"
    } else {
        "degraded"
    };
    *lock(&st.cache) = Some((word, Instant::now()));
    (true, word)
}

/// `probeEmbeddingEndpoint` without the maintenance gate: whether the target answers.
async fn probe(target: &Target, timeout: Duration, env: &impl Fn(&str) -> Option<String>) -> bool {
    let Ok(profile) = Profile::try_from(target.profile.as_str()) else {
        return false;
    };
    let nonempty = |k: &str| env(k).filter(|s| !s.is_empty());
    let inference = nonempty("INFERENCE_BASE_URL")
        .or_else(|| nonempty("LEMONADE_BASE_URL"))
        .unwrap_or_else(|| "http://host.docker.internal:11434".into());
    let key = nonempty("INFERENCE_API_KEY")
        .or_else(|| nonempty("LEMONADE_API_KEY"))
        .filter(|k| k != "local");
    let Ok(http) = Http::new("", None, &inference, key) else {
        return false;
    };
    let work = async {
        if target.base_url.as_deref().is_some_and(|b| !b.is_empty()) {
            let framed = embedding_input::frame(profile, Kind::Query, &units(PROBE_TEXT), None);
            http.embed_query(target, &framed).await.is_ok()
        } else {
            http.served(target)
                .await
                .is_ok_and(|ids| ids.contains(&target.model))
        }
    };
    tokio::time::timeout(timeout, work).await.unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::clamp_int;

    #[test]
    fn clamp_int_is_parse_int_then_clamp() {
        assert_eq!(clamp_int(None, 45_000, 200, 300_000), 45_000);
        assert_eq!(clamp_int(Some("abc"), 7, 1, 9), 7);
        assert_eq!(clamp_int(Some(" 12x"), 7, 1, 9), 9);
        assert_eq!(clamp_int(Some("0"), 7, 1, 9), 1);
        assert_eq!(clamp_int(Some("5"), 7, 1, 9), 5);
        assert_eq!(clamp_int(Some(""), 7, 1, 9), 7);
    }
}
