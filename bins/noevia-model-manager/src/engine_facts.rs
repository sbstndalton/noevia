//! What the automatic memory budget needs to know about the engine machine, reported on
//! `GET /api/v1/host` beside the host's own RAM figures (additive: a host without these facts
//! answers exactly as before).
//!
//! - `gpus`: each card's VRAM. Order of trust: `INFERENCE_GPU_VRAM_MIB` (`16303,16303`, what the
//!   engine's own device list says, set once by whoever deploys), then the card's PCI BAR2 size
//!   (`/sys/class/drm/card*/device/resource`, line 3, readable without privileges). A card whose
//!   BAR2 is under 1 GiB (an integrated GPU or a doorbell-only BAR) is not counted.
//! - `engine_mem_limit_gb`: the engine container's memory limit (`HostConfig.Memory`), the smallest
//!   one among the configured engine containers; absent when none has a limit.
//! - `other_services_gb`: what the other running containers use (anonymous memory), refreshed once
//!   a minute by one sampler task. Never an exec, never a write: the Docker reads are the allowlisted
//!   container list, inspect and one-shot stats.
//!
//! Everything that parses is a pure function over text, so it is tested over fixture trees.
use serde::Serialize;
use std::path::Path;

/// A card with a smaller BAR2 than this is not a model GPU.
pub const MIN_BAR2_MIB: u64 = 1024;
const MIB: u64 = 1024 * 1024;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct GpuFact {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pci: Option<String>,
    pub vram_total_mib: u64,
    /// `env` or `bar` (`engine`, the device list, is reserved for a later reader).
    pub source: &'static str,
}

/// The additive fields of the host answer.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct EngineFacts {
    /// `None`: not readable (omitted). `Some([])`: read, and there is no model GPU.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpus: Option<Vec<GpuFact>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine_mem_limit_gb: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other_services_gb: Option<f64>,
}

/// The size of PCI BAR2 in MiB from a sysfs `resource` file (`start end flags` per line, hex).
pub fn bar2_mib(resource: &str) -> Option<u64> {
    let line = resource.lines().nth(2)?;
    let mut words = line.split_whitespace();
    let start = u64::from_str_radix(words.next()?.trim_start_matches("0x"), 16).ok()?;
    let end = u64::from_str_radix(words.next()?.trim_start_matches("0x"), 16).ok()?;
    let size = end.checked_sub(start)?.checked_add(1)?;
    (size >= MIB).then_some(size / MIB)
}

/// `INFERENCE_GPU_VRAM_MIB`: `16303,16303`, positive integers. Anything else is no reading.
pub fn parse_env_mib(raw: &str) -> Option<Vec<u64>> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let n: u64 = part
            .trim()
            .parse()
            .ok()
            .filter(|n| *n > 0 && *n < 1 << 40)?;
        out.push(n);
        if out.len() > 64 {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// One DRM card: its number, name, PCI address and BAR2 size in MiB (when it is a model GPU).
type Card = (u32, String, Option<String>, Option<u64>);

/// `card<N>` directories under the DRM root with a PCI device, in numeric order.
fn cards(drm: &Path) -> Option<Vec<Card>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(drm).ok()?.flatten().take(256) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(index) = name.strip_prefix("card") else {
            continue;
        };
        let Ok(index) = index.parse::<u32>() else {
            continue;
        };
        let device = entry.path().join("device");
        let pci = std::fs::read_link(&device)
            .ok()
            .and_then(|t| t.file_name().and_then(|n| n.to_str()).map(str::to_owned));
        let bar = std::fs::read_to_string(device.join("resource"))
            .ok()
            .filter(|t| t.len() <= 8192)
            .and_then(|t| bar2_mib(&t))
            .filter(|mib| *mib >= MIN_BAR2_MIB);
        found.push((index, name.to_owned(), pci, bar));
    }
    found.sort_by_key(|c| c.0);
    Some(found)
}

/// The model GPUs: the environment's list, else the cards' BAR2 sizes. `None` when neither can be
/// read (no DRM tree and no list): the GPU list is then unknown, not empty.
pub fn gpus(drm: &Path, env: Option<&str>) -> Option<Vec<GpuFact>> {
    let list = cards(drm);
    let big: Vec<_> = list
        .iter()
        .flatten()
        .filter(|c| c.3.is_some())
        .cloned()
        .collect();
    if let Some(mibs) = env.and_then(parse_env_mib) {
        return Some(
            mibs.into_iter()
                .enumerate()
                .map(|(i, mib)| GpuFact {
                    id: big
                        .get(i)
                        .map_or_else(|| format!("gpu{i}"), |c| c.1.clone()),
                    pci: big.get(i).and_then(|c| c.2.clone()),
                    vram_total_mib: mib,
                    source: "env",
                })
                .collect(),
        );
    }
    list.map(|_| {
        big.into_iter()
            .map(|(_, name, pci, bar)| GpuFact {
                id: name,
                pci,
                vram_total_mib: bar.unwrap_or(0),
                source: "bar",
            })
            .collect()
    })
}

/// `HostConfig.Memory` of a container inspect (bytes) in GiB; 0 or absent is no limit.
pub fn limit_gb(inspect: &serde_json::Value) -> Option<f64> {
    let bytes = inspect.get("HostConfig")?.get("Memory")?.as_f64()?;
    (bytes > 0.0 && bytes.is_finite()).then(|| bytes / GIB)
}

/// A container's own memory in bytes from one-shot stats: anonymous memory (`anon`, else `rss`),
/// else usage less the page cache.
pub fn anon_bytes(stats: &serde_json::Value) -> Option<f64> {
    let mem = stats.get("memory_stats")?;
    let sub = mem.get("stats");
    let pick = |key: &str| {
        sub.and_then(|s| s.get(key))
            .and_then(serde_json::Value::as_f64)
    };
    if let Some(anon) = pick("anon").or_else(|| pick("rss")) {
        return Some(anon.max(0.0));
    }
    let usage = mem.get("usage")?.as_f64()?;
    let cache = pick("cache")
        .or_else(|| pick("inactive_file"))
        .unwrap_or(0.0);
    Some((usage - cache).max(0.0))
}

/// Rounds to two decimals.
pub fn round2(n: f64) -> f64 {
    (n * 100.0).round() / 100.0
}

/// The sum of the other services' memory in GiB (two decimals).
pub fn sum_gb(bytes: &[f64]) -> f64 {
    round2(bytes.iter().sum::<f64>() / GIB)
}

#[cfg(feature = "native-backends")]
pub use sampler::{docker_facts, spawn};

#[cfg(feature = "native-backends")]
mod sampler {
    use super::{anon_bytes, limit_gb, round2, sum_gb, EngineFacts};
    use crate::backend_stats::DockerApi;
    use crate::host::HostHistory;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    /// One refresh a minute.
    pub const INTERVAL: Duration = Duration::from_secs(60);
    /// One Docker read.
    const READ_DEADLINE: Duration = Duration::from_secs(8);
    /// At most this many containers are read per refresh.
    const MAX_CONTAINERS: usize = 256;

    async fn read_json(docker: &dyn DockerApi, path: &str) -> Option<serde_json::Value> {
        let raw = tokio::time::timeout(READ_DEADLINE, docker.get(path))
            .await
            .ok()?
            .ok()?;
        if !(200..300).contains(&raw.status) {
            return None;
        }
        serde_json::from_slice(&raw.body).ok()
    }

    fn id_ok(id: &str) -> bool {
        !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
    }

    /// The engine containers' limit (the smallest) and the other running containers' memory, both
    /// in GiB. `None` when the container list cannot be read.
    pub async fn docker_facts(
        docker: &dyn DockerApi,
        engines: &[String],
    ) -> Option<(Option<f64>, Option<f64>)> {
        let list = read_json(docker, "/containers/json?all=true&limit=1025&size=false").await?;
        let list = list.as_array()?;
        let mut limit: Option<f64> = None;
        let mut others: Vec<f64> = Vec::new();
        for container in list.iter().take(MAX_CONTAINERS) {
            let Some(id) = container.get("Id").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if !id_ok(id) {
                continue;
            }
            let name = container
                .get("Names")
                .and_then(serde_json::Value::as_array)
                .and_then(|n| n.first())
                .and_then(serde_json::Value::as_str)
                .map(|n| n.trim_start_matches('/'))
                .unwrap_or_default();
            if engines.iter().any(|e| e == name) {
                if let Some(inspect) = read_json(docker, &format!("/containers/{id}/json")).await {
                    if let Some(gb) = limit_gb(&inspect) {
                        limit = Some(limit.map_or(gb, |l| l.min(gb)));
                    }
                }
                continue;
            }
            let running =
                container.get("State").and_then(serde_json::Value::as_str) == Some("running");
            if !running {
                continue;
            }
            if let Some(stats) =
                read_json(docker, &format!("/containers/{id}/stats?stream=false")).await
            {
                if let Some(bytes) = anon_bytes(&stats) {
                    others.push(bytes);
                }
            }
        }
        Some((limit.map(round2), Some(sum_gb(&others))))
    }

    /// The sampler: the facts are refreshed at once and then every minute, and published on the
    /// host answer. A failed Docker read keeps the last good Docker figures; the GPU list is
    /// re-read each time (a card change shows up).
    pub fn spawn(
        history: Arc<tokio::sync::Mutex<HostHistory>>,
        docker: Arc<dyn DockerApi>,
        engines: Vec<String>,
        drm: PathBuf,
        env: Option<String>,
    ) -> tokio::task::JoinHandle<()> {
        crate::work::spawn(async move {
            let mut last: Option<(Option<f64>, Option<f64>)> = None;
            let mut interval = tokio::time::interval(INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let (root, list) = (drm.clone(), env.clone());
                let gpus = crate::work::spawn_blocking(move || super::gpus(&root, list.as_deref()))
                    .await
                    .ok()
                    .flatten();
                if let Some(facts) = docker_facts(docker.as_ref(), &engines).await {
                    last = Some(facts);
                }
                let (engine_mem_limit_gb, other_services_gb) = last.unwrap_or((None, None));
                history.lock().await.set_engine(EngineFacts {
                    gpus,
                    engine_mem_limit_gb,
                    other_services_gb,
                });
            }
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use serde_json::json;

    const BAR2_16G: &str = "0x00000000d0000000 0x00000000d0ffffff 0x0000000000040200\n\
0x0000000000000000 0x0000000000000000 0x0000000000000000\n\
0x0000001800000000 0x0000001bffffffff 0x000000000014220c\n";

    #[test]
    fn bar2_is_the_third_line_in_mib() {
        assert_eq!(bar2_mib(BAR2_16G), Some(16384));
        assert_eq!(bar2_mib("0x0 0x0 0x0\n"), None);
        // A 2 MiB BAR2 is read as 2 (the 1 GiB floor is the caller's).
        assert_eq!(
            bar2_mib("0x0 0x1fffff 0x0\n0x0 0x0 0x0\n0x0 0x1fffff 0x0\n"),
            Some(2)
        );
        assert_eq!(bar2_mib("garbage\n\nnot hex\n"), None);
    }

    #[test]
    fn the_environment_list_is_strict() {
        assert_eq!(parse_env_mib("16303,16303"), Some(vec![16303, 16303]));
        assert_eq!(parse_env_mib(" 16303 , 8000 "), Some(vec![16303, 8000]));
        for bad in ["", "0", "-1", "16303,", "a,b", "16303;16303"] {
            assert_eq!(parse_env_mib(bad), None, "{bad:?}");
        }
    }

    fn card(root: &Path, name: &str, resource: &str) {
        let device = root.join(name).join("device");
        std::fs::create_dir_all(&device).unwrap();
        std::fs::write(device.join("resource"), resource).unwrap();
    }

    #[test]
    fn two_cards_by_bar2_and_the_environment_wins() {
        let dir = tempfile::tempdir().unwrap();
        card(dir.path(), "card0", BAR2_16G);
        card(dir.path(), "card1", BAR2_16G);
        // A connector entry and a render node are not cards; an integrated GPU's small BAR2 is not counted.
        std::fs::create_dir_all(dir.path().join("card0-DP-1")).unwrap();
        std::fs::create_dir_all(dir.path().join("renderD128")).unwrap();
        card(
            dir.path(),
            "card2",
            "0x0 0x1fffff 0x0\n0x0 0x0 0x0\n0x0 0x1fffff 0x0\n",
        );
        let by_bar = gpus(dir.path(), None).unwrap();
        assert_eq!(
            by_bar
                .iter()
                .map(|g| (g.id.as_str(), g.vram_total_mib, g.source))
                .collect::<Vec<_>>(),
            [("card0", 16384, "bar"), ("card1", 16384, "bar")]
        );
        let by_env = gpus(dir.path(), Some("16303,16303")).unwrap();
        assert_eq!(
            by_env
                .iter()
                .map(|g| (g.id.as_str(), g.vram_total_mib, g.source))
                .collect::<Vec<_>>(),
            [("card0", 16303, "env"), ("card1", 16303, "env")]
        );
        // An unusable list is no reading: the cards answer.
        assert_eq!(gpus(dir.path(), Some("x")).unwrap().len(), 2);
    }

    #[test]
    fn no_cards_is_empty_but_no_drm_tree_is_unknown() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(gpus(dir.path(), None), Some(Vec::new()));
        assert_eq!(gpus(&dir.path().join("missing"), None), None);
        // The list from the environment stands even without a DRM tree.
        let g = gpus(&dir.path().join("missing"), Some("8192")).unwrap();
        assert_eq!((g[0].id.as_str(), g[0].vram_total_mib), ("gpu0", 8192));
    }

    #[test]
    fn the_container_figures() {
        assert_eq!(
            limit_gb(&json!({"HostConfig": {"Memory": 42949672960u64}})),
            Some(40.0)
        );
        assert_eq!(limit_gb(&json!({"HostConfig": {"Memory": 0}})), None);
        assert_eq!(limit_gb(&json!({})), None);
        let gib = 1024.0 * 1024.0 * 1024.0;
        assert_eq!(
            anon_bytes(
                &json!({"memory_stats": {"usage": 3.0*gib, "stats": {"anon": 2.0*gib, "cache": gib}}})
            ),
            Some(2.0 * gib)
        );
        assert_eq!(
            anon_bytes(
                &json!({"memory_stats": {"usage": 3.0*gib, "stats": {"inactive_file": gib}}})
            ),
            Some(2.0 * gib)
        );
        assert_eq!(
            anon_bytes(&json!({"memory_stats": {"stats": {"rss": gib}}})),
            Some(gib)
        );
        assert_eq!(anon_bytes(&json!({"memory_stats": {}})), None);
        assert_eq!(sum_gb(&[4.7 * gib, 2.0 * gib, 3.8 * gib]), 10.5);
    }

    #[test]
    fn the_answer_is_additive() {
        let none = serde_json::to_value(EngineFacts::default()).unwrap();
        assert_eq!(none, json!({}));
        let facts = EngineFacts {
            gpus: Some(vec![GpuFact {
                id: "card0".into(),
                pci: Some("0000:04:00.0".into()),
                vram_total_mib: 16303,
                source: "env",
            }]),
            engine_mem_limit_gb: Some(40.0),
            other_services_gb: Some(10.5),
        };
        assert_eq!(
            serde_json::to_value(&facts).unwrap(),
            json!({
                "gpus": [{"id": "card0", "pci": "0000:04:00.0", "vram_total_mib": 16303, "source": "env"}],
                "engine_mem_limit_gb": 40.0,
                "other_services_gb": 10.5
            })
        );
    }
}
