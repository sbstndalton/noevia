//! noevia#3575: which model architectures the engine cannot run.
//!
//! A GGUF names its architecture (`general.architecture`). An engine built before an architecture
//! landed refuses such a file with `unknown model architecture: '<name>'`, and the router has
//! already unloaded the working model to make room by then. This module keeps the verdict so a
//! load that cannot succeed is refused BEFORE the router is touched.
//!
//! Where the set comes from (data, never model names in logic):
//! - llama-server reports no list of the architectures it supports (`/props` carries only the build
//!   id), so the set cannot be asked of the engine. It is
//!   1. `INFERENCE_UNSUPPORTED_ARCHITECTURES`, a comma list the operator sets (known-unsupported
//!      architecture names, for example before the first try); and
//!   2. the architectures LEARNED from a failed load: when a model that failed to load has a log line
//!      `unknown model architecture: '<its architecture>'` (read through the model manager's backend
//!      log, `INFERENCE_ENGINE_CONTAINER` or auto-discovered from `/api/v1/backends`), the
//!      architecture is recorded with the engine build id (`/props` `build_info`) in
//!      `<UI_DATA_DIR>/engine-architectures.json`.
//! - A learned verdict is cleared when the engine build changes (an engine update may add the
//!   architecture); the operator's list is the operator's to edit.
//!
//! Nothing here calls the router on a decision: the verdict is a lookup. The build id is re-read in the
//! background (at most every 60 s, and only while a learned verdict exists), so a decision made after an
//! engine change is refused once more and then clears.

use std::collections::HashMap;
use std::future::Future;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The operator's list of known-unsupported architectures (comma separated, case-insensitive).
pub const ENV_LIST: &str = "INFERENCE_UNSUPPORTED_ARCHITECTURES";
/// The `code` of the refusal.
pub const CODE: &str = "unsupported_architecture";
/// The `reason` of the refusal.
pub const REASON: &str = "engineUnsupported";
/// The `loadProblem` an installed row carries.
pub const LOAD_PROBLEM: &str = "engine_unsupported";

const FILE: &str = "engine-architectures.json";
/// Hard cap on the learned-verdicts file size when reading from disk.
const MAX_FILE_BYTES: u64 = 64 * 1024;
/// Monotonic counter for unique atomic-write temporary filenames.
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
/// A learned verdict's engine build is looked at again no sooner than this (default; the operator
/// may change it with `INFERENCE_ARCH_BUILD_CHECK_SECONDS`).
const BUILD_CHECK: Duration = Duration::from_secs(60);
/// The seconds between looks at the engine build.
pub const ENV_BUILD_CHECK: &str = "INFERENCE_ARCH_BUILD_CHECK_SECONDS";
/// A failed model is looked into no more often than this (per architecture).
const OBSERVE_COOLDOWN: Duration = Duration::from_secs(60);

type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the verdict needs of the engine: its build id, and whether its log says it cannot run an
/// architecture.
pub trait Engine: Send + Sync {
    /// The engine build id (`/props` `build_info`); `None`: unknown.
    fn build(&self) -> Fut<'_, Option<String>>;
    /// The engine's log names `arch` as an unknown model architecture.
    fn refuses(&self, arch: &str) -> Fut<'_, bool>;
}

#[derive(Debug, Default, Clone)]
struct Learned {
    /// The engine build the verdicts were learned under (`None`: it could not be read then).
    build: Option<String>,
    architectures: Vec<(String, u64)>,
}

/// The unsupported-architecture verdicts of one front.
pub struct Verdicts {
    configured: Vec<String>,
    file: Option<PathBuf>,
    learned: Mutex<Learned>,
    /// Held across reading the snapshot and writing/renaming so concurrent persists cannot lose updates.
    persist: Mutex<()>,
    engine: Option<Arc<dyn Engine>>,
    build_checked: Mutex<Option<Instant>>,
    build_check: Duration,
    observed: Mutex<HashMap<String, Instant>>,
}

impl std::fmt::Debug for Verdicts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Verdicts")
            .field("configured", &self.configured)
            .finish_non_exhaustive()
    }
}

fn norm(arch: &str) -> String {
    arch.trim().to_ascii_lowercase()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Verdicts {
    /// From the environment: the operator's list and the file beside the data.
    pub fn from_lookup(
        get: &impl Fn(&str) -> Option<String>,
        data_dir: Option<PathBuf>,
        engine: Option<Arc<dyn Engine>>,
    ) -> Verdicts {
        let configured = get(ENV_LIST)
            .unwrap_or_default()
            .split(',')
            .map(norm)
            .filter(|a| !a.is_empty())
            .collect();
        let file = data_dir.map(|d| d.join(FILE));
        let learned = file.as_deref().map(read_file).unwrap_or_default();
        Verdicts {
            configured,
            file,
            learned: Mutex::new(learned),
            persist: Mutex::new(()),
            engine,
            build_checked: Mutex::new(None),
            build_check: get(ENV_BUILD_CHECK)
                .and_then(|v| v.trim().parse::<u64>().ok())
                .map_or(BUILD_CHECK, Duration::from_secs),
            observed: Mutex::new(HashMap::new()),
        }
    }

    /// A front with no verdicts at all (tests, and engines that are not llama.cpp).
    pub fn none() -> Verdicts {
        Verdicts {
            configured: Vec::new(),
            file: None,
            learned: Mutex::new(Learned::default()),
            persist: Mutex::new(()),
            engine: None,
            build_checked: Mutex::new(None),
            build_check: BUILD_CHECK,
            observed: Mutex::new(HashMap::new()),
        }
    }

    /// The architecture the engine is known not to run (a lookup, no I/O). Case-insensitive.
    pub fn unsupported(&self, arch: &str) -> bool {
        let arch = norm(arch);
        if arch.is_empty() {
            return false;
        }
        if self.configured.contains(&arch) {
            return true;
        }
        self.learned
            .lock()
            .map(|l| l.architectures.iter().any(|(a, _)| *a == arch))
            .unwrap_or(false)
    }

    /// Whether a learned verdict exists at all.
    pub fn has_learned(&self) -> bool {
        self.learned
            .lock()
            .map(|l| !l.architectures.is_empty())
            .unwrap_or(false)
    }

    /// Records `arch` as unsupported under `build` (persisted).
    pub fn learn(&self, arch: &str, build: Option<String>) {
        let arch = norm(arch);
        if arch.is_empty() {
            return;
        }
        {
            let Ok(mut l) = self.learned.lock() else {
                return;
            };
            // Verdicts of another build are not this engine's.
            if l.build.is_some() && build.is_some() && l.build != build {
                l.architectures.clear();
                l.build = build.clone();
            }
            if l.build.is_none() {
                l.build = build;
            }
            if !l.architectures.iter().any(|(a, _)| *a == arch) {
                l.architectures.push((arch, now_ms()));
            }
        }
        // The build was just read (or is unknown): the next look is a minute away.
        if let Ok(mut at) = self.build_checked.lock() {
            *at = Some(Instant::now());
        }
        self.persist();
    }

    /// The engine build is `build` now: learned verdicts of another build are dropped (an engine
    /// update may add the architecture). Returns whether anything was cleared.
    pub fn engine_build_is(&self, build: &str) -> bool {
        let cleared = {
            let Ok(mut l) = self.learned.lock() else {
                return false;
            };
            match &l.build {
                Some(old) if old != build => {
                    l.architectures.clear();
                    l.build = Some(build.to_owned());
                }
                // Learned before the build could be read: it is this build's from now on.
                None if !l.architectures.is_empty() => l.build = Some(build.to_owned()),
                _ => return false,
            }
            l.architectures.is_empty()
        };
        self.persist();
        cleared
    }

    fn persist(&self) {
        let Some(file) = &self.file else { return };
        let Ok(_guard) = self.persist.lock() else {
            return;
        };
        let snapshot = {
            let Ok(l) = self.learned.lock() else {
                return;
            };
            l.clone()
        };
        if let Err(e) = write_file(file, &snapshot) {
            eprintln!(
                "engine-architectures: could not persist {}: {e}",
                file.display()
            );
        }
    }

    /// A model failed to load and its architecture is `arch`: if the engine's log says it does not
    /// know that architecture, remember it. At most once a minute per architecture. Does nothing
    /// without an engine to ask, or for a verdict already held.
    pub async fn observe_failure(&self, arch: &str) {
        let arch = norm(arch);
        if arch.is_empty() || self.unsupported(&arch) {
            return;
        }
        let Some(engine) = &self.engine else { return };
        if let Ok(mut seen) = self.observed.lock() {
            if seen
                .get(&arch)
                .is_some_and(|at| at.elapsed() < OBSERVE_COOLDOWN)
            {
                return;
            }
            seen.insert(arch.clone(), Instant::now());
        }
        if !engine.refuses(&arch).await {
            return;
        }
        let build = engine.build().await;
        self.learn(&arch, build);
    }

    /// Looks at the engine build again when a learned verdict exists and the last look is old: a
    /// changed build clears the verdicts. For a background task; the decision never waits for it.
    pub async fn refresh_build(&self) {
        if !self.has_learned() {
            return;
        }
        let Some(engine) = &self.engine else { return };
        if let Ok(mut at) = self.build_checked.lock() {
            if at.is_some_and(|t| t.elapsed() < self.build_check) {
                return;
            }
            *at = Some(Instant::now());
        }
        if let Some(build) = engine.build().await {
            self.engine_build_is(&build);
        }
    }

    /// Whether [`Verdicts::refresh_build`] has something to do now (a lookup).
    pub fn build_check_due(&self) -> bool {
        self.engine.is_some()
            && self.has_learned()
            && self
                .build_checked
                .lock()
                .map(|at| at.is_none_or(|t| t.elapsed() >= self.build_check))
                .unwrap_or(false)
    }
}

fn write_file(file: &Path, learned: &Learned) -> std::io::Result<()> {
    let mut text = String::from("{\"engineBuild\":");
    match &learned.build {
        Some(b) => text.push_str(&json_string(b)),
        None => text.push_str("null"),
    }
    text.push_str(",\"architectures\":{");
    for (i, (arch, at)) in learned.architectures.iter().enumerate() {
        if i > 0 {
            text.push(',');
        }
        text.push_str(&format!("{}:{{\"at\":{at}}}", json_string(arch)));
    }
    text.push_str("}}\n");

    let parent = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let file_name = file.file_name().and_then(|n| n.to_str()).unwrap_or(FILE);
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp = parent.join(format!(
        ".{file_name}.{}.{nanos}.{seq}.tmp",
        std::process::id()
    ));

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut out = opts.open(&tmp)?;
    let res = (|| -> std::io::Result<()> {
        out.write_all(text.as_bytes())?;
        out.sync_all()?;
        drop(out);
        std::fs::rename(&tmp, file)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn read_file(path: &Path) -> Learned {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Learned::default(),
        Err(e) => {
            eprintln!(
                "engine-architectures: could not stat {}: {e}",
                path.display()
            );
            return Learned::default();
        }
    };
    if meta.file_type().is_symlink() {
        eprintln!(
            "engine-architectures: refusing to read symlink {}",
            path.display()
        );
        return Learned::default();
    }
    if !meta.file_type().is_file() {
        eprintln!(
            "engine-architectures: refusing to read non-regular file {}",
            path.display()
        );
        return Learned::default();
    }
    if meta.len() > MAX_FILE_BYTES {
        eprintln!(
            "engine-architectures: ignoring oversize {} ({} bytes > {} byte limit)",
            path.display(),
            meta.len(),
            MAX_FILE_BYTES
        );
        return Learned::default();
    }
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!(
                "engine-architectures: could not open {}: {e}",
                path.display()
            );
            return Learned::default();
        }
    };
    let mut buf = Vec::new();
    if let Err(e) = file.take(MAX_FILE_BYTES + 1).read_to_end(&mut buf) {
        eprintln!(
            "engine-architectures: could not read {}: {e}",
            path.display()
        );
        return Learned::default();
    }
    if buf.len() as u64 > MAX_FILE_BYTES {
        eprintln!(
            "engine-architectures: ignoring oversize {} (> {} byte limit)",
            path.display(),
            MAX_FILE_BYTES
        );
        return Learned::default();
    }
    let Ok(text) = String::from_utf8(buf) else {
        return Learned::default();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Learned::default();
    };
    let build = v
        .get("engineBuild")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let architectures = v
        .get("architectures")
        .and_then(serde_json::Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| {
                    let k = norm(k);
                    (!k.is_empty()).then(|| {
                        (
                            k,
                            v.get("at").and_then(serde_json::Value::as_u64).unwrap_or(0),
                        )
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Learned {
        build,
        architectures,
    }
}

/// The refusal body of a load decision (the same keys as the budget's refusals: `error` and `code`
/// first, then `reason` and the architecture).
pub fn refusal(model: &str, arch: &str) -> serde_json::Value {
    serde_json::json!({
        "error": format!(
            "{model} was not loaded: its model type ('{arch}') is not supported by the current engine yet. Nothing was changed: the model that is running stays loaded."
        ),
        "code": CODE,
        "reason": REASON,
        "architecture": arch,
    })
}

/// [`Engine`] over the router (`/props`) and the model manager's backend log.
pub struct RouterEngine {
    router: crate::model_maint::router::Router,
    loader: Option<LoaderLogs>,
}

/// The model manager's log of the engine container(s).
///
/// When `containers` is empty (`INFERENCE_ENGINE_CONTAINER` unset, the compose default),
/// the llama backend is auto-discovered via `/api/v1/backends` using
/// [`crate::model_maint::budget_watch::is_engine_container`].
pub struct LoaderLogs {
    pub router: crate::model_maint::router::Router,
    pub token: Option<reqwest::header::HeaderValue>,
    pub containers: Vec<String>,
}

impl LoaderLogs {
    fn extra_headers(&self) -> Vec<(reqwest::header::HeaderName, reqwest::header::HeaderValue)> {
        self.token
            .iter()
            .map(|t| {
                (
                    reqwest::header::HeaderName::from_static("x-model-loader-token"),
                    t.clone(),
                )
            })
            .collect()
    }

    async fn resolve_containers(
        &self,
        extra: &[(reqwest::header::HeaderName, reqwest::header::HeaderValue)],
    ) -> Vec<String> {
        if !self.containers.is_empty() {
            return self.containers.clone();
        }
        let Ok(reply) = self
            .router
            .request_with(
                reqwest::Method::GET,
                "/api/v1/backends",
                None,
                None,
                extra,
                Duration::from_secs(8),
            )
            .await
        else {
            return Vec::new();
        };
        discover_engine_containers(reply.ok, reply.body.as_ref())
    }

    async fn container_refuses(
        &self,
        container: &str,
        arch: &str,
        extra: &[(reqwest::header::HeaderName, reqwest::header::HeaderValue)],
    ) -> bool {
        let path = format!(
            "/api/v1/backends/{}/logs?q=unknown%20model%20architecture&tail=2000",
            crate::gdrive::encode_uri_component(container)
        );
        let Ok(reply) = self
            .router
            .request_with(
                reqwest::Method::GET,
                &path,
                None,
                None,
                extra,
                Duration::from_secs(8),
            )
            .await
        else {
            return false;
        };
        if !reply.ok {
            return false;
        }
        let Some(lines) = reply
            .body
            .as_ref()
            .and_then(|b| b.get("lines"))
            .and_then(serde_json::Value::as_array)
        else {
            return false;
        };
        lines
            .iter()
            .filter_map(serde_json::Value::as_str)
            .any(|line| log_names(line, arch))
    }
}

fn discover_engine_containers(ok: bool, body: Option<&serde_json::Value>) -> Vec<String> {
    if !ok {
        return Vec::new();
    }
    let Some(backends) = body
        .and_then(|b| b.get("backends"))
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    backends
        .iter()
        .filter_map(|b| b.get("name").and_then(serde_json::Value::as_str))
        .filter(|name| crate::model_maint::budget_watch::is_engine_container(name, &[]))
        .map(str::to_owned)
        .collect()
}

impl RouterEngine {
    pub fn new(router: crate::model_maint::router::Router, loader: Option<LoaderLogs>) -> Self {
        RouterEngine { router, loader }
    }
}

impl Engine for RouterEngine {
    fn build(&self) -> Fut<'_, Option<String>> {
        Box::pin(async move {
            let reply = self
                .router
                .get("/props", None, Duration::from_secs(8))
                .await
                .ok()?;
            if !reply.ok {
                return None;
            }
            reply
                .body?
                .get("build_info")
                .and_then(serde_json::Value::as_str)
                .filter(|b| !b.is_empty())
                .map(str::to_owned)
        })
    }

    fn refuses(&self, arch: &str) -> Fut<'_, bool> {
        let arch = arch.to_owned();
        Box::pin(async move {
            let Some(logs) = &self.loader else {
                return false;
            };
            let extra = logs.extra_headers();
            let containers = logs.resolve_containers(&extra).await;
            for container in containers {
                if logs.container_refuses(&container, &arch, &extra).await {
                    return true;
                }
            }
            false
        })
    }
}

/// The log line is `unknown model architecture: '<arch>'` for this architecture.
pub fn log_names(line: &str, arch: &str) -> bool {
    let arch = norm(arch);
    if arch.is_empty() {
        return false;
    }
    let lower = line.to_ascii_lowercase();
    let Some(at) = lower.find("unknown model architecture") else {
        return false;
    };
    let Some(rest) = lower.get(at + "unknown model architecture".len()..) else {
        return false;
    };
    let rest = rest.trim_start_matches([':', ' ']);
    let name = rest
        .trim_start_matches(['\'', '"'])
        .split(['\'', '"'])
        .next()
        .unwrap_or_default();
    name == arch
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Barrier;

    struct Fake {
        build: Mutex<Option<String>>,
        refuses: Mutex<Vec<String>>,
        asked: AtomicUsize,
    }

    impl Fake {
        fn new(build: Option<&str>, refuses: &[&str]) -> Arc<Fake> {
            Arc::new(Fake {
                build: Mutex::new(build.map(str::to_owned)),
                refuses: Mutex::new(refuses.iter().map(|s| (*s).to_owned()).collect()),
                asked: AtomicUsize::new(0),
            })
        }
    }

    impl Engine for Arc<Fake> {
        fn build(&self) -> Fut<'_, Option<String>> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let b = self.build.lock().unwrap().clone();
            Box::pin(async move { b })
        }
        fn refuses(&self, arch: &str) -> Fut<'_, bool> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let yes = self.refuses.lock().unwrap().iter().any(|a| a == arch);
            Box::pin(async move { yes })
        }
    }

    fn rt<F: Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(f)
    }

    fn verdicts(
        env: Option<&str>,
        dir: &std::path::Path,
        engine: Option<Arc<dyn Engine>>,
    ) -> Verdicts {
        let env = env.map(str::to_owned);
        Verdicts::from_lookup(
            &move |k| match k {
                ENV_LIST => env.clone(),
                // The build is looked at at every ask in these tests.
                ENV_BUILD_CHECK => Some("0".to_owned()),
                _ => None,
            },
            Some(dir.to_owned()),
            engine,
        )
    }

    async fn spawn_http_stub<F>(handler: F) -> (u16, tokio::sync::oneshot::Sender<()>)
    where
        F: Fn(&str) -> (u16, String) + Send + Sync + 'static,
    {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        let handler = Arc::new(handler);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    acc = listener.accept() => {
                        let Ok((mut sock, _)) = acc else { break };
                        let h = Arc::clone(&handler);
                        tokio::spawn(async move {
                            let mut buf = vec![0u8; 8192];
                            let n = sock.read(&mut buf).await.unwrap_or(0);
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let (status, body) = h(&req);
                            let reason = match status {
                                200 => "OK",
                                401 => "Unauthorized",
                                404 => "Not Found",
                                _ => "Internal Server Error",
                            };
                            let resp = format!(
                                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = sock.write_all(resp.as_bytes()).await;
                        });
                    }
                }
            }
        });
        (port, tx)
    }

    #[test]
    fn the_operators_list_is_data_and_case_insensitive() {
        let d = tempfile::tempdir().unwrap();
        let v = verdicts(Some(" Inkling2_Loop , other ,,"), d.path(), None);
        assert!(v.unsupported("inkling2_loop") && v.unsupported("INKLING2_LOOP"));
        assert!(v.unsupported("other"));
        assert!(!v.unsupported("qwen3") && !v.unsupported(""));
        assert!(!verdicts(None, d.path(), None).unsupported("inkling2_loop"));
    }

    #[test]
    fn a_failure_with_the_log_line_is_learned_with_the_build_and_persists() {
        let d = tempfile::tempdir().unwrap();
        let fake = Fake::new(Some("b5f60181"), &["inkling2_loop"]);
        let v = verdicts(None, d.path(), Some(Arc::new(fake.clone())));
        // A failure whose log does not say "unknown model architecture" learns nothing.
        rt(v.observe_failure("qwen3"));
        assert!(!v.unsupported("qwen3") && !v.has_learned());
        rt(v.observe_failure("inkling2_loop"));
        assert!(v.unsupported("inkling2_loop"));
        // It survives a restart.
        let again = verdicts(None, d.path(), None);
        assert!(again.unsupported("inkling2_loop"));
        let text = std::fs::read_to_string(d.path().join(FILE)).unwrap();
        assert!(
            text.contains("\"engineBuild\":\"b5f60181\"") && text.contains("inkling2_loop"),
            "{text}"
        );
    }

    #[test]
    fn a_failure_is_looked_into_once_a_minute_per_architecture() {
        let d = tempfile::tempdir().unwrap();
        let fake = Fake::new(Some("b1"), &[]);
        let v = verdicts(None, d.path(), Some(Arc::new(fake.clone())));
        rt(v.observe_failure("x"));
        rt(v.observe_failure("x"));
        rt(v.observe_failure("x"));
        assert_eq!(fake.asked.load(Ordering::SeqCst), 1);
        rt(v.observe_failure("y"));
        assert_eq!(fake.asked.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_changed_engine_build_clears_the_learned_verdicts_but_not_the_operators_list() {
        let d = tempfile::tempdir().unwrap();
        let fake = Fake::new(Some("b1"), &["inkling2_loop"]);
        let v = verdicts(
            Some("operator_arch"),
            d.path(),
            Some(Arc::new(fake.clone())),
        );
        rt(v.observe_failure("inkling2_loop"));
        assert!(v.unsupported("inkling2_loop"));
        // The same build: nothing changes.
        assert!(!v.engine_build_is("b1"));
        assert!(v.unsupported("inkling2_loop"));
        // The engine was updated.
        assert!(v.engine_build_is("b2"));
        assert!(!v.unsupported("inkling2_loop"));
        assert!(v.unsupported("operator_arch"));
        // The file says so too (a restart does not bring it back).
        assert!(!verdicts(None, d.path(), None).unsupported("inkling2_loop"));
    }

    #[test]
    fn the_build_is_looked_at_in_the_background_and_a_change_clears() {
        let d = tempfile::tempdir().unwrap();
        let fake = Fake::new(Some("b1"), &["inkling2_loop"]);
        let v = verdicts(None, d.path(), Some(Arc::new(fake.clone())));
        // Nothing learned: no look.
        assert!(!v.build_check_due());
        rt(v.observe_failure("inkling2_loop"));
        assert!(v.build_check_due());
        *fake.build.lock().unwrap() = Some("b2".to_owned());
        rt(v.refresh_build());
        assert!(!v.unsupported("inkling2_loop"), "the build changed");
        // A learned verdict from before the build could be read takes the first build read.
        let fake = Fake::new(None, &["inkling2_loop"]);
        let v = verdicts(
            None,
            tempfile::tempdir().unwrap().path(),
            Some(Arc::new(fake.clone())),
        );
        rt(v.observe_failure("inkling2_loop"));
        assert!(v.unsupported("inkling2_loop"));
        *fake.build.lock().unwrap() = Some("b1".to_owned());
        rt(v.refresh_build());
        assert!(
            v.unsupported("inkling2_loop"),
            "first read adopts the build"
        );
    }

    #[test]
    fn the_log_line_must_name_this_architecture() {
        assert!(log_names(
            "E llama_model_load: error loading model: unknown model architecture: 'inkling2_loop'",
            "inkling2_loop"
        ));
        assert!(log_names(
            "... Unknown Model Architecture: \"Inkling2_Loop\"",
            "inkling2_loop"
        ));
        assert!(!log_names(
            "unknown model architecture: 'other'",
            "inkling2_loop"
        ));
        assert!(!log_names("loaded fine", "inkling2_loop"));
        assert!(!log_names("unknown model architecture", "inkling2_loop"));
        assert!(!log_names("unknown model architecture", ""));
        assert!(!log_names("unknown model architecture: ''", ""));
        assert!(!log_names(
            "unknown model architecture: 'inkling2_loop'",
            ""
        ));
        assert!(!log_names("unknown model architecture: ''", "   "));
    }

    #[test]
    fn the_refusal_body_has_the_planned_keys() {
        let b = refusal("m", "inkling2_loop");
        assert_eq!(b["code"], CODE);
        assert_eq!(b["reason"], REASON);
        assert_eq!(b["architecture"], "inkling2_loop");
        assert!(b["error"]
            .as_str()
            .unwrap()
            .starts_with("m was not loaded: its model type ('inkling2_loop')"));
    }

    #[test]
    fn concurrent_persist_loses_no_verdicts_and_leaves_no_temps() {
        let threads = 32usize;
        let pad = "x".repeat(384);
        for _ in 0..12 {
            let d = tempfile::tempdir().unwrap();
            let v = Arc::new(verdicts(None, d.path(), None));
            let barrier = Arc::new(Barrier::new(threads));
            let mut handles = Vec::with_capacity(threads);
            for t in 0..threads {
                let v = Arc::clone(&v);
                let barrier = Arc::clone(&barrier);
                let name = format!("arch_{t:02}_{pad}");
                handles.push(std::thread::spawn(move || {
                    barrier.wait();
                    v.learn(&name, Some("b1".to_owned()));
                }));
            }
            for h in handles {
                h.join().unwrap();
            }
            let reloaded = verdicts(None, d.path(), None);
            for t in 0..threads {
                let name = format!("arch_{t:02}_{pad}");
                assert!(reloaded.unsupported(&name), "lost verdict arch_{t:02}");
            }
            let entries: Vec<String> = std::fs::read_dir(d.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert_eq!(
                entries,
                vec![FILE.to_owned()],
                "unexpected files: {entries:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn persisted_file_has_mode_0600() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = tempfile::tempdir().unwrap();
        let v = verdicts(None, d.path(), None);
        v.learn("inkling2_loop", Some("b1".to_owned()));
        let mode = std::fs::metadata(d.path().join(FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "expected 0o600, got {mode:#o}");
    }

    #[cfg(unix)]
    #[test]
    fn read_file_refuses_symlinks() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("real.json");
        std::fs::write(
            &target,
            "{\"engineBuild\":\"b1\",\"architectures\":{\"inkling2_loop\":{\"at\":1}}}\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(&target, d.path().join(FILE)).unwrap();
        let v = verdicts(None, d.path(), None);
        assert!(!v.unsupported("inkling2_loop"));
        assert!(!v.has_learned());
    }

    #[test]
    fn read_file_refuses_oversize_and_accepts_within_limit() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(FILE);
        let prefix = "{\"engineBuild\":\"b1\",\"architectures\":{\"inkling2_loop\":{\"at\":1}}}";
        // Exactly at 64 KiB cap is accepted.
        let mut at_limit = String::from(prefix);
        at_limit.push_str(&" ".repeat(MAX_FILE_BYTES as usize - prefix.len()));
        assert_eq!(at_limit.len() as u64, MAX_FILE_BYTES);
        std::fs::write(&path, &at_limit).unwrap();
        assert!(verdicts(None, d.path(), None).unsupported("inkling2_loop"));
        // One byte over 64 KiB is refused and treated as empty.
        at_limit.push(' ');
        assert_eq!(at_limit.len() as u64, MAX_FILE_BYTES + 1);
        std::fs::write(&path, &at_limit).unwrap();
        let v = verdicts(None, d.path(), None);
        assert!(!v.unsupported("inkling2_loop"));
        assert!(!v.has_learned());
    }

    #[test]
    fn write_file_removes_temp_file_on_rename_error() {
        let d = tempfile::tempdir().unwrap();
        // Make the destination a directory so rename fails.
        std::fs::create_dir(d.path().join(FILE)).unwrap();
        let learned = Learned {
            build: Some("b1".to_owned()),
            architectures: vec![("inkling2_loop".to_owned(), 1)],
        };
        assert!(write_file(&d.path().join(FILE), &learned).is_err());
        let entries: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec![FILE.to_owned()], "leftover temp: {entries:?}");
    }

    #[test]
    fn discover_engine_containers_matches_llama_backends_only() {
        let body = serde_json::json!({
            "backends": [
                {"name": "cowork-embed-1"},
                {"name": "cowork-rerank-1"},
                {"name": "cowork-llama-1"},
                {"name": "ollama"}
            ]
        });
        assert_eq!(
            discover_engine_containers(true, Some(&body)),
            vec!["cowork-llama-1".to_owned()]
        );
        assert!(discover_engine_containers(false, Some(&body)).is_empty());
    }

    #[test]
    fn router_engine_refuses_auto_discovers_llama_backend_when_unconfigured() {
        rt(async {
            let (port, stop) = spawn_http_stub(|req| {
                if !req.to_ascii_lowercase().contains("x-model-loader-token: tok") {
                    return (401, "{}".to_owned());
                }
                if req.starts_with("GET /api/v1/backends ") {
                    return (
                        200,
                        serde_json::json!({
                            "backends": [
                                {"name": "cowork-embed-1"},
                                {"name": "cowork-llama-1"}
                            ]
                        })
                        .to_string(),
                    );
                }
                if req.starts_with("GET /api/v1/backends/cowork-llama-1/logs") {
                    return (
                        200,
                        serde_json::json!({
                            "ok": true,
                            "lines": ["E llama_model_load: unknown model architecture: 'inkling2_loop'"]
                        })
                        .to_string(),
                    );
                }
                (404, "{}".to_owned())
            })
            .await;
            let base = format!("http://127.0.0.1:{port}");
            let engine = RouterEngine::new(
                crate::model_maint::router::Router::new(&base, None).unwrap(),
                Some(LoaderLogs {
                    router: crate::model_maint::router::Router::new(&base, None).unwrap(),
                    token: Some(reqwest::header::HeaderValue::from_static("tok")),
                    containers: Vec::new(),
                }),
            );
            assert!(engine.refuses("inkling2_loop").await);
            assert!(!engine.refuses("qwen3").await);
            let _ = stop.send(());
        });
    }

    #[test]
    fn router_engine_refuses_returns_false_when_reply_is_not_ok() {
        rt(async {
            let (port, stop) = spawn_http_stub(|req| {
                if req.starts_with("GET /api/v1/backends/engine-1/logs") {
                    return (
                        500,
                        serde_json::json!({
                            "ok": false,
                            "lines": ["E llama_model_load: unknown model architecture: 'inkling2_loop'"]
                        })
                        .to_string(),
                    );
                }
                (404, "{}".to_owned())
            })
            .await;
            let base = format!("http://127.0.0.1:{port}");
            let engine = RouterEngine::new(
                crate::model_maint::router::Router::new(&base, None).unwrap(),
                Some(LoaderLogs {
                    router: crate::model_maint::router::Router::new(&base, None).unwrap(),
                    token: None,
                    containers: vec!["engine-1".to_owned()],
                }),
            );
            assert!(!engine.refuses("inkling2_loop").await);
            let _ = stop.send(());
        });
    }
}
