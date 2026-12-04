//! The admission rule (plan §D, contract §1 `429 busy`): a new CLI process is refused while the
//! container is above 80% of its memory limit, the host above 70% of its RAM, or the cli's
//! concurrent-process cap is reached.

use crate::config::Admission;
use cli_runner_proto::Cli;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Why a process was refused (for the log only; the caller sees `busy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    Container,
    Host,
    Processes,
}

/// Held while a CLI process runs; gives its slot back when dropped.
pub struct Permit {
    counts: Arc<Mutex<BTreeMap<Cli, usize>>>,
    cli: Cli,
}

impl Drop for Permit {
    fn drop(&mut self) {
        if let Ok(mut m) = self.counts.lock() {
            if let Some(n) = m.get_mut(&self.cli) {
                *n = n.saturating_sub(1);
            }
        }
    }
}

pub struct Gate {
    rule: Admission,
    counts: Arc<Mutex<BTreeMap<Cli, usize>>>,
}

fn read_u64(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Percent of the container's memory limit in use, if both are known.
pub fn container_pct(rule: &Admission) -> Option<u64> {
    let used = read_u64(&rule.cgroup_dir.join("memory.current"))?;
    let limit = read_u64(&rule.cgroup_dir.join("memory.max")).or(rule.limit_bytes)?;
    (limit > 0).then(|| used.saturating_mul(100) / limit)
}

/// Percent of the host's RAM in use (`MemTotal - MemAvailable`).
pub fn host_pct(meminfo: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(meminfo).ok()?;
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|n| n.parse::<u64>().ok())
    };
    let total = field("MemTotal:")?;
    let avail = field("MemAvailable:")?;
    (total > 0).then(|| total.saturating_sub(avail).saturating_mul(100) / total)
}

impl Gate {
    pub fn new(rule: Admission) -> Gate {
        Gate {
            rule,
            counts: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    /// A slot for one more `cli` process, or why not.
    pub fn admit(&self, cli: Cli) -> Result<Permit, Busy> {
        if container_pct(&self.rule).is_some_and(|p| p > self.rule.container_pct) {
            return Err(Busy::Container);
        }
        if host_pct(&self.rule.meminfo).is_some_and(|p| p > self.rule.host_pct) {
            return Err(Busy::Host);
        }
        let cap = self.rule.max_procs.get(&cli).copied().unwrap_or(1);
        let mut m = self.counts.lock().map_err(|_| Busy::Processes)?;
        let n = m.entry(cli).or_insert(0);
        if *n >= cap {
            return Err(Busy::Processes);
        }
        *n += 1;
        Ok(Permit {
            counts: Arc::clone(&self.counts),
            cli,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn rule(dir: &Path) -> Admission {
        Admission {
            cgroup_dir: dir.join("cg"),
            meminfo: dir.join("meminfo"),
            limit_bytes: None,
            container_pct: 80,
            host_pct: 70,
            max_procs: BTreeMap::from([(Cli::Claude, 2), (Cli::Agy, 1)]),
        }
    }

    fn write(p: PathBuf, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    #[test]
    fn memory_and_process_caps_refuse() {
        let t = tempfile::tempdir().unwrap();
        let g = Gate::new(rule(t.path()));
        // Nothing readable: no memory verdict, only the process cap.
        let a = g.admit(Cli::Claude).unwrap();
        let _b = g.admit(Cli::Claude).unwrap();
        assert_eq!(g.admit(Cli::Claude).err(), Some(Busy::Processes));
        drop(a);
        let _c = g.admit(Cli::Claude).unwrap();
        write(
            t.path().join("meminfo"),
            "MemTotal: 1000 kB\nMemAvailable: 200 kB\n",
        );
        assert_eq!(g.admit(Cli::Agy).err(), Some(Busy::Host));
        write(
            t.path().join("meminfo"),
            "MemTotal: 1000 kB\nMemAvailable: 400 kB\n",
        );
        write(t.path().join("cg/memory.current"), "81\n");
        write(t.path().join("cg/memory.max"), "100\n");
        assert_eq!(g.admit(Cli::Agy).err(), Some(Busy::Container));
        write(t.path().join("cg/memory.current"), "80\n");
        assert!(g.admit(Cli::Agy).is_ok());
    }
}
