//! Migration ownership is independent of model-loader. Only the ten-second
//! service refresh needs MODEL_LOADER_URL; boot-bound proof gates all work.
use crate::App;
use embedding_worker::{
    http::Http,
    runtime::{self, Background},
    sqlite::{open_vec_required, SqlStore},
    Options,
};
use std::sync::Arc;

/// Chat executor slice 2 (strict `^1$`, off by default): beside a Node that is provably absent (it has refused
/// every connection for the settle time) the embedding workers' ownership is this front's own, without Node's
/// proof. A Node that answers, or that is only just gone, still gets the paired proof it always did.
pub const OWNER_SWITCH: &str = "NOEVIA_RUST_EMBEDDING_OWNER";

/// A proof may wait this long for the settle time of node_presence.rs (the worker's own start and its retries);
/// a caller with a shorter deadline (the 250 ms publication probe) simply fails closed meanwhile.
const PROOF_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// sbstndalton/noevia#3275: the file in the data directory whose exclusive `flock` the front-side owner holds
/// whenever it takes the local proof (Node absent, `NOEVIA_FRONT_ONLY=1` or `NOEVIA_RUST_EMBEDDING_OWNER=1`).
const OWNER_LOCK: &str = "embedding-worker-owner.lock";

/// The local proof's cross-process half (#3275): absence of Node says nothing about a second front on the same
/// data directory (a cutover that overlaps, a stray restart), which would take the same proof and run its own
/// workers. Only the process that holds this lock may own the work. Taken on the first local proof and kept for
/// the life of the process (the kernel drops it when the process ends); one that cannot be had (held by another
/// owner, or a file system without `flock`) fails the proof closed, and the next proof tries again.
#[derive(Debug)]
struct OwnerLock {
    path: Option<std::path::PathBuf>,
    held: std::sync::Mutex<Option<std::fs::File>>,
}

impl OwnerLock {
    fn new(data_dir: Option<&std::path::Path>) -> Self {
        Self {
            path: data_dir.map(|d| d.join(OWNER_LOCK)),
            held: std::sync::Mutex::new(None),
        }
    }

    /// Whether this process holds the lock (taking it now if it is free).
    fn hold(&self) -> bool {
        use std::os::unix::fs::OpenOptionsExt;
        let Some(path) = &self.path else {
            return false;
        };
        let Ok(mut held) = self.held.lock() else {
            return false;
        };
        if held.is_some() {
            return true;
        }
        let Ok(file) = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(path)
        else {
            return false;
        };
        if file.try_lock().is_err() {
            return false;
        }
        *held = Some(file);
        true
    }
}

/// The runtime check of every local proof: Node provably absent, re-checked with a look of its own right now
/// (#3275: the sampler's reading may predate a Node that just came back), and this process the one owner of the
/// data directory.
fn node_absent_with(
    presence: Arc<crate::node_presence::NodePresence>,
    lock: Arc<OwnerLock>,
) -> embedding_worker::http::NodeAbsent {
    Arc::new(move || {
        let presence = Arc::clone(&presence);
        let lock = Arc::clone(&lock);
        Box::pin(async move { presence.confirm_absent_now(PROOF_WAIT).await && lock.hold() })
    })
}

fn node_absent(app: &Arc<App>) -> embedding_worker::http::NodeAbsent {
    node_absent_with(
        Arc::clone(&app.config.node_presence),
        Arc::new(OwnerLock::new(app.config.data_dir.as_deref())),
    )
}

fn try_start(
    app: &Arc<App>,
    get: impl Fn(&str) -> Option<String>,
) -> Result<Option<Background>, String> {
    let loader = get("MODEL_LOADER_URL")
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    let root = app
        .config
        .data_dir
        .clone()
        .ok_or("embedding data directory unavailable")?;
    let store = SqlStore {
        rag_dir: get("RAG_DIR")
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from),
        root,
        seed: runtime::seed(&get).unwrap_or_else(|_| runtime::invalid_seed()),
        open_vec: open_vec_required,
    };
    embedding_worker::sqlite_vec_loader::register()?;
    let inference = get("INFERENCE_BASE_URL")
        .filter(|s| !s.is_empty())
        .or_else(|| get("LEMONADE_BASE_URL").filter(|s| !s.is_empty()))
        .unwrap_or("http://host.docker.internal:11434".into());
    let token = ["INFERENCE_API_KEY", "LEMONADE_API_KEY"]
        .iter()
        .find_map(|key| get(key).filter(|s| !s.is_empty()))
        .filter(|s| s != "local");
    let http = Http::new(&loader, get("MODEL_LOADER_TOKEN"), &inference, token)?;
    let pairing = app
        .config
        .project_store
        .as_ref()
        .ok_or("embedding pairing token unavailable")?;
    let start = app
        .config
        .start_id
        .as_ref()
        .ok_or("embedding pairing start unavailable")?;
    let n = |key: &str, default: f64| {
        get(key)
            .map(|s| {
                if s.trim().is_empty() {
                    0.0
                } else {
                    s.parse().unwrap_or(f64::NAN)
                }
            })
            .unwrap_or(default)
    };
    // A front without Node has no Core to prove ownership: no Node worker exists (noevia#2988). That is what
    // the supervisor says, so it is checked at run time as well (noevia#3259): every proof asks that nothing listens where Node would, and a Node that turns up stops
    // this owner (two owners never run at once).
    let http = if app.config.front_only {
        http.with_local_ownership()
            .with_node_check(node_absent(app))
    } else if app.config.embedding_owner {
        http.with_node_takeover(node_absent(app))
    } else {
        http
    };
    let http = http.with_admission(
        &format!("http://{}", app.config.upstream.authority()),
        &pairing.token,
    )?;
    runtime::start_with_documents(
        store,
        http,
        format!("http://{}", app.config.upstream.authority()),
        pairing.token.clone(),
        start.clone(),
        Options::new(
            n("EMBEDDING_REINDEX_DUTY", 0.5),
            n("EMBEDDING_REINDEX_BATCH", 4.0),
            n("EMBEDDING_REINDEX_MIN_PAUSE_MS", 50.0),
            n("EMBEDDING_REINDEX_RETRY_MS", 60_000.0),
            n("EMBEDDING_NEXT_RECHECK_MS", 300_000.0),
        ),
        get("EMBEDDING_SERVICE_URL"),
        app.extraction.clone().map(|engine| {
            std::sync::Arc::new(move |control| {
                engine.with_background_control(control)
                    as std::sync::Arc<dyn server_projects::extract::Engine + Send + Sync>
            }) as embedding_worker::media_runtime::EngineFactory
        }),
    )
    .map(Some)
}

/// Optional retrieval can fail without taking sign-in/chat/the front down.
/// Invalid saved state is re-read by the owner; unavailable prerequisites leave
/// only this subsystem idle, never fail process startup.
pub fn start(
    app: &Arc<App>,
    get: impl Fn(&str) -> Option<String>,
) -> Result<Option<Background>, String> {
    match try_start(app, get) {
        Ok(worker) => Ok(worker),
        Err(_) => {
            eprintln!("noevia-server: embedding background idle (prerequisite unavailable or another owner)");
            Ok(None)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::node_presence::NodePresence;
    use std::time::Duration;

    /// A Node clock that has proven absence (manual: nothing samples behind the test's back).
    async fn proven_absent() -> Arc<NodePresence> {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        drop(l);
        let p = Arc::new(NodePresence::manual(&addr, Duration::from_millis(200)));
        p.sample_once().await;
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(80)).await;
            p.sample_once().await;
        }
        assert!(p.reading());
        p
    }

    /// #3275: two fronts on one data directory, both beside an absent Node: only one takes the local proof,
    /// and the other gets it only once the first is gone.
    #[tokio::test]
    async fn two_fronts_never_both_take_the_local_proof() {
        let dir = tempfile::tempdir().unwrap();
        let presence = proven_absent().await;
        let a = Arc::new(OwnerLock::new(Some(dir.path())));
        let b = Arc::new(OwnerLock::new(Some(dir.path())));
        let first = node_absent_with(Arc::clone(&presence), Arc::clone(&a));
        let second = node_absent_with(Arc::clone(&presence), Arc::clone(&b));
        assert!(first().await, "the first owner proves");
        assert!(
            !second().await,
            "a second owner of the same data never proves"
        );
        assert!(first().await, "the holder keeps proving");
        drop(first);
        drop(a);
        assert!(second().await, "the lock is free once its holder is gone");
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(dir.path().join(OWNER_LOCK))
                .unwrap()
                .permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
    }

    /// #3275: a Node that comes back after the absence proof ends the very next work proof, even before the
    /// sampler has seen it, and no lock is taken for a proof that failed.
    #[tokio::test]
    async fn a_node_back_since_the_latest_sample_fails_the_next_work_proof() {
        let dir = tempfile::tempdir().unwrap();
        let presence = proven_absent().await;
        let lock = Arc::new(OwnerLock::new(Some(dir.path())));
        let check = node_absent_with(Arc::clone(&presence), Arc::clone(&lock));
        let addr = presence.authority().to_owned();
        let node = tokio::net::TcpListener::bind(&addr).await.unwrap();
        assert!(presence.reading(), "the cached reading still says absent");
        assert!(!check().await, "the work proof looks again and sees Node");
        assert!(lock.held.lock().unwrap().is_none());
        drop(node);
    }

    /// No data directory: no lock, no local proof.
    #[tokio::test]
    async fn no_data_directory_never_proves() {
        let presence = proven_absent().await;
        assert!(!node_absent_with(presence, Arc::new(OwnerLock::new(None)))().await);
    }
}
