//! The loop against the mock engine: peak, rejections, dropped sampling, resume, budgets, and
//! the journal. Synthetic prompts and numbers only.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use crate::mock::{decode_tps, MockCfg, MockClock, MockEngine};
use crate::*;
use hw_baseline::{Baseline, Estimate, HardwareFacts, KvType, Mtp, Offload, Split};
use model_card_settings::{
    CardSettings, Confidence, Field, Knob as CardKnob, Locator, Mode, ModeSettings, Provenance,
    SourceKind, ThinkingToggle,
};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::Write;
use std::rc::Rc;

const T0: u64 = 1_800_000_000_000;

fn base(ctx: u64) -> Baseline {
    Baseline {
        fits: true,
        fallback: None,
        offload: Offload::Partial { n_gpu_layers: 20 },
        split: Split::Single { main_gpu: 0 },
        fit_target_mib: None,
        kv_on_gpu: true,
        kv_type: KvType::F16,
        batch: 2048,
        ubatch: 512,
        flash_attn: true,
        mtp: Some(Mtp { draft_n_max: 3 }),
        ctx,
        threads: 8,
        threads_batch: 16,
        card_output_fits: true,
        estimate: Estimate::default(),
        reasons: Vec::new(),
    }
}

fn field<T>(value: T) -> Field<T> {
    Field {
        value,
        provenance: Provenance {
            source: SourceKind::GenerationConfig,
            revision: "0123456789abcdef0123456789abcdef01234567".into(),
            locator: Locator::Key("synthetic".into()),
        },
        confidence: Confidence::StructuredKey,
    }
}

/// A synthetic card: thinking by kwarg, temperature 1.0, top_k 64, min_p 0.01, repeat penalty
/// 1.05 and, when given, an output budget.
fn card(max_output: Option<f64>) -> CardSettings {
    let mut values = BTreeMap::new();
    for (k, v) in [
        (CardKnob::Temperature, 1.0),
        (CardKnob::TopP, 0.95),
        (CardKnob::TopK, 64.0),
        (CardKnob::MinP, 0.01),
        (CardKnob::RepetitionPenalty, 1.05),
    ] {
        values.insert(k, field(v));
    }
    if let Some(n) = max_output {
        values.insert(CardKnob::MaxOutputTokens, field(n));
    }
    CardSettings {
        modes: BTreeMap::from([(Mode::DEFAULT, ModeSettings { values })]),
        thinking_toggle: Some(field(ThinkingToggle::EnableThinkingKwarg)),
        ..CardSettings::default()
    }
}

fn key(run: &str, model: char) -> RunKey {
    RunKey {
        run: run.into(),
        model_sha: model.to_string().repeat(64),
        card_revision: "b".repeat(40),
        hardware: hardware_fingerprint(&HardwareFacts::default()),
    }
}

/// A journal writer that fails once `lines_left` records are written.
struct Sink {
    buf: Vec<u8>,
    lines_left: Option<usize>,
}

impl Write for Sink {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if data.len() > 1 {
            match &mut self.lines_left {
                Some(0) => return Err(std::io::Error::other("interrupted")),
                Some(n) => *n -= 1,
                None => {}
            }
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Session {
    result: Result<Summary, TuneError>,
    engine: MockEngine,
    /// The journal after the session: what was passed in plus what was written.
    journal: String,
    elapsed_ms: u64,
}

struct Setup {
    cfg: MockCfg,
    base: Baseline,
    card: CardSettings,
    limits: Limits,
    key: RunKey,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup {
            cfg: MockCfg::default(),
            base: base(32768),
            card: card(Some(4096.0)),
            limits: Limits::default(),
            key: key("run-1", 'a'),
        }
    }
}

impl Setup {
    fn session(&self, journal: &str, lines_left: Option<usize>) -> Session {
        let clock = Rc::new(Cell::new(T0));
        let engine = MockEngine::new(clock.clone(), self.cfg.clone());
        let sink = Sink {
            buf: Vec::new(),
            lines_left,
        };
        let mut tuner = Tuner::new(engine, MockClock(clock.clone()), sink, self.limits);
        let result = tuner.run(&TuneInput {
            key: &self.key,
            baseline: &self.base,
            card: &self.card,
            max_gpu_layers: 33,
            journal,
        });
        let (engine, _, sink) = tuner.into_parts();
        assert!(engine.running.is_none(), "the engine is stopped at the end");
        assert!(engine.stops as usize >= engine.launches.len());
        Session {
            result,
            engine,
            journal: format!("{journal}{}", String::from_utf8(sink.buf).unwrap()),
            elapsed_ms: clock.get() - T0,
        }
    }

    fn run(&self) -> Session {
        self.session("", None)
    }
}

const PEAK: Knobs = Knobs {
    batch: 2048,
    ubatch: 1024,
    kv_type: Kv::F16,
    n_gpu_layers: 24,
    n_cpu_moe: 0,
    mtp_draft: 4,
};

fn pair(args: &[String], flag: &str) -> Option<String> {
    let i = args.iter().position(|a| a == flag)?;
    args.get(i + 1).cloned()
}

fn step(s: &Summary, kind: StepKind) -> &StepResult {
    s.steps.iter().find(|r| r.step == kind).unwrap()
}

// ── The loop ───────────────────────────────────────────────────────────────────────────────

#[test]
fn reaches_the_known_peak() {
    let out = Setup::default().run();
    let s = out.result.unwrap();
    assert_eq!(s.outcome, Outcome::Peak);
    assert_eq!(s.failed_step, None);
    assert_eq!(s.baseline, Knobs::of(&base(32768)));
    assert_eq!(s.best, PEAK);
    assert_eq!(pair(&s.best_args, "-ngl").as_deref(), Some("24"));
    assert_eq!(pair(&s.best_args, "-ub").as_deref(), Some("1024"));
    assert_eq!(pair(&s.best_args, "-b").as_deref(), Some("2048"));
    assert_eq!(pair(&s.best_args, "-ctk").as_deref(), Some("f16"));
    assert_eq!(
        pair(&s.best_args, "--spec-draft-n-max").as_deref(),
        Some("4")
    );
    // no sampling flag ever reaches the engine's argv
    for l in &out.engine.launches {
        assert!(!l
            .args
            .iter()
            .any(|a| a == "--top-k" || a == "--min-p" || a == "--temp"));
        assert_eq!(l.ctx, 32768);
    }
    let best = s.best_speed.unwrap();
    assert!((best.decode_tps - decode_tps(&PEAK, 24)).abs() < 1e-6);
    assert!((best.prefill_tps - 1000.0).abs() < 1e-6);
    assert!(best.decode_tps > s.baseline_speed.unwrap().decode_tps);
    // every step of the order is there, in order
    let kinds: Vec<StepKind> = s.steps.iter().map(|r| r.step).collect();
    assert_eq!(
        kinds,
        [
            StepKind::Smoke,
            StepKind::Speed,
            StepKind::Quality,
            StepKind::Needle,
            StepKind::ToolCall,
            StepKind::MtpTune
        ]
    );
    assert_eq!(step(&s, StepKind::Needle).status, Status::Skipped);
    assert_eq!(out.engine.count(StepKind::Needle), 0);
    let mtp = step(&s, StepKind::MtpTune);
    assert_eq!((mtp.status, mtp.passed, mtp.total), (Status::Pass, 1, 6));
    assert_eq!(step(&s, StepKind::Quality).passed, 6);
    assert_eq!(step(&s, StepKind::Speed).passed, 3);
    // the kept candidates are the path to the peak, each faster than the one before
    let kept: Vec<&Candidate> = s
        .candidates
        .iter()
        .filter(|c| c.verdict == Verdict::Kept)
        .collect();
    assert_eq!(kept.len(), 4);
    assert_eq!(kept.last().unwrap().knobs, PEAK);
    assert!(kept
        .windows(2)
        .all(|w| w[1].turn_ms.unwrap() < w[0].turn_ms.unwrap() * 0.98));
    // a configuration that does not fit is a rejected candidate, not an error
    let oom = s
        .candidates
        .iter()
        .find(|c| c.knobs.n_gpu_layers == 26)
        .unwrap();
    assert_eq!(oom.verdict, Verdict::LaunchFailed);
    assert!(oom.steps.is_empty());
    // no configuration is measured twice
    let mut seen: Vec<Knobs> = s.candidates.iter().map(|c| c.knobs).collect();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), s.candidates.len());
    assert!(s.candidates.len() <= Limits::default().max_candidates as usize);
}

#[test]
fn rejects_a_faster_config_that_fails_quality() {
    let out = Setup::default().run();
    let s = out.result.unwrap();
    let best_turn = s.best_speed.unwrap().turn_ms(4096, 512);
    let q8: Vec<&Candidate> = s
        .candidates
        .iter()
        .filter(|c| c.knobs.kv_type == Kv::Q8_0)
        .collect();
    assert_eq!(q8.len(), 2);
    for c in q8 {
        assert_eq!(c.verdict, Verdict::QualityFailed);
        // faster than the configuration the run ends on, and still not taken
        assert!(c.turn_ms.unwrap() < best_turn);
        let quality = c.steps.last().unwrap();
        assert_eq!(quality.step, StepKind::Quality);
        assert_eq!(
            (quality.status, quality.code),
            (Status::Fail, Some(FailCode::QualityBelowBar))
        );
        assert_eq!((quality.passed, quality.total), (4, 6));
    }
    assert_eq!(s.best.kv_type, Kv::F16);
}

#[test]
fn rejects_a_faster_config_that_fails_the_needle() {
    let setup = Setup {
        cfg: MockCfg {
            q8_breaks_quality: false,
            q8_misses_needles: true,
            ..MockCfg::default()
        },
        base: base(131_072),
        ..Setup::default()
    };
    let out = setup.run();
    let s = out.result.unwrap();
    assert_eq!(s.outcome, Outcome::Peak);
    assert_eq!(s.best, PEAK);
    let needle = step(&s, StepKind::Needle);
    assert_eq!(
        (needle.status, needle.passed, needle.total),
        (Status::Pass, 10, 10)
    );
    assert!(needle.prompt_tokens >= NEEDLE_MIN_PROMPT_TOKENS);
    assert!(needle.prompt_tokens <= NEEDLE_CTX - 4096 - NEEDLE_MARGIN_TOKENS);
    assert_eq!((needle.max_output, needle.output_clamped), (4096, false));
    assert_eq!(needle.requests, 2);
    let q8: Vec<&Candidate> = s
        .candidates
        .iter()
        .filter(|c| c.knobs.kv_type == Kv::Q8_0)
        .collect();
    assert!(!q8.is_empty());
    for c in q8 {
        assert_eq!(c.verdict, Verdict::NeedleFailed);
        let last = c.steps.last().unwrap();
        assert_eq!(
            (last.step, last.code),
            (StepKind::Needle, Some(FailCode::NeedleBelowBar))
        );
        assert_eq!(last.passed, 7);
    }
    // every kept candidate passed the needle again
    for c in s.candidates.iter().filter(|c| c.verdict == Verdict::Kept) {
        assert!(c
            .steps
            .iter()
            .any(|r| r.step == StepKind::Needle && r.passed()));
    }
}

#[test]
fn a_failed_tool_step_is_recorded_and_is_no_gate() {
    let setup = Setup {
        cfg: MockCfg {
            tool_calls: false,
            ..MockCfg::default()
        },
        ..Setup::default()
    };
    let out = setup.run();
    let s = out.result.unwrap();
    let tool = step(&s, StepKind::ToolCall);
    assert_eq!(
        (tool.status, tool.code),
        (Status::Fail, Some(FailCode::ToolCallMissing))
    );
    assert_eq!(s.outcome, Outcome::Peak);
    assert_eq!(s.best, PEAK);
    assert_eq!(out.engine.count(StepKind::ToolCall), 1);
}

#[test]
fn the_same_engine_gives_the_same_journal() {
    let a = Setup::default().run();
    let b = Setup::default().run();
    assert_eq!(a.journal, b.journal);
    assert_eq!(a.elapsed_ms, b.elapsed_ms);
}

// ── Sampling in the engine's native fields (lesson 1) ──────────────────────────────────────

#[test]
fn every_sampling_value_arrives_in_the_engine_log() {
    let out = Setup::default().run();
    out.result.unwrap();
    for s in &out.engine.seen {
        // never the SDK spelling
        assert!(!s
            .keys
            .iter()
            .any(|k| k == "max_tokens" || k == "extra_body"));
        match s.step {
            StepKind::Quality | StepKind::ToolCall => {
                assert_eq!(s.applied["temperature"], 1.0);
                assert_eq!(s.applied["top_p"], 0.95);
                assert_eq!(s.applied["top_k"], 64.0);
                assert_eq!(s.applied["min_p"], 0.01);
                assert_eq!(s.applied["repeat_penalty"], 1.05);
                assert_eq!(s.applied["n_predict"], 4096.0);
                assert_eq!(s.thinking, Some(true));
            }
            _ => {
                assert_eq!(s.applied["temperature"], 0.0);
                assert_eq!(s.applied["top_k"], 0.0);
                assert_eq!(s.applied["min_p"], 0.0);
                assert_eq!(s.applied["n_predict"], 256.0);
                assert_eq!(s.thinking, Some(false));
            }
        }
    }
    assert!(out.engine.count(StepKind::Quality) >= 6);
}

#[test]
fn detects_top_k_dropped_by_a_client_sdk() {
    let setup = Setup {
        cfg: MockCfg {
            strip_keys: vec!["top_k", "min_p", "repeat_penalty"],
            ..MockCfg::default()
        },
        ..Setup::default()
    };
    let out = setup.run();
    let s = out.result.unwrap();
    assert_eq!(
        (s.outcome, s.failed_step),
        (Outcome::Failed, Some(StepKind::Smoke))
    );
    let smoke = step(&s, StepKind::Smoke);
    assert_eq!(smoke.code, Some(FailCode::SamplingDropped));
    assert_eq!(smoke.field.as_deref(), Some("top_k"));
    // a dropped field is a wiring fault: it is not retried and nothing else runs
    assert_eq!(smoke.requests, 1);
    assert_eq!(out.engine.seen.len(), 1);
    assert_eq!(out.engine.seen[0].applied["top_k"], 40.0);
    assert!(s.candidates.is_empty());
    assert_eq!(s.best, s.baseline);
}

#[test]
fn detects_each_dropped_card_field() {
    for (strip, failed, field) in [
        ("repeat_penalty", StepKind::Quality, "repeat_penalty"),
        ("min_p", StepKind::Smoke, "min_p"),
        ("n_predict", StepKind::Smoke, "n_predict"),
        ("temperature", StepKind::Smoke, "temperature"),
    ] {
        let setup = Setup {
            cfg: MockCfg {
                strip_keys: vec![strip],
                ..MockCfg::default()
            },
            ..Setup::default()
        };
        let s = setup.run().result.unwrap();
        assert_eq!(
            (s.outcome, s.failed_step),
            (Outcome::Failed, Some(failed)),
            "{strip}"
        );
        let r = step(&s, failed);
        assert_eq!(r.code, Some(FailCode::SamplingDropped), "{strip}");
        assert_eq!(r.field.as_deref(), Some(field));
    }
}

#[test]
fn an_engine_without_a_request_log_fails_the_step() {
    let setup = Setup {
        cfg: MockCfg {
            no_log: true,
            ..MockCfg::default()
        },
        ..Setup::default()
    };
    let s = setup.run().result.unwrap();
    assert_eq!(
        (s.outcome, s.failed_step),
        (Outcome::Failed, Some(StepKind::Smoke))
    );
    assert_eq!(step(&s, StepKind::Smoke).code, Some(FailCode::LogMissing));
}

#[test]
fn body_carries_sampling_as_native_top_level_keys() {
    let rec = card(Some(4096.0)).recommended();
    let fields = rec.native_request_fields();
    let b = body("p", &fields, 512, Some(true), Some(tool_schema()));
    assert_eq!(b["top_k"], serde_json::json!(64));
    assert_eq!(b["min_p"], serde_json::json!(0.01));
    assert_eq!(b["repeat_penalty"], serde_json::json!(1.05));
    assert_eq!(b["temperature"], serde_json::json!(1.0));
    // the step's own cap wins over a card n_predict in the field list
    assert_eq!(b["n_predict"], serde_json::json!(512));
    assert_eq!(b["seed"], serde_json::json!(SEED));
    assert_eq!(b["stream"], serde_json::json!(false));
    assert_eq!(
        b["chat_template_kwargs"]["enable_thinking"],
        serde_json::json!(true)
    );
    assert_eq!(
        b["tools"][0]["function"]["name"],
        serde_json::json!(TOOL_NAME)
    );
    assert!(b.get("max_tokens").is_none());
    let plain = body("p", &greedy_fields(), 1, None, None);
    assert!(plain.get("chat_template_kwargs").is_none() && plain.get("tools").is_none());

    let mut entry = LogEntry::default();
    for (k, v) in &fields {
        entry.applied.insert((*k).to_string(), *v);
    }
    entry.applied.insert("n_predict".into(), 512.0);
    assert_eq!(dropped_field(&fields, 512, &entry), None);
    entry.applied.insert("min_p".into(), 0.05);
    assert_eq!(dropped_field(&fields, 512, &entry), Some("min_p"));
    entry.applied.insert("min_p".into(), 0.01);
    entry.applied.remove("repeat_penalty");
    assert_eq!(dropped_field(&fields, 512, &entry), Some("repeat_penalty"));
}

// ── The card's output budget (lesson 2) ────────────────────────────────────────────────────

#[test]
fn a_low_output_cap_is_reported_as_the_cap_not_as_a_bad_model() {
    // no card budget and a caller default too low for the model's thinking
    let setup = Setup {
        card: card(None),
        limits: Limits {
            default_max_output: 256,
            ..Limits::default()
        },
        ..Setup::default()
    };
    let s = setup.run().result.unwrap();
    assert_eq!(
        (s.outcome, s.failed_step),
        (Outcome::Failed, Some(StepKind::Quality))
    );
    let q = step(&s, StepKind::Quality);
    assert_eq!(
        (q.code, q.passed, q.max_output),
        (Some(FailCode::OutputCapHit), 0, 256)
    );
    // the same model with the card's budget passes
    let s = Setup::default().run().result.unwrap();
    let q = step(&s, StepKind::Quality);
    assert_eq!(
        (q.status, q.max_output, q.output_clamped, q.reasoning),
        (Status::Pass, 4096, false, true)
    );
    assert_eq!(s.sampling["n_predict"], 4096.0);
    assert_eq!(s.sampling["top_k"], 64.0);
    assert!(s.reasoning);
}

#[test]
fn the_card_budget_is_lowered_only_to_what_the_context_holds() {
    let setup = Setup {
        base: base(6144),
        ..Setup::default()
    };
    let s = setup.run().result.unwrap();
    let q = step(&s, StepKind::Quality);
    assert_eq!(
        (q.status, q.max_output, q.output_clamped),
        (Status::Pass, 2048, true)
    );
}

// ── Resume ─────────────────────────────────────────────────────────────────────────────────

fn verdicts(s: &Summary) -> Vec<(Knobs, Verdict)> {
    s.candidates.iter().map(|c| (c.knobs, c.verdict)).collect()
}

/// Step results without the time they took (a resumed step pays for its own launch).
fn outcomes(s: &Summary) -> Vec<StepResult> {
    let timeless = |r: &StepResult| StepResult {
        elapsed_ms: 0,
        ..r.clone()
    };
    s.steps.iter().map(timeless).collect()
}

#[test]
fn resumes_after_an_interruption_at_every_record() {
    let setup = Setup::default();
    let full = setup.run();
    let want = full.result.clone().unwrap();
    let records = full.journal.lines().count();
    assert_eq!(records, 1 + 6 + want.candidates.len() + 1);
    let base_knobs = Knobs::of(&setup.base);
    for n in 0..records {
        let first = setup.session("", Some(n));
        assert_eq!(
            first.result,
            Err(TuneError::Store(StoreError::Io(std::io::ErrorKind::Other)))
        );
        assert_eq!(first.journal.lines().count(), n);
        let read = Journal::read(&first.journal, &setup.key).unwrap();
        assert!(read.done.is_none());

        let second = setup.session(&first.journal, None);
        let got = second.result.clone().unwrap();
        assert_eq!(got.outcome, want.outcome, "after {n} records");
        assert_eq!(got.best, want.best);
        assert_eq!(got.best_speed, want.best_speed);
        assert_eq!(outcomes(&got), outcomes(&want));
        assert_eq!(verdicts(&got), verdicts(&want));
        assert_eq!(second.journal.lines().count(), records);
        // nothing with a record is run again
        for done in &read.steps {
            let again = second
                .engine
                .seen
                .iter()
                .filter(|s| s.step == done.step && s.knobs == base_knobs)
                .count();
            assert_eq!(again, 0, "{:?} rerun after {n} records", done.step);
        }
        for c in &read.candidates {
            assert!(!second.engine.launches.iter().any(|l| l.knobs == c.knobs));
        }
        // only the interrupted step or candidate is paid for twice
        let requests = first.engine.seen.len() + second.engine.seen.len();
        assert!(requests >= full.engine.seen.len());
        assert!(requests <= full.engine.seen.len() + 3 + 6 + 1);
        // time of the first session still counts
        assert!(got.spent_ms >= second.elapsed_ms);
        assert!(got.spent_ms <= first.elapsed_ms + second.elapsed_ms);
    }
}

#[test]
fn a_finished_run_is_returned_without_touching_the_engine() {
    let setup = Setup::default();
    let full = setup.run();
    let again = setup.session(&full.journal, None);
    assert_eq!(again.result, full.result);
    assert!(again.engine.launches.is_empty() && again.engine.seen.is_empty());
    assert_eq!(again.journal, full.journal);
    assert_eq!(again.elapsed_ms, 0);
}

#[test]
fn a_torn_last_line_costs_only_its_own_step() {
    let setup = Setup::default();
    let full = setup.run();
    let first = setup.session("", Some(4));
    let torn = format!(
        "{}{{\"v\":1,\"key\":{{\"run\":\"run-1\",\"mod",
        first.journal
    );
    let second = setup.session(&torn, None);
    assert_eq!(second.result.clone().unwrap().best, PEAK);
    let read = Journal::read(&second.journal, &setup.key).unwrap();
    assert_eq!(read.skipped_lines, 1);
    assert_eq!(read.done, Some(second.result.unwrap()));
    assert_eq!(read.candidates.len(), full.result.unwrap().candidates.len());
    assert_eq!(second.engine.count(StepKind::Smoke), 0);
}

#[test]
fn a_journal_from_another_baseline_is_refused() {
    let setup = Setup::default();
    let first = setup.session("", Some(3));
    let mut other = base(32768);
    other.batch = 4096;
    let changed = Setup {
        base: other,
        ..Setup::default()
    };
    let out = changed.session(&first.journal, None);
    assert_eq!(out.result, Err(TuneError::JournalMismatch));
    assert!(out.engine.launches.is_empty());
    // a new run id starts clean in the same journal
    let fresh = Setup {
        key: key("run-2", 'a'),
        ..changed
    };
    let out = fresh.session(&first.journal, None);
    assert_eq!(out.result.unwrap().outcome, Outcome::Peak);
}

// ── Budgets ────────────────────────────────────────────────────────────────────────────────

#[test]
fn stops_at_the_candidate_budget_with_the_best_so_far() {
    let setup = Setup {
        limits: Limits {
            max_candidates: 5,
            ..Limits::default()
        },
        ..Setup::default()
    };
    let out = setup.run();
    let s = out.result.unwrap();
    assert_eq!(s.outcome, Outcome::CandidateBudget);
    assert_eq!(s.candidates.len(), 5);
    assert_eq!(s.best.mtp_draft, 4);
    assert_eq!(s.best.ubatch, 512);
    assert_eq!(out.engine.launches.len(), 1 + 5);
    // an unfinished MTP step is not journalled as a finished one
    let read = Journal::read(&out.journal, &setup.key).unwrap();
    assert!(read.step(StepKind::MtpTune).is_none());
}

#[test]
fn stops_at_the_time_budget_with_the_best_so_far() {
    let full = Setup::default().run();
    let all = full.result.unwrap();
    let total_ms = 150_000;
    let setup = Setup {
        limits: Limits {
            total_ms,
            ..Limits::default()
        },
        ..Setup::default()
    };
    let out = setup.run();
    let s = out.result.clone().unwrap();
    assert_eq!(s.outcome, Outcome::TimeBudget);
    assert_eq!(s.failed_step, None);
    assert!(!s.candidates.is_empty() && s.candidates.len() < all.candidates.len());
    // the engine was never given more time than the run had left
    assert!(out.elapsed_ms <= total_ms, "{} ms", out.elapsed_ms);
    assert!(s.spent_ms <= total_ms);
    // the result is a configuration that was measured and passed
    assert!(
        s.best == s.baseline
            || s.candidates
                .iter()
                .any(|c| c.knobs == s.best && c.verdict == Verdict::Kept)
    );
    // and it is final: a later call returns it
    let again = setup.session(&out.journal, None);
    assert_eq!(again.result, out.result);
    assert!(again.engine.launches.is_empty());
}

#[test]
fn a_run_too_short_for_the_baseline_ends_on_the_time_budget() {
    let setup = Setup {
        limits: Limits {
            total_ms: 30_000,
            ..Limits::default()
        },
        ..Setup::default()
    };
    let out = setup.run();
    let s = out.result.unwrap();
    assert_eq!(
        (s.outcome, s.failed_step),
        (Outcome::TimeBudget, Some(StepKind::Quality))
    );
    assert_eq!(
        step(&s, StepKind::Quality).code,
        Some(FailCode::TotalBudget)
    );
    assert!(out.elapsed_ms <= 30_000);
    assert!(s.candidates.is_empty());
}

#[test]
fn a_request_is_tried_at_most_the_allowed_times() {
    // one timeout: the retry answers
    let setup = Setup {
        cfg: MockCfg {
            timeouts: 1,
            ..MockCfg::default()
        },
        ..Setup::default()
    };
    let s = setup.run().result.unwrap();
    let smoke = step(&s, StepKind::Smoke);
    assert_eq!((smoke.status, smoke.requests), (Status::Pass, 2));
    assert_eq!(s.outcome, Outcome::Peak);
    // two timeouts: the step fails after two tries, and stays failed
    let setup = Setup {
        cfg: MockCfg {
            timeouts: 2,
            ..MockCfg::default()
        },
        ..Setup::default()
    };
    let out = setup.run();
    let s = out.result.unwrap();
    assert_eq!(
        (s.outcome, s.failed_step),
        (Outcome::Failed, Some(StepKind::Smoke))
    );
    let smoke = step(&s, StepKind::Smoke);
    assert_eq!((smoke.code, smoke.requests), (Some(FailCode::Timeout), 2));
    assert_eq!(smoke.elapsed_ms, 5000 + 2000);
    assert!(out.engine.seen.is_empty());
}

#[test]
fn a_step_stops_at_its_own_time_budget() {
    let setup = Setup {
        limits: Limits {
            quality_ms: 30_000,
            ..Limits::default()
        },
        ..Setup::default()
    };
    let s = setup.run().result.unwrap();
    assert_eq!(
        (s.outcome, s.failed_step),
        (Outcome::Failed, Some(StepKind::Quality))
    );
    let q = step(&s, StepKind::Quality);
    assert_eq!(q.code, Some(FailCode::StepBudget));
    assert_eq!(q.elapsed_ms, 30_000);
    assert!(q.passed < 6);
}

#[test]
fn a_launch_that_fails_on_the_baseline_fails_the_smoke_step() {
    let setup = Setup {
        cfg: MockCfg {
            fit_layers: 16,
            ..MockCfg::default()
        },
        ..Setup::default()
    };
    let out = setup.run();
    let s = out.result.unwrap();
    assert_eq!(
        (s.outcome, s.failed_step),
        (Outcome::Failed, Some(StepKind::Smoke))
    );
    assert_eq!(step(&s, StepKind::Smoke).code, Some(FailCode::OutOfMemory));
    assert_eq!(s.steps.len(), 1);
    // a slow load is cut at the load timeout
    let setup = Setup {
        cfg: MockCfg {
            load_ms: 60_000,
            ..MockCfg::default()
        },
        limits: Limits {
            load_timeout_ms: 10_000,
            ..Limits::default()
        },
        ..Setup::default()
    };
    let out = setup.run();
    let s = out.result.unwrap();
    assert_eq!(step(&s, StepKind::Smoke).code, Some(FailCode::Timeout));
    assert_eq!(out.elapsed_ms, 10_000);
}

#[test]
fn limits_are_sealed_to_their_hard_bounds() {
    let wild = Limits {
        total_ms: u64::MAX,
        smoke_ms: u64::MAX,
        speed_ms: 0,
        quality_ms: u64::MAX,
        needle_ms: u64::MAX,
        tool_ms: u64::MAX,
        load_timeout_ms: u64::MAX,
        request_timeout_ms: u64::MAX,
        attempts: 99,
        speed_runs: 0,
        max_candidates: 1000,
        max_rounds: 0,
        min_gain: f64::NAN,
        quality_min_pass: 0,
        needle_min_pass: 99,
        default_max_output: 1,
        ref_prompt_tokens: 0,
        ref_output_tokens: u64::MAX,
    }
    .sealed();
    assert_eq!(wild.total_ms, 24 * 3_600_000);
    assert_eq!((wild.smoke_ms, wild.speed_ms), (6 * 3_600_000, 1));
    assert_eq!((wild.attempts, wild.speed_runs), (5, 1));
    assert_eq!((wild.max_candidates, wild.max_rounds), (64, 1));
    assert_eq!(wild.min_gain, 0.02);
    assert_eq!((wild.quality_min_pass, wild.needle_min_pass), (1, 10));
    assert_eq!(wild.default_max_output, 256);
    assert_eq!(
        (wild.ref_prompt_tokens, wild.ref_output_tokens),
        (1, 1_000_000)
    );
    assert_eq!(Limits::default().sealed(), Limits::default());
}

#[test]
fn bad_input_is_refused_before_the_engine_is_touched() {
    let mut setup = Setup::default();
    setup.key.run = "has space".into();
    let out = setup.run();
    assert_eq!(out.result, Err(TuneError::BadKey));
    setup.key.run = String::new();
    assert_eq!(setup.run().result, Err(TuneError::BadKey));
    setup.key.run = "r".repeat(MAX_ID_BYTES + 1);
    assert_eq!(setup.run().result, Err(TuneError::BadKey));

    let mut setup = Setup::default();
    setup.base.fits = false;
    let out = setup.run();
    assert_eq!(out.result, Err(TuneError::BaselineDoesNotFit));
    assert!(out.engine.launches.is_empty() && out.journal.is_empty());

    let mut setup = Setup::default();
    setup.base.ubatch = 4096;
    assert_eq!(setup.run().result, Err(TuneError::BadBaseline));
}

// ── Journal ────────────────────────────────────────────────────────────────────────────────

#[test]
fn records_hold_no_prompt_or_answer_text() {
    let setup = Setup {
        base: base(131_072),
        ..Setup::default()
    };
    let out = setup.run();
    out.result.unwrap();
    let needles = needles();
    let mut banned: Vec<String> = vec![
        "QA-7341-ZETA".into(),
        "marbles".into(),
        "access code".into(),
        "ready".into(),
        "QA-1042".into(),
        "lookup_order".into(),
        "shelf".into(),
        "apple".into(),
        "messages".into(),
    ];
    banned.extend(needles.iter().map(|(name, _)| name.to_string()));
    for word in banned {
        assert!(!out.journal.contains(&word), "journal has {word}");
    }
    // every line is a bounded, valid record of this run, in sequence
    for (i, line) in out.journal.lines().enumerate() {
        assert!(line.len() <= MAX_LINE_BYTES);
        let rec: Record = serde_json::from_str(line).unwrap();
        assert!(rec.valid());
        assert_eq!((rec.v, rec.seq), (VERSION, i as u64));
        assert_eq!(rec.key, setup.key);
        assert!(rec.at_ms >= T0);
    }
    let last: Record = serde_json::from_str(out.journal.lines().last().unwrap()).unwrap();
    let Event::Done(s) = last.event else {
        panic!("the last record is the result");
    };
    assert_eq!(s.started_ms, T0);
    assert_eq!(s.finished_ms, T0 + out.elapsed_ms);
    assert_eq!(s.spent_ms, out.elapsed_ms);
    assert_eq!(s.ctx, 131_072);
}

#[test]
fn reading_skips_invalid_lines_and_other_runs() {
    let setup = Setup::default();
    let full = setup.run();
    let other = Setup {
        key: key("run-9", 'c'),
        ..Setup::default()
    }
    .run();
    let bad_knobs = full
        .journal
        .lines()
        .next()
        .unwrap()
        .replace("\"batch\":2048", "\"batch\":0");
    let old = full
        .journal
        .lines()
        .nth(1)
        .unwrap()
        .replace("{\"v\":1,", "{\"v\":0,");
    let unknown = full
        .journal
        .lines()
        .nth(1)
        .unwrap()
        .replace("\"requests\":", "\"extra\":1,\"requests\":");
    let long = format!("{{\"pad\":\"{}\"}}", "x".repeat(MAX_LINE_BYTES));
    let text = format!(
        "not json\n{bad_knobs}\n{old}\n{unknown}\n{long}\n\n{}{}",
        other.journal, full.journal
    );
    let read = Journal::read(&text, &setup.key).unwrap();
    assert_eq!(read.skipped_lines, 5);
    assert_eq!(read.done, Some(full.result.unwrap()));
    assert_eq!(read.steps.len(), 6);
    assert_eq!(read.started_ms, Some(T0));
    assert_eq!(read.next_seq, full.journal.lines().count() as u64);
    assert_eq!(
        Journal::read(&text, &key("run-0", 'a')).unwrap().next_seq,
        0
    );

    let huge = " ".repeat(MAX_JOURNAL_BYTES + 1);
    assert_eq!(Journal::read(&huge, &setup.key), Err(StoreError::TooLarge));
    assert_eq!(
        Setup::default().session(&huge, None).result,
        Err(TuneError::Store(StoreError::TooLarge))
    );
}

#[test]
fn compaction_keeps_the_newest_result_per_model_and_hardware() {
    let a1 = Setup::default().run();
    let c = Setup {
        key: key("run-1", 'c'),
        ..Setup::default()
    }
    .run();
    let a2 = Setup {
        key: key("run-2", 'a'),
        ..Setup::default()
    };
    let a2_part = a2.session("", Some(9));
    let text = format!("{}garbage\n{}{}", a1.journal, c.journal, a2_part.journal);

    let caps = Caps::default();
    let out = compact(&text, &caps);
    assert!(out.len() < text.len());
    assert!(!out.contains("garbage"));
    // the finished older run of model a: its result only
    let old = Journal::read(&out, &key("run-1", 'a')).unwrap();
    assert_eq!(old.done, a1.result.clone().ok());
    assert!(old.steps.is_empty() && old.candidates.is_empty() && old.start.is_none());
    // model c: its result only
    let other = Journal::read(&out, &key("run-1", 'c')).unwrap();
    assert!(other.done.is_some() && other.steps.is_empty());
    // the unfinished newest run of model a: everything, so it still resumes to the same end
    let part = Journal::read(&out, &a2.key).unwrap();
    assert_eq!(part.steps.len() + part.candidates.len() + 1, 9);
    let resumed = a2.session(&out, None);
    assert_eq!(resumed.result.unwrap().best, PEAK);
    assert_eq!(resumed.engine.count(StepKind::Smoke), 0);
    assert_eq!(out.lines().count(), 1 + 1 + 9);
    // compaction is stable
    assert_eq!(compact(&out, &caps), out);

    // once the newest run is finished, the older result goes
    let done = compact(&resumed.journal, &caps);
    assert!(Journal::read(&done, &key("run-1", 'a'))
        .unwrap()
        .done
        .is_none());
    assert_eq!(done.lines().count(), 2);

    // identity cap: the newest identity stays
    let one = compact(
        &text,
        &Caps {
            max_keys: 1,
            ..caps
        },
    );
    assert!(Journal::read(&one, &key("run-1", 'c'))
        .unwrap()
        .done
        .is_none());
    assert_eq!(
        Journal::read(&one, &a2.key).unwrap().steps.len(),
        part.steps.len()
    );
    // record and byte caps drop the oldest identities, never the newest
    let few = compact(
        &text,
        &Caps {
            max_records: 3,
            ..caps
        },
    );
    assert_eq!(few.lines().count(), 10);
    let tiny = compact(
        &text,
        &Caps {
            max_bytes: 16,
            ..caps
        },
    );
    assert_eq!(tiny, few);
    assert_eq!(compact("", &caps), "");

    assert!(!needs_compaction(1024 * 1024, 2500, &caps));
    assert!(needs_compaction(1024 * 1024 + 1, 1, &caps));
    assert!(needs_compaction(1, 2501, &caps));
}

#[test]
fn the_hardware_fingerprint_ignores_free_memory() {
    let mut hw = HardwareFacts {
        ram_total_mib: 128 * 1024,
        gpus: vec![hw_baseline::GpuFacts {
            index: 0,
            vram_total_mib: 24 * 1024,
            vram_free_mib: 20 * 1024,
            pcie_gen: 4,
            pcie_width: 16,
        }],
        ..HardwareFacts::default()
    };
    let a = hardware_fingerprint(&hw);
    assert_eq!(a.len(), 64);
    assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
    hw.ram_free_mib = 1;
    hw.gpus[0].vram_free_mib = 1;
    assert_eq!(hardware_fingerprint(&hw), a);
    hw.gpus[0].vram_total_mib = 16 * 1024;
    assert_ne!(hardware_fingerprint(&hw), a);
    assert!(key("run-1", 'a').valid());
}

// ── Knobs ──────────────────────────────────────────────────────────────────────────────────

#[test]
fn moves_stay_inside_what_the_baseline_allows() {
    let b = base(32768);
    let k = Knobs::of(&b);
    let space = Space::of(&b, 33);
    assert_eq!(space.offload, OffloadMove::Layers { max: 33, step: 2 });
    // ubatch never passes batch: batch follows it up
    let top = Knobs { ubatch: 2048, ..k };
    let up = space.step(&top, Knob::Ubatch, true).unwrap();
    assert_eq!((up.ubatch, up.batch), (4096, 4096));
    assert_eq!(space.step(&up, Knob::Ubatch, true), None);
    // batch never drops under ubatch
    assert_eq!(space.step(&top, Knob::Batch, false), None);
    assert_eq!(space.step(&k, Knob::Batch, false).unwrap().batch, 1024);
    // layers: steps of two, capped at the model's layer count, never to zero
    assert_eq!(
        space.step(&k, Knob::Offload, true).unwrap().n_gpu_layers,
        22
    );
    assert_eq!(
        space.step(&k, Knob::Offload, false).unwrap().n_gpu_layers,
        18
    );
    let full = Knobs {
        n_gpu_layers: 33,
        ..k
    };
    assert_eq!(space.step(&full, Knob::Offload, true), None);
    let one = Knobs {
        n_gpu_layers: 1,
        ..k
    };
    assert_eq!(space.step(&one, Knob::Offload, false), None);
    // KV: q8_0 only with flash attention
    assert_eq!(space.step(&k, Knob::Kv, true).unwrap().kv_type, Kv::Q8_0);
    assert_eq!(space.step(&k, Knob::Kv, false), None);
    let mut no_fa = b.clone();
    no_fa.flash_attn = false;
    assert_eq!(Space::of(&no_fa, 33).step(&k, Knob::Kv, true), None);
    // MTP: the ladder, off included; no move without a head
    assert_eq!(space.step(&k, Knob::MtpDraft, true).unwrap().mtp_draft, 4);
    let off = Knobs { mtp_draft: 1, ..k };
    assert_eq!(
        space.step(&off, Knob::MtpDraft, false).unwrap().mtp_draft,
        0
    );
    let mut no_head = b.clone();
    no_head.mtp = None;
    assert_eq!(
        Space::of(&no_head, 33).step(&Knobs::of(&no_head), Knob::MtpDraft, true),
        None
    );

    // --fit, full offload and CPU baselines have no offload move
    let mut fit = b.clone();
    fit.fit_target_mib = Some(1024);
    assert_eq!(Space::of(&fit, 33).offload, OffloadMove::Fixed);
    let mut whole = b.clone();
    whole.offload = Offload::Full { n_gpu_layers: 33 };
    assert_eq!(Space::of(&whole, 33).offload, OffloadMove::Fixed);
    let mut cpu = b.clone();
    cpu.offload = Offload::Cpu;
    assert_eq!(Space::of(&cpu, 33).offload, OffloadMove::Fixed);
    assert_eq!(Knobs::of(&cpu).n_gpu_layers, 0);

    // experts: up moves experts onto the GPU
    let mut moe = b.clone();
    moe.offload = Offload::Experts {
        n_gpu_layers: 49,
        n_cpu_moe: 30,
    };
    let space = Space::of(&moe, 49);
    assert_eq!(space.offload, OffloadMove::Experts { max: 49, step: 3 });
    let k = Knobs::of(&moe);
    let up = space.step(&k, Knob::Offload, true).unwrap();
    assert_eq!((up.n_gpu_layers, up.n_cpu_moe), (49, 27));
    assert_eq!(space.step(&k, Knob::Offload, false).unwrap().n_cpu_moe, 33);
    let args = up.args(&moe);
    assert_eq!(pair(&args, "--n-cpu-moe").as_deref(), Some("27"));
    assert_eq!(pair(&args, "-ngl").as_deref(), Some("49"));
}

#[test]
fn knobs_turn_into_the_baseline_flags() {
    let b = base(32768);
    assert_eq!(Knobs::of(&b).args(&b), b.args());
    assert_eq!(Knobs::of(&b).apply(&b), b);
    let off = Knobs {
        mtp_draft: 0,
        kv_type: Kv::Q8_0,
        ..Knobs::of(&b)
    };
    let args = off.args(&b);
    assert!(!args.iter().any(|a| a == "--spec-type"));
    assert_eq!(pair(&args, "-ctk").as_deref(), Some("q8_0"));
    assert_eq!(pair(&args, "-ctv").as_deref(), Some("q8_0"));
    // a head is never switched on for a baseline without one
    let mut no_head = b.clone();
    no_head.mtp = None;
    assert!(PEAK.apply(&no_head).mtp.is_none());
    assert!(!Knobs { batch: 0, ..PEAK }.valid());
    assert!(!Knobs {
        ubatch: 4096,
        ..PEAK
    }
    .valid());
    assert!(!Knobs {
        mtp_draft: MAX_MTP_DRAFT + 1,
        ..PEAK
    }
    .valid());
    assert!(!Knobs {
        n_gpu_layers: MAX_LAYERS + 1,
        ..PEAK
    }
    .valid());
    let json = serde_json::to_string(&PEAK).unwrap();
    assert!(json.contains("\"kv_type\":\"f16\""));
    assert_eq!(serde_json::from_str::<Knobs>(&json).unwrap(), PEAK);
}

// ── Scripted checks ────────────────────────────────────────────────────────────────────────

#[test]
fn quality_checks_are_exact() {
    let task = |id: &str| *quality_tasks().iter().find(|t| t.id == id).unwrap();
    let cases: [(&str, &[&str], &[&str]); 6] = [
        (
            "multiply",
            &["391", "17 times 23 is 391.", "**391**", "17 x 23 = 391\n"],
            &["390", "391 or 392", "3910", "391.5", "", "three hundred"],
        ),
        (
            "marbles",
            &["7", "There are 7 marbles left."],
            &["12", "7 or 8", "-7"],
        ),
        (
            "echo",
            &["QA-7341-ZETA", "`QA-7341-ZETA`"],
            &["QA-7341-ZETTA", "qa-7341-zeta", ""],
        ),
        (
            "json",
            &["{\"a\":1,\"b\":2}", "```json\n{ \"b\": 2, \"a\": 1 }\n```"],
            &[
                "{\"a\":1}",
                "{\"a\":1,\"b\":2,\"c\":3}",
                "{\"a\":\"1\",\"b\":2}",
                "a=1, b=2",
                "{",
                "}{",
            ],
        ),
        (
            "sort",
            &["apple, mango, pear", "Sorted:\nApple,Mango, Pear.\n"],
            &[
                "pear, apple, mango",
                "apple, mango",
                "apple mango pear",
                "apple, mango, pear, plum",
                "",
            ],
        ),
        (
            "compare",
            &["0.8", "The larger number is **0.8**.", "0.80"],
            &["0.75", "0.8 is not larger than 0.75", ""],
        ),
    ];
    assert_eq!(cases.len(), quality_tasks().len());
    for (id, pass, fail) in cases {
        let t = task(id);
        for a in pass {
            assert!(t.passes(a), "{id} should pass {a:?}");
        }
        for a in fail {
            assert!(!t.passes(a), "{id} should fail {a:?}");
        }
    }
}

#[test]
fn tool_calls_are_parsed_not_judged() {
    let reply = |name: &str, arguments: &str| Reply {
        tool_calls: vec![ToolCall {
            name: name.into(),
            arguments: arguments.into(),
        }],
        ..Reply::default()
    };
    assert_eq!(
        check_tool_call(&reply(TOOL_NAME, "{\"order_id\":\"QA-1042\"}")),
        Ok(())
    );
    assert_eq!(
        check_tool_call(&Reply::default()),
        Err(FailCode::ToolCallMissing)
    );
    for (name, args) in [
        ("lookup", "{\"order_id\":\"QA-1042\"}"),
        (TOOL_NAME, "{\"order_id\":\"QA-1043\"}"),
        (TOOL_NAME, "{\"order_id\":1042}"),
        (TOOL_NAME, "{\"order_id\":\"QA-1042\",\"extra\":true}"),
        (TOOL_NAME, "order_id=QA-1042"),
        (TOOL_NAME, "[\"QA-1042\"]"),
    ] {
        assert_eq!(
            check_tool_call(&reply(name, args)),
            Err(FailCode::ToolCallInvalid),
            "{args}"
        );
    }
    let big = format!(
        "{{\"order_id\":\"QA-1042\"}}{}",
        " ".repeat(MAX_TOOL_ARGUMENT_BYTES)
    );
    assert_eq!(
        check_tool_call(&reply(TOOL_NAME, &big)),
        Err(FailCode::ToolCallInvalid)
    );
}

#[test]
fn the_needle_corpus_is_deterministic_and_complete() {
    let p = needle_prompt(1000);
    assert_eq!(p, needle_prompt(1000));
    assert_eq!(p.lines().count(), 1000 + 10 + 1);
    let needles = needles();
    assert_eq!(needles.len(), NEEDLES as usize);
    let mut last = 0;
    for (name, code) in &needles {
        assert!((100_000..1_000_000).contains(code));
        let line = format!("The access code for {name} is {code}.");
        assert_eq!(p.matches(&line).count(), 1);
        let at = p.find(&line).unwrap();
        assert!(at > last, "needles are spread in order");
        last = at;
    }
    let answer: Vec<String> = needles.iter().map(|(n, c)| format!("{n}: {c}")).collect();
    assert_eq!(needles_found(&answer.join("\n")), 10);
    assert_eq!(needles_found(&answer[..7].join("\n")), 7);
    assert_eq!(needles_found("none"), 0);
    // a short corpus still carries every needle; an absurd request is capped
    assert_eq!(needle_prompt(3).lines().count(), 3 + 10 + 1);
    assert_eq!(
        needle_prompt(u64::MAX).lines().count() as u64,
        MAX_CORPUS_LINES + 10 + 1
    );
    assert_eq!(
        calibration_prompt().lines().count() as u64,
        CALIBRATION_LINES
    );
    assert_eq!(corpus_line(7), corpus_line(7));
    assert_ne!(corpus_line(7), corpus_line(8));
    assert!(speed_prompt(4096).lines().count() < speed_prompt(32768).lines().count());
    assert_eq!(speed_prompt(32768).lines().count() as u64, SPEED_LINES + 1);
}
