//! Native read-only model facts (`NOEVIA_RUST_MODEL_FACTS=1`, default OFF; sbstndalton/noevia#3247
//! Models slice A).
//!
//! When enabled, the Rust front answers three read-only model facts families natively without
//! calling Node's loopback bridges:
//! - `/internal/preset-read/facts` (`GET /api/models/preset`) via [`crate::model_sizing::read_presets`]
//! - `/internal/idle-unload-read/facts` (`GET /api/models/idle-unload`) via
//!   [`crate::model_maint::reload::Guard::router_text`] and [`global_idle_seconds`]
//! - `/internal/models/facts` `{want:'installed'}` (`GET /api/models/installed`, `sizing`,
//!   `delete`, `prune-missing`, `load`, `sidecar_names`) via
//!   [`crate::auto_roles_routes::sidecar_names_native`], `${MODEL_LOADER_URL}/api/v1/backends`,
//!   and the front's folder scan (`app.model_scan_cache` / `app.config.model_manager_scan`).
//!
//! When unset, empty or `0` (default), every route uses Node's `/internal/*` bridge byte-identically.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use js_json::JValue;

use crate::model_sizing::{read_presets, Presets, Thrown};
use crate::App;

/// Strict opt-in switch: `1` enables native read-only model facts; unset, empty or `0` keeps the
/// Core bridges; any other value refuses startup without echoing the raw value.
pub const SWITCH: &str = "NOEVIA_RUST_MODEL_FACTS";

/// Startup line printed once when `NOEVIA_RUST_MODEL_FACTS=1` (no secrets).
pub const STARTUP_LOG: &str =
    "noevia-server: Rust owns read-only model facts (NOEVIA_RUST_MODEL_FACTS=1)";

/// Bounded wait for a fresh folder scan (`models.cjs` `folderScanFiles` 8 s timeout).
const SCAN_WAIT: Duration = Duration::from_secs(8);
/// Core `embedding-service.cjs` `STALE_MS`.
const EMBED_STALE_MS: f64 = 15_000.0;
/// Core `embedding-service.cjs` `INTENT_PENDING_MS`.
const EMBED_INTENT_PENDING_MS: f64 = 120_000.0;
/// Core `embedding-service.cjs` `INTENT_MAX_BYTES`.
const EMBED_INTENT_MAX_BYTES: u64 = 65_536;

/// Native view of the managed embedding service status (`embedding-service.cjs` `status()`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddingServiceStatus {
    pub managed: bool,
    pub enabled: bool,
    pub stale: bool,
    pub loaded: Vec<String>,
}

fn intent_pending(data_dir: &std::path::Path, start_id: &str, now_ms: f64) -> bool {
    if start_id.is_empty() {
        return false;
    }
    let path = data_dir.join(crate::embedding_admin_routes::INTENT_FILE);
    let Ok(meta) = std::fs::metadata(&path) else {
        return false;
    };
    if meta.len() > EMBED_INTENT_MAX_BYTES {
        return false;
    }
    let Ok(bytes) = std::fs::read(&path) else {
        return false;
    };
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    let proto_ok = val.get("protocol").and_then(|v| v.as_str())
        == Some(crate::embedding_admin_routes::INTENT_PROTOCOL);
    let start_ok = val.get("start").and_then(|v| v.as_str()) == Some(start_id);
    let at = val.get("at").and_then(|v| v.as_f64());
    let done = val.get("done").and_then(|v| v.as_bool());
    let models_ok = val.get("models").is_some_and(|v| v.is_array());
    match (proto_ok && start_ok && models_ok, at, done) {
        (true, Some(at), Some(false)) => {
            at.is_finite() && at <= now_ms + 1000.0 && now_ms - at <= EMBED_INTENT_PENDING_MS
        }
        _ => false,
    }
}

/// Pure parser for an embedding service status body (`embedding-worker-status.json`'s `service`
/// object or `GET /api/v1/embedding-service` response).
pub fn parse_embedding_service_body(
    service: &serde_json::Value,
    stale: bool,
) -> Option<EmbeddingServiceStatus> {
    if service.get("managed").and_then(|v| v.as_bool()) != Some(true) {
        return None;
    }
    let enabled = service.get("enabled").and_then(|v| v.as_bool()) != Some(false);
    let body_stale = service.get("stale").and_then(|v| v.as_bool()) == Some(true);
    let loaded = service
        .get("running")
        .and_then(|r| r.get("loaded"))
        .and_then(|l| l.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some(EmbeddingServiceStatus {
        managed: true,
        enabled,
        stale: stale || body_stale,
        loaded,
    })
}

/// Native reader for the managed embedding service status (models.cjs:203-209, #1795 fix, and
/// `rust-model-assignments-facts.cjs`).
///
/// Prefers the background worker's `embedding-worker-status.json` snapshot when present for this
/// process start; falls back to a bounded `GET ${MODEL_LOADER_URL}/api/v1/embedding-service` when
/// no worker snapshot is present.
pub(crate) async fn embedding_service_status(app: &App) -> Option<EmbeddingServiceStatus> {
    let data_dir = app.config.data_dir.clone();
    let start_id = app.config.start_id.clone().unwrap_or_default();
    let now_ms = crate::identity::now_ms() as f64;
    // #3280: Core's `embedding-service.cjs` marks status stale while a settings mutation is in
    // flight (`!!mutations || intentPending`). Core refuses `/api/embedding` unconditionally
    // (`rust-embedding-admin.cjs`), so all live service mutations run in Rust's
    // `embedding_admin_routes.rs` (which increments `mutations` AND writes `done: false` to
    // `embedding-service-intent.json` before the PUT). Check both signals here.
    let in_flight = app.embedding_admin.mutation_in_flight();

    let (disk_status, pending) = if let Some(dir) = data_dir {
        let start = start_id.clone();
        tokio::task::spawn_blocking(move || {
            let pending = in_flight || intent_pending(&dir, &start, now_ms);
            let snap_status = if !start.is_empty() {
                std::fs::read(dir.join("embedding-worker-status.json"))
                    .ok()
                    .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                    .and_then(|val| {
                        // #3278: if a worker snapshot for this process start exists, obey its
                        // 15 s STALE_MS ceiling directly instead of falling back to model-loader
                        // HTTP when the worker stops updating (matches embedding-service.cjs).
                        let proto_ok = val.get("protocol").and_then(|v| v.as_str())
                            == Some(project_retrieval::policy::SNAPSHOT_PROTOCOL);
                        let start_ok = val.get("start").and_then(|v| v.as_str()) == Some(&start);
                        if !proto_ok || !start_ok {
                            return None;
                        }
                        let file_at = val.get("at").and_then(|v| v.as_f64())?;
                        let service = val.get("service")?;
                        let service_at = val.get("serviceAt").and_then(|v| v.as_f64())?;
                        if !file_at.is_finite()
                            || file_at > now_ms
                            || !service_at.is_finite()
                            || service_at > now_ms
                        {
                            return None;
                        }
                        let stale = (now_ms - file_at) > EMBED_STALE_MS
                            || (now_ms - service_at) > EMBED_STALE_MS
                            || pending;
                        parse_embedding_service_body(service, stale)
                    })
            } else {
                None
            };
            (snap_status, pending)
        })
        .await
        .unwrap_or((None, in_flight))
    } else {
        (None, in_flight)
    };

    if let Some(st) = disk_status {
        return Some(st);
    }

    if app.config.model_manager_scan.configured() {
        if let Some(body) = app.config.model_manager_scan.embedding_service().await {
            if let Some(encoded) = js_json::wtf16::stringify(&body) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&encoded) {
                    return parse_embedding_service_body(&val, pending);
                }
            }
        }
    }
    None
}

/// Strict opt-in parser for [`SWITCH`]: unset, empty or `0` is off; `1` is on; any other value
/// refuses startup without echoing the invalid value.
pub fn parse_switch(raw: Option<&str>) -> Result<bool, String> {
    match raw {
        None | Some("") | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(format!("{SWITCH} must be unset, 0 or 1")),
    }
}

/// Core `rust-preset-read-bridge.cjs` `readFault`: maps a `read_presets` error to its wire kind.
fn preset_fault_kind(err: &Thrown) -> &'static str {
    if err.status == Some(409) && err.message == "Preset path must be a regular file" {
        "nonregular"
    } else if err.status == Some(409)
        && err.message == "Duplicate preset sections require operator repair"
    {
        "duplicate"
    } else if err.status == Some(413) && err.message == "Preset file exceeds the editor limit" {
        "oversized"
    } else {
        "read-failed"
    }
}

fn options_obj(entries: &[(&'static str, String)]) -> JValue {
    JValue::Obj(
        entries
            .iter()
            .map(|(k, v)| ((*k).to_owned(), JValue::Str(v.clone())))
            .collect(),
    )
}

/// Native equivalent of `POST /internal/preset-read/facts {model}` (`rust-preset-read-bridge.cjs`).
/// Returns the same `{ kind, ... }` JSON object consumed by [`crate::preset_read_routes::serve`].
pub(crate) async fn preset_facts(app: &App, model: &str) -> JValue {
    if app.config.sizing.kind() != server_stats::Kind::LlamaCpp {
        return JValue::obj([("kind", JValue::Str("unavailable".into()))]);
    }
    let Some(path) = app.config.sizing.presets_path().map(ToOwned::to_owned) else {
        return JValue::obj([("kind", JValue::Str("unconfigured".into()))]);
    };
    let model = model.to_owned();
    let read = tokio::task::spawn_blocking(move || read_presets(&path)).await;
    let presets = match read {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => {
            return JValue::obj([("kind", JValue::Str(preset_fault_kind(&e).into()))]);
        }
        Err(_) => return JValue::obj([("kind", JValue::Str("read-failed".into()))]),
    };
    let section = presets.span(&model);
    let exists = section.is_some();
    let options = section.map_or_else(|| JValue::Obj(Vec::new()), |(_, _, o)| options_obj(o));
    let defaults = presets
        .span("*")
        .map_or_else(|| JValue::Obj(Vec::new()), |(_, _, o)| options_obj(o));
    let fields = JValue::Arr(
        Presets::field_names()
            .into_iter()
            .map(|name| JValue::Str(name.to_owned()))
            .collect(),
    );
    JValue::obj([
        ("kind", JValue::Str("preset".into())),
        ("revision", JValue::Str(presets.revision)),
        ("exists", JValue::Bool(exists)),
        ("options", options),
        ("defaults", defaults),
        ("fields", fields),
    ])
}

/// Pure parser matching core `idle-unload-setting.cjs` `globalIdleSeconds(text)`:
/// reads `sleep-idle-seconds` (with optional leading `-` or `--`) in the `[*]` section.
/// Missing key => `Some(0)` (Never); non-integer value => `None`.
pub fn global_idle_seconds(text: &str) -> Option<u64> {
    let mut in_global = false;
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = raw.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_global = trimmed == "[*]";
            continue;
        }
        if !in_global {
            continue;
        }
        let Some((lhs, rhs)) = raw.split_once('=') else {
            continue;
        };
        let key = lhs.trim();
        let key = key
            .strip_prefix("--")
            .or_else(|| key.strip_prefix('-'))
            .unwrap_or(key);
        if key != "sleep-idle-seconds" {
            continue;
        }
        let value = rhs.trim();
        if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
            return value.parse::<u64>().ok();
        }
        return None;
    }
    Some(0)
}

/// Native equivalent of `POST /internal/idle-unload-read/facts` (`rust-idle-unload-read-facts.cjs`
/// + `llamacpp-manager.cjs` `presetsInRouter` + `idle-unload-setting.cjs` `effectiveSeconds`).
pub(crate) async fn effective_idle_seconds(app: &App) -> Option<f64> {
    if app.config.sizing.kind() != server_stats::Kind::LlamaCpp {
        return None;
    }
    let router = app.config.maint.router.as_ref()?;
    let reply = router.models(None).await.ok()?;
    if !reply.ok {
        return None;
    }
    let raw = reply.body?.get("data")?.as_array()?.clone();
    let maint = Arc::clone(&app.config.maint);
    let text = tokio::task::spawn_blocking(move || maint.guard.router_text(&raw))
        .await
        .ok()??;
    let secs = global_idle_seconds(&text)?;
    // JSON safe non-negative integer check (matches Number.isInteger(seconds) && seconds >= 0).
    (secs < (1u64 << 53)).then_some(secs as f64)
}

/// Native equivalent of `model_state_routes::sidecar_names` (`/internal/models/facts`
/// `{want:'installed', ids:[], scan:false}`). Fails closed (`None`) if `data_dir` or SQLite
/// reranker settings cannot be read.
pub(crate) fn sidecar_names(app: &App) -> Option<HashSet<String>> {
    let data_dir = app.config.data_dir.as_deref()?;
    crate::auto_roles_routes::sidecar_names_native(app, data_dir).ok()
}

/// Extract loaded model IDs from `${MODEL_LOADER_URL}/api/v1/backends` response rows, matching
/// core `models.cjs` `sidecarLoadedAmong`.
pub fn sidecar_loaded_from_backends(backends: &[JValue]) -> HashSet<String> {
    let mut loaded = HashSet::new();
    for b in backends {
        if b.get("status").as_str() != Some("running") {
            continue;
        }
        let Some(raw) = b.get("loaded_model").as_str() else {
            continue;
        };
        for part in raw.split(',') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                loaded.insert(trimmed.to_owned());
            }
        }
    }
    loaded
}

/// Project a raw folder-scan entry to the 4 fields `installedFacts` exposes (`modelId`, `sections`,
/// `bytes`, `shape`), matching `models.cjs` `installedFacts`.
fn project_scan_entry(entry: &JValue) -> JValue {
    let mut pairs = Vec::with_capacity(4);
    for key in ["modelId", "sections", "bytes", "shape"] {
        let v = entry.get(key);
        if !matches!(v, JValue::Undefined) {
            pairs.push((key.to_owned(), v.clone()));
        }
    }
    JValue::Obj(pairs)
}

/// Native equivalent of `POST /internal/models/facts {want:'installed', ids, scan, firstLoaded}`
/// (`rust-model-facts.cjs` + `models.cjs` `installedFacts`).
/// A fresh folder scan, unless the scan cache was cleared while it ran (a delete or a preset write
/// bumps the generation, #796): then the rows may describe files that are gone, so there is no scan
/// (noevia#2386; Core's `folderScanFiles` does the same).
async fn fenced_fresh_scan(
    cache: &crate::model_manager_scan::ScanCache,
    scan: impl std::future::Future<Output = Option<Vec<JValue>>>,
) -> Option<Vec<JValue>> {
    let generation = cache.generation();
    let items = scan.await?;
    (cache.generation() == generation).then_some(items)
}

pub(crate) async fn installed_facts(app: &App, ids: &[String], need_scan: bool) -> Option<JValue> {
    let sidecars = sidecar_names(app)?;
    let mut sidecar_loaded = HashSet::new();
    let any_sidecar = ids.iter().any(|id| sidecars.contains(id.trim()));
    if any_sidecar && app.config.model_manager_scan.configured() {
        if let Some(backends) = app.config.model_manager_scan.backends().await {
            sidecar_loaded.extend(sidecar_loaded_from_backends(&backends));
        }
    }
    // #1795 / #3262: the managed embedding service reports its own loaded model aliases; include
    // them when running and fresh so embedding cards never show "Unloaded" while the service runs.
    if let Some(st) = embedding_service_status(app).await {
        if st.managed && !st.stale && st.enabled {
            sidecar_loaded.extend(st.loaded);
        }
    }

    let scan_val =
        if need_scan {
            // Use the front's in-process scan cache when populated, else perform one bounded fresh scan.
            let cached = app.model_scan_cache.snapshot().hit.and_then(|(_, body)| {
                match body.get("models") {
                    JValue::Arr(items) if !items.is_empty() => Some(items.clone()),
                    _ => None,
                }
            });
            let files = match cached {
                Some(items) => Some(items),
                None if app.config.model_manager_scan.configured() => {
                    tokio::time::timeout(
                        SCAN_WAIT,
                        fenced_fresh_scan(
                            &app.model_scan_cache,
                            app.config.model_manager_scan.fresh_scan(),
                        ),
                    )
                    .await
                    .ok()
                    .flatten()
                    .filter(|items| !items.is_empty())
                }
                None => None,
            };
            match files {
                Some(items) => JValue::Arr(items.iter().map(project_scan_entry).collect()),
                None => JValue::Null,
            }
        } else {
            JValue::Null
        };

    let mut sidecar_names_vec: Vec<String> = sidecars.into_iter().collect();
    sidecar_names_vec.sort();
    let mut sidecar_loaded_vec: Vec<String> = sidecar_loaded.into_iter().collect();
    sidecar_loaded_vec.sort();

    Some(JValue::obj([
        (
            "sidecarNames",
            JValue::Arr(sidecar_names_vec.into_iter().map(JValue::Str).collect()),
        ),
        (
            "sidecarLoaded",
            JValue::Arr(sidecar_loaded_vec.into_iter().map(JValue::Str).collect()),
        ),
        ("scan", scan_val),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_scan_that_a_cache_clear_overtook_is_not_returned() {
        // noevia#2386: the clear lands while the scan is in flight.
        let cache = crate::model_manager_scan::ScanCache::default();
        let rows = || Some(vec![JValue::Str("deleted-model".into())]);
        let overtaken = fenced_fresh_scan(&cache, async {
            cache.clear();
            rows()
        })
        .await;
        assert_eq!(overtaken, None);
        // Nothing overtook it: returned as before.
        assert_eq!(fenced_fresh_scan(&cache, async { rows() }).await, rows());
        // A failed scan stays a failed scan.
        assert_eq!(fenced_fresh_scan(&cache, async { None }).await, None);
    }

    #[test]
    fn parse_switch_is_strict_and_never_echoes_bad_values() {
        assert_eq!(parse_switch(None), Ok(false));
        assert_eq!(parse_switch(Some("")), Ok(false));
        assert_eq!(parse_switch(Some("0")), Ok(false));
        assert_eq!(parse_switch(Some("1")), Ok(true));
        for bad in ["true", "rust", "yes", "on", "2", "secret-token-xyz"] {
            let res = parse_switch(Some(bad));
            assert!(res.is_err(), "expected error for {bad:?}");
            if let Err(err) = res {
                assert!(err.contains(SWITCH), "{err}");
                assert!(!err.contains(bad), "must not echo raw value: {err}");
            }
        }
    }

    #[test]
    fn global_idle_seconds_matches_node_contract() {
        assert_eq!(global_idle_seconds(""), Some(0));
        assert_eq!(
            global_idle_seconds("[m]\nsleep-idle-seconds = 600\n"),
            Some(0)
        );
        assert_eq!(
            global_idle_seconds("[*]\nsleep-idle-seconds = 1800\n[m]\nsleep-idle-seconds = 300\n"),
            Some(1800)
        );
        assert_eq!(
            global_idle_seconds("[*]\r\n--sleep-idle-seconds = 0\r\n"),
            Some(0)
        );
        assert_eq!(
            global_idle_seconds("[*]\n-sleep-idle-seconds = 900\n"),
            Some(900)
        );
        assert_eq!(
            global_idle_seconds("[*]\nsleep-idle-seconds = notanumber\n"),
            None
        );
        assert_eq!(global_idle_seconds("[*]\nsleep-idle-seconds = -10\n"), None);
        assert_eq!(
            global_idle_seconds("[*]\nsleep-idle-seconds = 12.5\n"),
            None
        );
    }

    #[test]
    fn sidecar_loaded_from_backends_parses_running_comma_lists() {
        let rows = vec![
            JValue::obj([
                ("status", JValue::Str("running".into())),
                ("loaded_model", JValue::Str(" embed-a , rerank-b , ".into())),
            ]),
            JValue::obj([
                ("status", JValue::Str("stopped".into())),
                ("loaded_model", JValue::Str("stopped-model".into())),
            ]),
            JValue::obj([
                ("status", JValue::Str("running".into())),
                ("loaded_model", JValue::Null),
            ]),
        ];
        let loaded = sidecar_loaded_from_backends(&rows);
        assert!(loaded.contains("embed-a"));
        assert!(loaded.contains("rerank-b"));
        assert!(!loaded.contains("stopped-model"));
        assert_eq!(loaded.len(), 2);
    }
}
