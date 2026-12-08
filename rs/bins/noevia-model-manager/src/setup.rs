//! Models asked to be set up a certain way. A download with `placement` keeps one record per model
//! section under `DATA_DIR/model-setup/`. The safe-defaults write reads it, so the placement and the
//! card's settings go into models.ini, and the auto-tune queue lists it. Nothing here starts, loads
//! or promotes a model.

use crate::downloads::Planned;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The most records kept; the oldest go first.
pub const MAX_RECORDS: usize = 200;
const MAX_RECORD_BYTES: u64 = 32 * 1024;

/// One record.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub section: String,
    pub repo: String,
    /// The model file's path in the repository (the first shard of a split model).
    pub file: String,
    pub mode: String,
    /// Seconds since the epoch.
    pub created_at: u64,
    /// What the safe-defaults write did: `{fits, problem, keys}`.
    pub applied: Option<Value>,
    /// The card's facts as read then.
    pub card: Option<Value>,
}

impl Setup {
    pub fn view(&self) -> Value {
        json!({
            "section": self.section,
            "repo": self.repo,
            "file": self.file,
            "mode": self.mode,
            "createdAt": self.created_at,
            "applied": self.applied,
            "card": self.card,
        })
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let v: Value = serde_json::from_slice(bytes).ok()?;
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let object = |k: &str| v.get(k).filter(|x| x.is_object()).cloned();
        Some(Self {
            section: text("section")?,
            repo: text("repo")?,
            file: text("file")?,
            mode: text("mode")?,
            created_at: v.get("createdAt").and_then(Value::as_u64)?,
            applied: object("applied"),
            card: object("card"),
        })
    }
}

/// A section name that is also a safe file name.
fn plain(section: &str) -> bool {
    !section.is_empty()
        && section.len() <= 200
        && !section.starts_with('.')
        && section
            .chars()
            .all(|c| !matches!(c, '/' | '\\' | '\0' | '\n' | '\r'))
}

/// The section a downloaded file is set up under (the web's `sectionFor`): the file name without
/// `.gguf` and the shard suffix. `None` for a later shard, a projector, a draft head or anything
/// that is not a GGUF.
pub fn section_for(path: &str) -> Option<String> {
    let name = path.rsplit('/').next()?;
    if !name.to_ascii_lowercase().ends_with(".gguf")
        || name.to_ascii_lowercase().contains("mmproj")
        || model_autoconfig::files::looks_like_draft(name)
    {
        return None;
    }
    let mut stem = name.get(..name.len().checked_sub(5)?)?;
    if let Some((head, total)) = stem.rsplit_once("-of-") {
        if let Some((head, part)) = head.rsplit_once('-') {
            let digits = |s: &str| s.len() == 5 && s.bytes().all(|b| b.is_ascii_digit());
            if digits(part) && digits(total) {
                if part != "00001" {
                    return None;
                }
                stem = head;
            }
        }
    }
    plain(stem).then(|| stem.to_owned())
}

/// The records a repository download with a placement leaves: one per model file it queued.
pub fn records(jobs: &[Planned], mode: &str, now: u64) -> Vec<Setup> {
    jobs.iter()
        .filter_map(|job| {
            let (_, file) = job.url.split_once("/resolve/main/")?;
            Some(Setup {
                section: section_for(&job.filename)?,
                repo: job.repo_id.clone(),
                file: file.to_owned(),
                mode: mode.to_owned(),
                created_at: now,
                applied: None,
                card: None,
            })
        })
        .collect()
}

/// The placement's options for the safe-defaults section. Threads are left to the engine (this
/// service cannot see which cores the engine may use). When the safe defaults already chose
/// speculative decoding (a draft head beside the model), the plan's choice does not replace it.
pub fn overlay(plan: &Value, has_spec: bool) -> Vec<(String, String)> {
    if plan.get("fits").and_then(Value::as_bool) != Some(true) {
        return Vec::new();
    }
    plan.get("preset")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(k, _)| !matches!(k.as_str(), "threads" | "threads-batch" | "model"))
        .filter(|(k, _)| !(has_spec && k.starts_with("spec-")))
        .filter_map(|(k, v)| {
            let v = v.as_str()?;
            // One line per option in models.ini: a value never starts another.
            // The safe defaults call this one `ngl`; llama.cpp takes both names, so only one is written.
            let k = if k == "n-gpu-layers" { "ngl" } else { k };
            (!v.is_empty() && !v.contains(['\n', '\r', '\0'])).then(|| (k.to_owned(), v.to_owned()))
        })
        .collect()
}

/// A record and the plan worked out for it, ready to be laid over the safe defaults.
#[derive(Clone, Debug)]
pub struct Asked {
    pub setup: Setup,
    pub plan: Result<Value, &'static str>,
}

impl Asked {
    /// Why the placement was not applied.
    fn problem(&self) -> Option<String> {
        match &self.plan {
            Err(message) => Some((*message).to_owned()),
            Ok(plan) if plan.get("fits").and_then(Value::as_bool) == Some(true) => None,
            Ok(plan) => Some(
                plan.get("problem")
                    .and_then(Value::as_str)
                    .unwrap_or("It does not fit this machine; the safe defaults were kept.")
                    .to_owned(),
            ),
        }
    }

    /// The options to lay over the safe defaults.
    pub fn options(&self, has_spec: bool) -> Vec<(String, String)> {
        match &self.plan {
            Ok(plan) => overlay(plan, has_spec),
            Err(_) => Vec::new(),
        }
    }

    /// What the safe-defaults answer says as `placement`.
    pub fn note(&self, keys: &[String]) -> Value {
        json!({"mode": self.setup.mode, "applied": !keys.is_empty(), "problem": self.problem()})
    }

    /// The record after the write.
    pub fn done(&self, keys: &[String]) -> Setup {
        let mut setup = self.setup.clone();
        setup.applied = Some(json!({
            "fits": !keys.is_empty(),
            "problem": self.problem(),
            "keys": keys,
        }));
        setup.card = self
            .plan
            .as_ref()
            .ok()
            .and_then(|p| p.get("card"))
            .filter(|c| c.is_object())
            .cloned();
        setup
    }
}

/// The records on disk.
#[derive(Clone, Debug)]
pub struct Setups {
    dir: PathBuf,
}

impl Setups {
    /// `data` is `DATA_DIR`.
    pub fn new(data: &Path) -> Self {
        Self {
            dir: data.join("model-setup"),
        }
    }

    fn path(&self, section: &str) -> Option<PathBuf> {
        plain(section).then(|| self.dir.join(format!("{section}.json")))
    }

    fn read(path: &Path) -> Option<Setup> {
        let meta = std::fs::symlink_metadata(path).ok()?;
        if !meta.is_file() || meta.len() > MAX_RECORD_BYTES {
            return None;
        }
        Setup::parse(&std::fs::read(path).ok()?)
    }

    pub fn get(&self, section: &str) -> Option<Setup> {
        Self::read(&self.path(section)?).filter(|s| s.section == section)
    }

    /// Writes one record whole. `false`: not written.
    pub fn save(&self, setup: &Setup) -> bool {
        use std::io::Write;
        let Some(path) = self.path(&setup.section) else {
            return false;
        };
        let bytes = setup.view().to_string();
        if bytes.len() as u64 > MAX_RECORD_BYTES || std::fs::create_dir_all(&self.dir).is_err() {
            return false;
        }
        let Ok(mut file) = tempfile::NamedTempFile::new_in(&self.dir) else {
            return false;
        };
        let written = file.write_all(bytes.as_bytes()).is_ok() && file.persist(&path).is_ok();
        if written {
            for old in self.list().into_iter().skip(MAX_RECORDS) {
                if let Some(path) = self.path(&old.section) {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        written
    }

    /// Newest first.
    pub fn list(&self) -> Vec<Setup> {
        let mut out: Vec<Setup> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .take(MAX_RECORDS * 2)
            .filter_map(|p| Self::read(&p))
            .collect();
        out.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| a.section.cmp(&b.section))
        });
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn sections_are_named_as_the_web_names_them() {
        for (path, want) in [
            ("main/Model-A-Q4_K_M.gguf", Some("Model-A-Q4_K_M")),
            ("m/B-Q8-00001-of-00003.gguf", Some("B-Q8")),
            ("m/B-Q8-00002-of-00003.gguf", None),
            ("m/mmproj-B-f16.gguf", None),
            ("m/README.md", None),
            ("m/.hidden.gguf", None),
        ] {
            assert_eq!(section_for(path).as_deref(), want, "{path}");
        }
    }

    #[test]
    fn a_record_round_trips_and_a_traversal_name_is_never_written() {
        let d = tempfile::tempdir().unwrap();
        let setups = Setups::new(d.path());
        let mut one = Setup {
            section: "a".into(),
            repo: "o/r".into(),
            file: "a.gguf".into(),
            mode: "all-gpus".into(),
            created_at: 5,
            applied: None,
            card: None,
        };
        assert!(setups.save(&one));
        one.applied = Some(json!({"fits":true}));
        assert!(setups.save(&one));
        assert_eq!(setups.get("a"), Some(one.clone()));
        assert_eq!(setups.list(), vec![one.clone()]);
        for bad in ["../a", "a/b", ".a", ""] {
            one.section = bad.into();
            assert!(!setups.save(&one), "{bad}");
            assert_eq!(setups.get(bad), None);
        }
    }

    #[test]
    fn only_a_fitting_plan_is_laid_over_the_safe_defaults() {
        let plan = json!({"fits":true,"preset":{
            "ctx-size":"32768","split-mode":"layer","threads":"8","spec-type":"ngram-simple",
            "temp":"0.6","n-gpu-layers":"33","bad":"1\nmodel = /x","empty":""}});
        let keys = |has_spec| {
            let mut keys: Vec<String> = overlay(&plan, has_spec)
                .into_iter()
                .map(|(k, _)| k)
                .collect();
            keys.sort();
            keys
        };
        assert_eq!(
            keys(false),
            ["ctx-size", "ngl", "spec-type", "split-mode", "temp"]
        );
        assert_eq!(keys(true), ["ctx-size", "ngl", "split-mode", "temp"]);
        assert!(overlay(&json!({"fits":false,"preset":{"ctx-size":"1"}}), false).is_empty());
    }
}
