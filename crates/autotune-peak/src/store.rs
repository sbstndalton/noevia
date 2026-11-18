//! The result journal: append-only JSONL, one record per finished step, candidate and run.
//!
//! A run is identified by its [`RunKey`] (run id, model sha, card revision, hardware
//! fingerprint). Its `start`, `step` and `candidate` records are the progress a later session
//! resumes from; its `done` record is the result: baseline, every step result, every candidate
//! and the chosen configuration, with timestamps. Records hold numbers, fixed codes and engine
//! flags only, never prompt or answer text.

use crate::knobs::Knobs;
use crate::steps::{Speed, StepKind, StepResult};
use hw_baseline::HardwareFacts;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;

/// Record format version.
pub const VERSION: u32 = 1;
/// A journal larger than this is refused ([`StoreError::TooLarge`]); compact it first.
pub const MAX_JOURNAL_BYTES: usize = 8 * 1024 * 1024;
/// A line longer than this is never written and is skipped when read.
pub const MAX_LINE_BYTES: usize = 256 * 1024;
/// Longest run id, model sha, card revision or hardware fingerprint.
pub const MAX_ID_BYTES: usize = 128;
/// Most step results, candidates or engine flags one record may carry.
pub const MAX_LIST: usize = 256;

/// What a journal record belongs to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunKey {
    /// The caller's id for this run. A new id starts a new run for the same model and hardware.
    pub run: String,
    pub model_sha: String,
    pub card_revision: String,
    /// [`hardware_fingerprint`].
    pub hardware: String,
}

fn id_ok(s: &str) -> bool {
    (1..=MAX_ID_BYTES).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b':' | b'-'))
}

impl RunKey {
    /// Every part is 1 to [`MAX_ID_BYTES`] bytes of `[A-Za-z0-9._:-]`.
    pub fn valid(&self) -> bool {
        id_ok(&self.run)
            && id_ok(&self.model_sha)
            && id_ok(&self.card_revision)
            && id_ok(&self.hardware)
    }
}

/// A stable name for the machine a result was measured on: sha256 over the facts that do not
/// change between boots (GPU order, memory totals and links, RAM total, CPU, engine build and
/// features). Free memory is left out, so the same machine keeps its fingerprint.
pub fn hardware_fingerprint(hw: &HardwareFacts) -> String {
    let mut s = String::from("hw-v1");
    for g in &hw.gpus {
        s.push_str(&format!(
            "|gpu:{}:{}:{}:{}",
            g.index, g.vram_total_mib, g.pcie_gen, g.pcie_width
        ));
    }
    let c = &hw.cpu;
    s.push_str(&format!(
        "|ram:{}|cpu:{}:{}:{}:{}:{}:{}",
        hw.ram_total_mib, c.cores, c.threads, c.avx2, c.avx512, c.amx, c.neon
    ));
    let e = &hw.engine;
    s.push_str(&format!(
        "|engine:{}:{:?}:{}:{}:{}",
        e.build, e.backends, e.flash_attn, e.fit, e.mtp
    ));
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Which part of the loop tried a candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    MtpTune,
    Search,
}

/// What became of a candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// Faster by the required gain and every gate still passes: the new best.
    Kept,
    NotFaster,
    LaunchFailed,
    SpeedFailed,
    QualityFailed,
    NeedleFailed,
    ToolFailed,
}

/// One candidate configuration and how it did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub phase: Phase,
    pub knobs: Knobs,
    pub verdict: Verdict,
    pub speed: Option<Speed>,
    /// [`Speed::turn_ms`] of the candidate.
    pub turn_ms: Option<f64>,
    /// The steps run on the candidate, in order (speed, then the gates it got to).
    pub steps: Vec<StepResult>,
    pub elapsed_ms: u64,
}

/// How the run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// A whole round of the search found nothing faster: the best configuration is the peak.
    Peak,
    /// The candidate budget ran out; the best so far is kept.
    CandidateBudget,
    /// The time budget ran out; the best so far is kept.
    TimeBudget,
    /// A required baseline step (smoke, speed, quality) failed; there is no best configuration.
    Failed,
}

/// The result of a run: the `done` record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub outcome: Outcome,
    /// With [`Outcome::Failed`]: the step that failed.
    pub failed_step: Option<StepKind>,
    pub baseline: Knobs,
    pub baseline_args: Vec<String>,
    pub ctx: u64,
    /// The card sampling the quality, needle and tool steps sent, by the engine's field names.
    pub sampling: BTreeMap<String, f64>,
    pub reasoning: bool,
    /// The chosen configuration (the baseline's when nothing better was kept).
    pub best: Knobs,
    pub best_args: Vec<String>,
    pub baseline_speed: Option<Speed>,
    pub best_speed: Option<Speed>,
    /// Every baseline step, in order.
    pub steps: Vec<StepResult>,
    /// Every candidate, in the order tried.
    pub candidates: Vec<Candidate>,
    pub started_ms: u64,
    pub finished_ms: u64,
    /// Time spent on steps and candidates over all sessions of the run.
    pub spent_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "kebab-case")]
pub enum Event {
    Start {
        baseline: Knobs,
        baseline_args: Vec<String>,
        ctx: u64,
    },
    Step {
        result: StepResult,
    },
    Candidate(Candidate),
    Done(Summary),
}

/// One journal line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub v: u32,
    pub key: RunKey,
    pub seq: u64,
    pub at_ms: u64,
    pub event: Event,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// The journal text is over [`MAX_JOURNAL_BYTES`].
    TooLarge,
    /// A record would be over [`MAX_LINE_BYTES`] or could not be encoded.
    Encode,
    /// The writer failed.
    Io(std::io::ErrorKind),
}

fn steps_ok(steps: &[StepResult]) -> bool {
    steps.len() <= MAX_LIST
        && steps.iter().all(|s| {
            s.speed.is_none_or(|v| v.valid())
                && s.field.as_ref().is_none_or(|f| f.len() <= MAX_ID_BYTES)
        })
}

fn args_ok(args: &[String]) -> bool {
    args.len() <= MAX_LIST && args.iter().all(|a| a.len() <= MAX_ID_BYTES)
}

fn candidate_ok(c: &Candidate) -> bool {
    c.knobs.valid()
        && c.speed.is_none_or(|v| v.valid())
        && c.turn_ms.is_none_or(|t| t.is_finite() && t > 0.0)
        && steps_ok(&c.steps)
}

impl Record {
    /// Whether every value is within its bound. Journal lines that are not are skipped.
    pub fn valid(&self) -> bool {
        self.v == VERSION
            && self.key.valid()
            && match &self.event {
                Event::Start {
                    baseline,
                    baseline_args,
                    ..
                } => baseline.valid() && args_ok(baseline_args),
                Event::Step { result } => steps_ok(std::slice::from_ref(result)),
                Event::Candidate(c) => candidate_ok(c),
                Event::Done(s) => {
                    s.baseline.valid()
                        && s.best.valid()
                        && args_ok(&s.baseline_args)
                        && args_ok(&s.best_args)
                        && s.sampling.len() <= MAX_LIST
                        && s.baseline_speed.is_none_or(|v| v.valid())
                        && s.best_speed.is_none_or(|v| v.valid())
                        && steps_ok(&s.steps)
                        && s.candidates.len() <= MAX_LIST
                        && s.candidates.iter().all(candidate_ok)
                }
            }
    }
}

fn parse_line(line: &str) -> Option<Record> {
    if line.len() > MAX_LINE_BYTES {
        return None;
    }
    serde_json::from_str::<Record>(line)
        .ok()
        .filter(Record::valid)
}

/// Append one record as one line, in one write, then flush.
pub fn append<W: Write>(w: &mut W, rec: &Record) -> Result<(), StoreError> {
    let mut line = serde_json::to_string(rec).map_err(|_| StoreError::Encode)?;
    if line.len() > MAX_LINE_BYTES {
        return Err(StoreError::Encode);
    }
    line.push('\n');
    w.write_all(line.as_bytes())
        .and_then(|()| w.flush())
        .map_err(|e| StoreError::Io(e.kind()))
}

/// What a journal already holds for one run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Journal {
    /// The `start` record: the baseline the run began from, its flags and context.
    pub start: Option<(Knobs, Vec<String>, u64)>,
    pub started_ms: Option<u64>,
    /// Finished baseline steps, first record of each kind.
    pub steps: Vec<StepResult>,
    /// Finished candidates, first record of each configuration, in order.
    pub candidates: Vec<Candidate>,
    pub done: Option<Summary>,
    /// The sequence number the next record of this run takes.
    pub next_seq: u64,
    /// Lines that were not a valid record (a torn last line, an old version, an over-long line).
    pub skipped_lines: u32,
}

impl Journal {
    /// Read the records of `key` out of the journal text. Lines of other runs are passed over;
    /// lines that are not a valid record are counted and ignored, so a line torn by an
    /// interruption costs only its own step.
    pub fn read(text: &str, key: &RunKey) -> Result<Journal, StoreError> {
        if text.len() > MAX_JOURNAL_BYTES {
            return Err(StoreError::TooLarge);
        }
        let mut j = Journal::default();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let Some(rec) = parse_line(line) else {
                j.skipped_lines = j.skipped_lines.saturating_add(1);
                continue;
            };
            if rec.key != *key {
                continue;
            }
            j.next_seq = j.next_seq.max(rec.seq.saturating_add(1));
            match rec.event {
                Event::Start {
                    baseline,
                    baseline_args,
                    ctx,
                } => {
                    if j.start.is_none() {
                        j.start = Some((baseline, baseline_args, ctx));
                        j.started_ms = Some(rec.at_ms);
                    }
                }
                Event::Step { result } => {
                    if !j.steps.iter().any(|s| s.step == result.step) {
                        j.steps.push(result);
                    }
                }
                Event::Candidate(c) => {
                    if !j.candidates.iter().any(|o| o.knobs == c.knobs) {
                        j.candidates.push(c);
                    }
                }
                Event::Done(s) => {
                    if j.done.is_none() {
                        j.done = Some(s);
                    }
                }
            }
        }
        Ok(j)
    }

    pub fn step(&self, kind: StepKind) -> Option<&StepResult> {
        self.steps.iter().find(|s| s.step == kind)
    }

    pub fn candidate(&self, knobs: &Knobs) -> Option<&Candidate> {
        self.candidates.iter().find(|c| c.knobs == *knobs)
    }
}

/// When and how far a journal is compacted (the shape of the server's evidence store caps).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub max_bytes: usize,
    /// Most (model, hardware) identities kept.
    pub max_keys: usize,
    pub max_records: usize,
}

impl Default for Caps {
    fn default() -> Caps {
        Caps {
            max_bytes: 1024 * 1024,
            max_keys: 200,
            max_records: 2000,
        }
    }
}

/// Whether a journal of this size should be compacted before the next run: over the byte cap, or
/// a quarter over the record cap.
pub fn needs_compaction(bytes: usize, records: usize, caps: &Caps) -> bool {
    bytes > caps.max_bytes || records > caps.max_records.saturating_add(caps.max_records / 4)
}

/// The journal with only what is still needed, in the original order. Per model and hardware:
/// the newest run's `done` record, or every record of the newest run while it is unfinished (so
/// it can still resume) together with the newest older `done` record. Then the newest
/// `max_keys` identities, and the oldest identities are dropped until at most `max_records`
/// records and three quarters of `max_bytes` remain (the newest identity is always kept).
/// Invalid lines are dropped. The caller replaces the file with the returned text.
pub fn compact(text: &str, caps: &Caps) -> String {
    struct Line<'a> {
        text: &'a str,
        id: (String, String),
        run: RunKey,
        done: bool,
        keep: bool,
    }
    let mut lines: Vec<Line<'_>> = text
        .lines()
        .filter_map(|l| {
            let rec = parse_line(l)?;
            Some(Line {
                text: l,
                id: (rec.key.model_sha.clone(), rec.key.hardware.clone()),
                done: matches!(rec.event, Event::Done(_)),
                run: rec.key,
                keep: false,
            })
        })
        .collect();

    // identity -> (newest run, that run is finished), in file order
    let mut newest: BTreeMap<(String, String), (RunKey, bool)> = BTreeMap::new();
    for l in &lines {
        let e = newest
            .entry(l.id.clone())
            .or_insert_with(|| (l.run.clone(), false));
        if e.0 != l.run {
            *e = (l.run.clone(), false);
        }
        e.1 |= l.done;
    }
    // identities by last appearance, oldest first
    let mut order: Vec<(String, String)> = Vec::new();
    for l in &lines {
        order.retain(|id| *id != l.id);
        order.push(l.id.clone());
    }

    let mut older_done: BTreeMap<(String, String), usize> = BTreeMap::new();
    for (i, l) in lines.iter_mut().enumerate() {
        let Some((run, finished)) = newest.get(&l.id) else {
            continue;
        };
        if l.run == *run {
            l.keep = if *finished { l.done } else { true };
        } else if l.done && !*finished {
            older_done.insert(l.id.clone(), i);
        }
    }
    for i in older_done.values() {
        if let Some(l) = lines.get_mut(*i) {
            l.keep = true;
        }
    }

    let budget = caps.max_bytes / 4 * 3;
    let drop_old = order.len().saturating_sub(caps.max_keys.max(1));
    let mut dropped = 0;
    for id in &order {
        let kept = lines.iter().filter(|l| l.keep);
        let (records, bytes) =
            kept.fold((0usize, 0usize), |(n, b), l| (n + 1, b + l.text.len() + 1));
        let is_last = dropped + 1 == order.len();
        let over = dropped < drop_old || records > caps.max_records || bytes > budget;
        if !over || is_last {
            break;
        }
        for l in lines.iter_mut().filter(|l| l.id == *id) {
            l.keep = false;
        }
        dropped += 1;
    }

    let mut out = String::new();
    for l in lines.iter().filter(|l| l.keep) {
        out.push_str(l.text);
        out.push('\n');
    }
    out
}
