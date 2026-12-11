//! Noevia's thin link to the autoengine planner (owner 2026-11-18: the model engine and its
//! tuning are the autoengine's; Noevia only calls it).
//!
//! Three parts, each small:
//! - [`PlanCommand`] / [`run_plan`]: `ae-plan plan GGUF --hw FILE --rules FILE --images LIST
//!   --no-reference [--ctx N]` as a fixed argv (no shell), in its own process group, killed with
//!   the group at the deadline, stdout capped, stderr never logged (it may name paths).
//! - [`Plan::parse`] / [`Plan::choose`]: the planner's JSON (bounded) and the candidate Noevia
//!   applies: the planner's own `best-predicted` (or a later `measured-best`) llama.cpp candidate
//!   that fits, else its `reference`.
//! - [`preset_options`]: that candidate as the router's editable preset options
//!   (`ctx-size`, `flash-attn`, `cache-type-k/v`, `batch-size`, `ubatch-size`, `spec-*`,
//!   `split-mode`, `main-gpu`, `tensor-split`, `n-cpu-moe`, `threads`), plus the
//!   card's recommended sampling (noevia#3068) as `temp`/`top-p`/`top-k`/`min-p`/`repeat-penalty`.
//!   Levers the preset cannot carry (a device subset it cannot name, a draft model file) are returned as [`Unapplied`] names, never silently dropped.
//!
//! Nothing here loads a model or touches a GPU: the planner reads GGUF headers and the hardware
//! document only.

use serde_json::Value;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The most plan JSON read from the planner's stdout; more is a refusal ([`RunError::TooLarge`]).
pub const MAX_PLAN_BYTES: usize = 4 * 1024 * 1024;
/// The most candidates considered (the planner's budget is 3; anything larger is not its output).
pub const MAX_CANDIDATES: usize = 16;
/// The default deadline of one planner run.
pub const PLAN_TIMEOUT: Duration = Duration::from_secs(120);
/// How long the stdout reader is waited for after the planner (and its group) ended.
const READER_GRACE: Duration = Duration::from_secs(2);
/// The largest context a candidate may ask for (2^21 tokens); larger is a malformed plan.
pub const MAX_CTX: u64 = 1 << 21;
/// Speculative types the preset may carry, as the planner names them.
const SPEC_TYPES: &[&str] = &["draft-mtp"];
/// KV cache types the router accepts in `cache-type-k/v`.
const KV_TYPES: &[&str] = &["f32", "f16", "bf16", "q8_0", "q5_1", "q5_0", "q4_1", "q4_0"];

/// One planner run's arguments. Every path is passed as its own argument; nothing is joined into
/// a shell line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanCommand {
    /// The `ae-plan` executable (absolute).
    pub bin: PathBuf,
    /// The model file, as the planner resolves it (relative to its models root, or absolute
    /// under it).
    pub gguf: String,
    /// The hardware document (`--hw`); `None` lets the planner probe the host.
    pub hw: Option<PathBuf>,
    /// The planner's rules (`--rules`); `None` uses the planner's own default.
    pub rules: Option<PathBuf>,
    /// Engine images the plan may use (`--images`), e.g. `prod`.
    pub images: Vec<String>,
    /// A context to plan for (`--ctx`).
    pub ctx: Option<u64>,
    /// Where `gguf` is read from (the planner's `AE_MODELS_ROOT`; its default otherwise).
    pub models_root: Option<PathBuf>,
}

impl PlanCommand {
    /// The argv after the executable.
    pub fn args(&self) -> Vec<String> {
        let mut a = vec!["plan".to_owned(), self.gguf.clone()];
        if let Some(hw) = &self.hw {
            a.push("--hw".to_owned());
            a.push(hw.display().to_string());
        }
        if let Some(rules) = &self.rules {
            a.push("--rules".to_owned());
            a.push(rules.display().to_string());
        }
        if !self.images.is_empty() {
            a.push("--images".to_owned());
            a.push(self.images.join(","));
        }
        a.push("--no-reference".to_owned());
        if let Some(ctx) = self.ctx {
            a.push("--ctx".to_owned());
            a.push(ctx.to_string());
        }
        a
    }

    /// Refuses a model name the planner could read as an option or that leaves its root.
    pub fn check(&self) -> Result<(), RunError> {
        let g = &self.gguf;
        let bad = g.is_empty()
            || g.len() > 1024
            || g.starts_with('-')
            || g.contains('\0')
            || g.contains('\n')
            || Path::new(g)
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir));
        if bad || !g.ends_with(".gguf") {
            return Err(RunError::BadModel);
        }
        if !self.bin.is_absolute() {
            return Err(RunError::NotInstalled);
        }
        for i in &self.images {
            if i.is_empty()
                || i.len() > 128
                || !i
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:-/@".contains(&b))
            {
                return Err(RunError::BadArgument);
            }
        }
        if self.ctx.is_some_and(|c| c == 0 || c > MAX_CTX) {
            return Err(RunError::BadArgument);
        }
        Ok(())
    }
}

/// Why a planner run gave no plan. Messages are fixed text: no paths, no planner output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunError {
    /// The executable is missing (`ENOENT`).
    NotInstalled,
    /// Starting the executable failed for another reason (e.g. permission denied, busy text file,
    /// resource limits, or an unreadable binary).
    SpawnFailed,
    /// The model name is not a plain `.gguf` path under the models root.
    BadModel,
    /// An image name or context is out of bounds.
    BadArgument,
    /// The planner ran past its deadline (its process group was killed).
    Timeout,
    /// The planner wrote more than [`MAX_PLAN_BYTES`].
    TooLarge,
    /// The planner exited non-zero.
    Failed(Option<i32>),
    /// The planner's stdout was not a plan.
    Malformed,
    /// It was cancelled.
    Cancelled,
}

impl RunError {
    pub fn message(&self) -> &'static str {
        match self {
            RunError::NotInstalled => "The tuning engine is not installed on this server.",
            RunError::SpawnFailed => "The tuning engine could not be started.",
            RunError::BadModel => "That model cannot be tuned.",
            RunError::BadArgument => "The tuning request is out of range.",
            RunError::Timeout => "The tuning engine did not answer in time.",
            RunError::TooLarge | RunError::Malformed => {
                "The tuning engine gave an unreadable plan."
            }
            RunError::Failed(_) => "The tuning engine could not plan this model.",
            RunError::Cancelled => "Auto-tune was cancelled.",
        }
    }
}

/// Runs the planner and returns its stdout. `cancelled` is polled while it runs; when it turns
/// true (or the deadline passes) the process group gets SIGTERM, then SIGKILL after a short grace,
/// and the reader threads are joined before this returns.
pub fn run_plan(
    cmd: &PlanCommand,
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, RunError> {
    cmd.check()?;
    let mut child = Command::new(&cmd.bin)
        .args(cmd.args())
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .envs(
            cmd.models_root
                .iter()
                .map(|r| ("AE_MODELS_ROOT", r.as_os_str())),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => RunError::NotInstalled,
            _ => RunError::SpawnFailed,
        })?;
    let pid = rustix::process::Pid::from_child(&child);
    let Some(mut out) = child.stdout.take() else {
        kill_group(pid);
        let _ = child.wait();
        return Err(RunError::SpawnFailed);
    };
    let overflow = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let over = std::sync::Arc::clone(&overflow);
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let r = (&mut out)
            .take(MAX_PLAN_BYTES as u64 + 1)
            .read_to_end(&mut buf);
        if buf.len() > MAX_PLAN_BYTES {
            over.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let _ = done_tx.send((r.is_ok(), buf));
    });
    let start = Instant::now();
    let outcome: Result<std::process::ExitStatus, RunError> = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(_) => break Err(RunError::Failed(None)),
        }
        if overflow.load(std::sync::atomic::Ordering::SeqCst) {
            break Err(RunError::TooLarge);
        }
        if cancelled() {
            break Err(RunError::Cancelled);
        }
        if start.elapsed() >= timeout {
            break Err(RunError::Timeout);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if outcome.is_err() {
        kill_group(pid);
        let _ = child.wait();
    } else {
        // The leader exited; anything it left in the group goes too.
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    // Bounded: a process that left the group could hold the pipe open; it is not waited for.
    let (read_ok, buf) = done_rx
        .recv_timeout(READER_GRACE)
        .unwrap_or((false, Vec::new()));
    let status = outcome?;
    if buf.len() > MAX_PLAN_BYTES {
        return Err(RunError::TooLarge);
    }
    if !status.success() {
        return Err(RunError::Failed(status.code()));
    }
    if !read_ok {
        return Err(RunError::Malformed);
    }
    String::from_utf8(buf).map_err(|_| RunError::Malformed)
}

fn kill_group(p: rustix::process::Pid) {
    let _ = rustix::process::kill_process_group(p, rustix::process::Signal::TERM);
    std::thread::sleep(Duration::from_millis(200));
    let _ = rustix::process::kill_process_group(p, rustix::process::Signal::KILL);
}

/// One planner candidate, as far as Noevia reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub label: String,
    pub role: String,
    pub engine: String,
    pub ctx: Option<u64>,
    pub batch: Option<u64>,
    pub ubatch: Option<u64>,
    pub fa: Option<bool>,
    pub kv_type: Option<String>,
    pub kv_offload: Option<bool>,
    pub n_cpu_moe: u64,
    /// `tensor_split`; `Some` and empty when the planner's value could not be read.
    pub tensor_split: Option<Vec<u64>>,
    /// `devices`, by index; an unreadable entry is [`u32::MAX`].
    pub devices: Vec<u32>,
    pub threads: Option<u64>,
    /// `spec.type` and `spec.n_max`, and whether it names a draft model file.
    pub spec: Option<(String, Option<u64>, bool)>,
    /// The candidate sets environment variables for the engine (`env`, not empty).
    pub env: bool,
    pub fit: bool,
    /// Predicted decode and prompt tokens per second.
    pub tg: Option<f64>,
    pub pp: Option<f64>,
}

/// The planner's document, as far as Noevia reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub model: String,
    pub candidates: Vec<Candidate>,
}

fn short(v: &Value, max: usize) -> Option<String> {
    v.as_str()
        .filter(|s| s.len() <= max && !s.contains(['\n', '\r', '\0']))
        .map(str::to_owned)
}

fn count(v: &Value) -> Option<u64> {
    v.as_u64()
}

fn rate(v: &Value) -> Option<f64> {
    v.as_f64().filter(|r| r.is_finite() && *r >= 0.0)
}

impl Candidate {
    /// The devices, tensor split and CPU expert layers as preset options (an empty value removes
    /// the line, so an earlier plan's split cannot outlive this one). `None` when the preset
    /// cannot say it: a device subset that is not one card or the first N, a split with one card,
    /// or a value out of range. Nothing is returned for a plan that names none of them.
    pub fn placement(&self) -> Option<Vec<(&'static str, String)>> {
        let first_n = self
            .devices
            .iter()
            .enumerate()
            .all(|(i, d)| i == *d as usize);
        let (mode, main) = match self.devices.as_slice() {
            [] => ("", String::new()),
            [d] if *d <= 15 => ("none", d.to_string()),
            many if first_n && many.len() <= 16 => ("layer", String::new()),
            _ => return None,
        };
        let split = match &self.tensor_split {
            None => String::new(),
            Some(s)
                if mode != "none"
                    && (1..=16).contains(&s.len())
                    && s.iter().all(|n| *n <= 100_000)
                    && s.iter().any(|n| *n > 0) =>
            {
                s.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
            }
            Some(_) => return None,
        };
        if self.n_cpu_moe > 999 {
            return None;
        }
        if self.devices.is_empty() && split.is_empty() && self.n_cpu_moe == 0 {
            return Some(Vec::new());
        }
        let experts = match self.n_cpu_moe {
            0 => String::new(),
            n => n.to_string(),
        };
        Some(vec![
            ("split-mode", mode.to_owned()),
            ("main-gpu", main),
            ("tensor-split", split),
            ("n-cpu-moe", experts),
        ])
    }

    /// Whether the preset carries every lever the plan's fit depends on: its placement
    /// ([`Candidate::placement`]) and the KV cache on the device. Applying such a candidate
    /// without them could make the model no longer fit, so it is never applied in part.
    pub fn applicable(&self) -> bool {
        self.placement().is_some() && self.kv_offload != Some(false)
    }

    fn read(v: &Value) -> Option<Candidate> {
        let o = v.as_object()?;
        let get = |k: &str| o.get(k).unwrap_or(&Value::Null);
        let predicted = get("predicted");
        let spec = match get("spec") {
            Value::Null => None,
            Value::Object(s) => Some((
                short(s.get("type")?, 64)?,
                s.get("n_max").and_then(Value::as_u64),
                s.get("model").is_some_and(|m| !m.is_null()),
            )),
            _ => return None,
        };
        Some(Candidate {
            label: short(get("label"), 128).unwrap_or_default(),
            role: short(get("role"), 128).unwrap_or_default(),
            engine: short(get("engine"), 64)?,
            ctx: count(get("ctx")).filter(|c| *c > 0 && *c <= MAX_CTX),
            batch: count(get("batch")).filter(|b| *b > 0 && *b <= 1 << 20),
            ubatch: count(get("ubatch")).filter(|b| *b > 0 && *b <= 1 << 20),
            fa: get("fa").as_bool(),
            kv_type: short(get("kv_type"), 16),
            kv_offload: get("kv_offload").as_bool(),
            n_cpu_moe: count(get("n_cpu_moe")).unwrap_or(0),
            tensor_split: match get("tensor_split") {
                Value::Null => None,
                Value::Array(a) if a.is_empty() => None,
                Value::Array(a) => Some(
                    a.iter()
                        .map(Value::as_u64)
                        .collect::<Option<Vec<_>>>()
                        .filter(|v| v.len() <= 64)
                        .unwrap_or_default(),
                ),
                _ => Some(Vec::new()),
            },
            devices: get("devices")
                .as_array()
                .into_iter()
                .flatten()
                .take(64)
                .map(|d| {
                    d.as_u64()
                        .and_then(|d| u32::try_from(d).ok())
                        .unwrap_or(u32::MAX)
                })
                .collect(),
            threads: count(get("threads")),
            env: get("env").as_object().is_some_and(|e| !e.is_empty()),
            spec,
            fit: predicted.get("fit").and_then(Value::as_bool) == Some(true),
            tg: predicted.get("tg").and_then(rate),
            pp: predicted.get("pp").and_then(rate),
        })
    }
}

impl Plan {
    /// Reads the planner's stdout. Fails closed: oversized text, a non-object, a missing
    /// `candidates` array, more than [`MAX_CANDIDATES`] or a candidate without an engine is
    /// [`RunError::Malformed`].
    pub fn parse(text: &str) -> Result<Plan, RunError> {
        if text.len() > MAX_PLAN_BYTES {
            return Err(RunError::TooLarge);
        }
        let v: Value = serde_json::from_str(text).map_err(|_| RunError::Malformed)?;
        let list = v
            .get("candidates")
            .and_then(Value::as_array)
            .ok_or(RunError::Malformed)?;
        if list.len() > MAX_CANDIDATES {
            return Err(RunError::Malformed);
        }
        let candidates = list
            .iter()
            .map(Candidate::read)
            .collect::<Option<Vec<_>>>()
            .ok_or(RunError::Malformed)?;
        Ok(Plan {
            model: v
                .get("model")
                .and_then(|m| short(m, 256))
                .unwrap_or_default(),
            candidates,
        })
    }

    /// The candidate to apply: a fitting llama.cpp candidate this server's preset can carry whole
    /// ([`Candidate::applicable`]): the planner's `measured-best`, else its `best-predicted`, else
    /// the first in the planner's ranked order. `None`: nothing fits, runs on the router's engine
    /// and can be applied as it was planned (models.ini is then left as it is).
    pub fn choose(&self) -> Option<&Candidate> {
        self.choose_within(None)
    }

    /// [`Plan::choose`] among the candidates on at most `max_devices` cards.
    pub fn choose_within(&self, max_devices: Option<usize>) -> Option<&Candidate> {
        let usable = |c: &&Candidate| {
            c.fit
                && c.engine == "llamacpp"
                && c.applicable()
                && max_devices.is_none_or(|max| c.devices.len() <= max)
        };
        for role in ["measured-best", "best-predicted"] {
            if let Some(c) = self
                .candidates
                .iter()
                .filter(usable)
                .find(|c| c.role == role)
            {
                return Some(c);
            }
        }
        self.candidates.iter().find(usable)
    }

    /// Why nothing could be chosen, for the job's fixed message.
    pub fn refusal(&self) -> &'static str {
        let runnable: Vec<&Candidate> = self
            .candidates
            .iter()
            .filter(|c| c.fit && c.engine == "llamacpp")
            .collect();
        if runnable.is_empty() {
            "The tuning engine found no setting that fits this model."
        } else {
            "The tuning engine's settings for this model need levers this server's presets cannot set yet; models.ini is unchanged."
        }
    }
}

/// A lever of the chosen candidate the router's preset cannot carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unapplied {
    CpuExperts,
    TensorSplit,
    Devices,
    Threads,
    KvOffload,
    DraftModel,
    SpecType,
    KvType,
    Env,
}

impl Unapplied {
    pub fn name(self) -> &'static str {
        match self {
            Unapplied::CpuExperts => "n_cpu_moe",
            Unapplied::TensorSplit => "tensor_split",
            Unapplied::Devices => "devices",
            Unapplied::Threads => "threads",
            Unapplied::KvOffload => "kv_offload",
            Unapplied::DraftModel => "spec.model",
            Unapplied::SpecType => "spec.type",
            Unapplied::KvType => "kv_type",
            Unapplied::Env => "env",
        }
    }
}

/// Formats a sampling value as the preset writes numbers (no exponent, no trailing zeros).
fn num(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" {
        "0".to_owned()
    } else {
        s.to_owned()
    }
}

/// The chosen candidate (and a card's recommended sampling, noevia#3068) as preset options, in
/// the router's field names, plus what could not be carried. `ctx_cap` bounds the context (the
/// card's declared maximum, when known).
pub fn preset_options(
    c: &Candidate,
    card: Option<&model_card_settings::Recommended>,
    ctx_cap: Option<u64>,
) -> (Vec<(&'static str, String)>, Vec<Unapplied>) {
    let mut out = Vec::new();
    let mut not = Vec::new();
    if let Some(ctx) = c.ctx {
        let ctx = ctx_cap
            .filter(|cap| *cap > 0)
            .map_or(ctx, |cap| ctx.min(cap));
        out.push(("ctx-size", ctx.to_string()));
    }
    if let Some(fa) = c.fa {
        out.push(("flash-attn", if fa { "on" } else { "off" }.to_owned()));
    }
    match c.kv_type.as_deref() {
        Some(t) if KV_TYPES.contains(&t) => {
            out.push(("cache-type-k", t.to_owned()));
            out.push(("cache-type-v", t.to_owned()));
        }
        Some(_) => not.push(Unapplied::KvType),
        None => {}
    }
    if let Some(b) = c.batch {
        out.push(("batch-size", b.to_string()));
    }
    if let Some(b) = c.ubatch {
        out.push(("ubatch-size", b.to_string()));
    }
    if let Some((ty, n_max, draft)) = &c.spec {
        if *draft {
            not.push(Unapplied::DraftModel);
        } else if SPEC_TYPES.contains(&ty.as_str()) {
            out.push(("spec-type", ty.clone()));
            if let Some(n) = n_max.filter(|n| (1..=64).contains(n)) {
                out.push(("spec-draft-n-max", n.to_string()));
            }
        } else {
            not.push(Unapplied::SpecType);
        }
    }
    match c.placement() {
        Some(placement) => out.extend(placement),
        None => {
            if c.n_cpu_moe > 0 {
                not.push(Unapplied::CpuExperts);
            }
            if c.tensor_split.is_some() {
                not.push(Unapplied::TensorSplit);
            }
            if !c.devices.is_empty() {
                not.push(Unapplied::Devices);
            }
        }
    }
    match c.threads {
        Some(t) if (1..=512).contains(&t) => out.push(("threads", t.to_string())),
        Some(_) => not.push(Unapplied::Threads),
        None => {}
    }
    if c.env {
        not.push(Unapplied::Env);
    }
    if c.kv_offload == Some(false) {
        not.push(Unapplied::KvOffload);
    }
    if let Some(r) = card {
        if let Some(t) = r
            .temperature
            .filter(|t| t.is_finite() && (0.0..=2.0).contains(t))
        {
            out.push(("temp", num(t)));
        }
        if r.top_p.is_finite() && (0.0..=1.0).contains(&r.top_p) {
            out.push(("top-p", num(r.top_p)));
        }
        if r.top_k <= 1000 {
            out.push(("top-k", r.top_k.to_string()));
        }
        if r.min_p.is_finite() && (0.0..=1.0).contains(&r.min_p) {
            out.push(("min-p", num(r.min_p)));
        }
        if let Some(p) = r
            .repeat_penalty
            .filter(|p| p.is_finite() && (0.5..=2.0).contains(p))
        {
            out.push(("repeat-penalty", num(p)));
        }
    }
    (out, not)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argv_is_fixed_and_checked() {
        let cmd = PlanCommand {
            bin: PathBuf::from("/opt/autoengine/ae-plan"),
            gguf: "m/model.gguf".into(),
            hw: Some(PathBuf::from("/etc/ae/hw.json")),
            rules: None,
            images: vec!["prod".into()],
            ctx: Some(32768),
            models_root: None,
        };
        assert_eq!(
            cmd.args(),
            [
                "plan",
                "m/model.gguf",
                "--hw",
                "/etc/ae/hw.json",
                "--images",
                "prod",
                "--no-reference",
                "--ctx",
                "32768"
            ]
        );
        assert_eq!(cmd.check(), Ok(()));
        for bad in [
            "--save.gguf",
            "../x.gguf",
            "a/../../b.gguf",
            "x.bin",
            "",
            "a\nb.gguf",
        ] {
            let c = PlanCommand {
                gguf: bad.into(),
                ..cmd.clone()
            };
            assert_eq!(c.check(), Err(RunError::BadModel), "{bad:?}");
        }
        let c = PlanCommand {
            images: vec!["prod;rm".into()],
            ..cmd.clone()
        };
        assert_eq!(c.check(), Err(RunError::BadArgument));
        let c = PlanCommand {
            bin: PathBuf::from("ae-plan"),
            ..cmd.clone()
        };
        assert_eq!(c.check(), Err(RunError::NotInstalled));
        let c = PlanCommand {
            ctx: Some(0),
            ..cmd
        };
        assert_eq!(c.check(), Err(RunError::BadArgument));
    }

    #[test]
    fn numbers_print_plainly() {
        assert_eq!(num(0.6), "0.6");
        assert_eq!(num(1.0), "1");
        assert_eq!(num(0.0), "0");
        assert_eq!(num(0.05), "0.05");
    }
}
