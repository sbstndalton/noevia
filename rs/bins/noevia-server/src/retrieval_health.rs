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
//!   profile is `degraded`; an answer is `available`, anything else `degraded`. A finding is kept for
//!   the target it was made against, never shown for another one. While model maintenance holds the
//!   shared engine nothing is probed: the last finding for this same target stands, and with none
//!   the answer is `degraded`, since availability is never reported without a probe (noevia#3256;
//!   Node's `retrievalStatus` answers `available` there). A held answer is not cached, so the first
//!   ask after maintenance probes.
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
    /// The last probe's finding, when it was made and for which target.
    cache: Mutex<Option<Finding>>,
    /// One live probe at a time; the others wait for its finding.
    probing: tokio::sync::Mutex<()>,
}

/// One probe's finding (noevia#3256: keyed by the target it was made against).
#[derive(Clone, Debug)]
struct Finding {
    word: &'static str,
    at: Instant,
    target: String,
}

/// What identifies a probe's target: its address, model and profile.
fn target_key(t: &Target) -> String {
    format!(
        "{}\n{}\n{}",
        t.base_url.as_deref().unwrap_or(""),
        t.model,
        t.profile
    )
}

/// The cached finding for `key` while it is younger than `ttl`.
fn fresh(cache: &Option<Finding>, key: &str, ttl: Duration) -> Option<&'static str> {
    cache
        .as_ref()
        .filter(|f| f.target == key && f.at.elapsed() < ttl)
        .map(|f| f.word)
}

/// While maintenance holds the shared engine (noevia#3256): the last real finding for this same
/// target, however old, or `degraded` when this target was never probed.
fn held_word(cache: &Option<Finding>, key: &str) -> &'static str {
    cache
        .as_ref()
        .filter(|f| f.target == key)
        .map_or("degraded", |f| f.word)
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
    let key = target_key(&target);
    if let Some(word) = fresh(&lock(&st.cache), &key, ttl) {
        return (true, word);
    }
    let _one = st.probing.lock().await;
    if let Some(word) = fresh(&lock(&st.cache), &key, ttl) {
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
    if held {
        // Nothing was probed: never `available` on no evidence, and nothing is cached.
        return (true, held_word(&lock(&st.cache), &key));
    }
    let word = if probe(&target, timeout, &env).await {
        "available"
    } else {
        "degraded"
    };
    *lock(&st.cache) = Some(Finding {
        word,
        at: Instant::now(),
        target: key,
    });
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
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{clamp_int, fresh, held_word, target_key, Finding};
    use embedding_worker::Target;
    use std::time::{Duration, Instant};

    fn target(base_url: Option<&str>, model: &str) -> Target {
        Target {
            profile: "nomic-v1.5".into(),
            model: model.into(),
            base_url: base_url.map(str::to_string),
        }
    }

    /// noevia#3256: a held engine is never reported available without a probe, and a finding is
    /// never shown for another target.
    #[test]
    fn the_held_branch_never_claims_available_without_a_probe() {
        let shared = target_key(&target(None, "qa-embed"));
        let other = target_key(&target(None, "qa-other"));
        let dedicated = target_key(&target(Some("http://qa-embed.invalid"), "qa-embed"));
        assert_ne!(shared, other);
        assert_ne!(shared, dedicated);
        // Never probed: degraded, not available.
        assert_eq!(held_word(&None, &shared), "degraded");
        let found = |word: &'static str, key: &str, age: u64| Finding {
            word,
            at: Instant::now()
                .checked_sub(Duration::from_secs(age))
                .unwrap(),
            target: key.to_string(),
        };
        // The last real finding for this target stands, however old.
        assert_eq!(
            held_word(&Some(found("available", &shared, 120)), &shared),
            "available"
        );
        assert_eq!(
            held_word(&Some(found("degraded", &shared, 1)), &shared),
            "degraded"
        );
        // Another target's finding is not this one's.
        assert_eq!(
            held_word(&Some(found("available", &other, 1)), &shared),
            "degraded"
        );
    }

    #[test]
    fn the_cache_is_keyed_by_target_and_expires() {
        let key = target_key(&target(None, "qa-embed"));
        let other = target_key(&target(None, "qa-other"));
        let ttl = Duration::from_secs(45);
        let found = |key: &str, age: u64| {
            Some(Finding {
                word: "available",
                at: Instant::now()
                    .checked_sub(Duration::from_secs(age))
                    .unwrap(),
                target: key.to_string(),
            })
        };
        assert_eq!(fresh(&found(&key, 1), &key, ttl), Some("available"));
        assert_eq!(fresh(&found(&key, 1), &other, ttl), None);
        assert_eq!(fresh(&found(&key, 60), &key, ttl), None);
        assert_eq!(fresh(&None, &key, ttl), None);
    }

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
