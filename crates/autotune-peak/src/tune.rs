//! The loop: baseline steps, the MTP step, then the bounded coordinate search.

use crate::engine::{Clock, Engine, EngineError, LaunchConfig, Reply, Request};
use crate::knobs::{Knob, Knobs, Space, MTP_LADDER};
use crate::steps::{
    body, calibration_prompt, check_tool_call, dropped_field, greedy_fields, needle_prompt,
    needles_found, quality_tasks, round3, speed_prompt, tool_schema, FailCode, Speed, Status, StepKind,
    StepResult, CALIBRATION_LINES, NEEDLES, NEEDLE_CTX, NEEDLE_FILL_TOKENS, NEEDLE_MARGIN_TOKENS,
    NEEDLE_MIN_PROMPT_TOKENS, SHORT_OUTPUT, SMOKE_PROMPT, TOOL_PROMPT,
};
use crate::store::{
    append, Candidate, Event, Journal, Outcome, Phase, Record, RunKey, StoreError, Summary,
    Verdict, VERSION,
};
use hw_baseline::Baseline;
use model_card_settings::{CardSettings, ThinkingToggle};
use std::collections::BTreeMap;
use std::io::Write;

/// An answer longer than this fails its check unread.
pub const MAX_ANSWER_BYTES: usize = 1024 * 1024;
/// Tokens of the context kept for the prompt when the card's output budget is fitted to it
/// (hw-baseline's `PROMPT_ROOM`).
pub const PROMPT_ROOM: u64 = hw_baseline::PROMPT_ROOM;

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;

/// The loop's budgets and bars. Set once by the caller; nothing a step or the engine returns can
/// raise one. [`Limits::sealed`] clamps every value to its hard bound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// Time for the whole run, over all its sessions.
    pub total_ms: u64,
    /// Time for each step, the first launch included in the smoke step's.
    pub smoke_ms: u64,
    pub speed_ms: u64,
    pub quality_ms: u64,
    pub needle_ms: u64,
    pub tool_ms: u64,
    /// Time for the engine to come up.
    pub load_timeout_ms: u64,
    /// Time for one request.
    pub request_timeout_ms: u64,
    /// Tries per request (a timeout or transport error is retried; a wrong answer never is).
    pub attempts: u32,
    /// Runs of the speed step; the median counts.
    pub speed_runs: u32,
    /// Most candidates tried, MTP step and search together.
    pub max_candidates: u32,
    /// Most rounds of the coordinate search.
    pub max_rounds: u32,
    /// A candidate is faster only when its turn time is lower by at least this fraction.
    pub min_gain: f64,
    /// Quality tasks that must pass (of six).
    pub quality_min_pass: u32,
    /// Needles that must be recalled (of ten).
    pub needle_min_pass: u32,
    /// Output cap of the quality steps when the card states none.
    pub default_max_output: u64,
    /// The reference turn candidates are compared on ([`Speed::turn_ms`]).
    pub ref_prompt_tokens: u64,
    pub ref_output_tokens: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            total_ms: 4 * HOUR,
            smoke_ms: 20 * MINUTE,
            speed_ms: 15 * MINUTE,
            quality_ms: 45 * MINUTE,
            needle_ms: 90 * MINUTE,
            tool_ms: 15 * MINUTE,
            load_timeout_ms: 15 * MINUTE,
            request_timeout_ms: 30 * MINUTE,
            attempts: 2,
            speed_runs: 3,
            max_candidates: 24,
            max_rounds: 8,
            min_gain: 0.02,
            quality_min_pass: 5,
            needle_min_pass: 9,
            default_max_output: 8192,
            ref_prompt_tokens: 4096,
            ref_output_tokens: 512,
        }
    }
}

impl Limits {
    /// Every value inside its hard bound (a day in all, six hours a step, five tries, nine speed
    /// runs, 64 candidates, 16 rounds).
    pub fn sealed(self) -> Limits {
        let d = Limits::default();
        let step = |v: u64| v.clamp(1, 6 * HOUR);
        Limits {
            total_ms: self.total_ms.clamp(1, 24 * HOUR),
            smoke_ms: step(self.smoke_ms),
            speed_ms: step(self.speed_ms),
            quality_ms: step(self.quality_ms),
            needle_ms: step(self.needle_ms),
            tool_ms: step(self.tool_ms),
            load_timeout_ms: step(self.load_timeout_ms),
            request_timeout_ms: step(self.request_timeout_ms),
            attempts: self.attempts.clamp(1, 5),
            speed_runs: self.speed_runs.clamp(1, 9),
            max_candidates: self.max_candidates.min(64),
            max_rounds: self.max_rounds.clamp(1, 16),
            min_gain: if self.min_gain.is_finite() {
                self.min_gain.clamp(0.0, 0.5)
            } else {
                d.min_gain
            },
            quality_min_pass: self.quality_min_pass.clamp(1, quality_tasks().len() as u32),
            needle_min_pass: self.needle_min_pass.clamp(1, NEEDLES),
            default_max_output: self.default_max_output.clamp(SHORT_OUTPUT, 1_048_576),
            ref_prompt_tokens: self.ref_prompt_tokens.clamp(1, 1_000_000),
            ref_output_tokens: self.ref_output_tokens.clamp(1, 1_000_000),
        }
    }
}

/// What to tune.
#[derive(Clone, Copy, Debug)]
pub struct TuneInput<'a> {
    pub key: &'a RunKey,
    /// The hardware baseline (noevia#3068 part 2): where the loop starts.
    pub baseline: &'a Baseline,
    /// The model hub card's settings (noevia#3068 part 1): what the quality steps run with.
    pub card: &'a CardSettings,
    /// The most layers `-ngl` can take for this model; bounds the partial-offload move.
    pub max_gpu_layers: u32,
    /// The journal as it is now (empty for a first run). A run found in it is resumed.
    pub journal: &'a str,
}

/// Why a run could not start or go on. A failing step is not an error: it is in the [`Summary`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuneError {
    /// The run key has an empty, over-long or oddly spelled part.
    BadKey,
    /// The baseline says the model does not fit this machine (`fits: false`).
    BaselineDoesNotFit,
    /// The baseline's batch, layer or draft values are out of bounds.
    BadBaseline,
    /// The journal has this run with another baseline. Use a new run id.
    JournalMismatch,
    /// The journal could not be read or written. A run stopped by a write error resumes from its
    /// last written record.
    Store(StoreError),
}

impl From<StoreError> for TuneError {
    fn from(e: StoreError) -> TuneError {
        TuneError::Store(e)
    }
}

/// The scripted tune loop over one engine, one clock and one journal writer.
pub struct Tuner<E: Engine, C: Clock, W: Write> {
    engine: E,
    clock: C,
    writer: W,
    limits: Limits,
}

struct Fail {
    code: FailCode,
    field: Option<&'static str>,
}

impl From<FailCode> for Fail {
    fn from(code: FailCode) -> Fail {
        Fail { code, field: None }
    }
}

struct Meter {
    started: u64,
    deadline: u64,
    requests: u32,
}

enum Tried {
    Kept,
    Rejected,
    Stop(Outcome),
}

struct Best {
    knobs: Knobs,
    speed: Speed,
    turn_ms: f64,
}

struct Run<'a, E: Engine, C: Clock, W: Write> {
    engine: &'a mut E,
    clock: &'a C,
    writer: &'a mut W,
    limits: Limits,
    key: &'a RunKey,
    base: &'a Baseline,
    base_knobs: Knobs,
    space: Space,
    journal: Journal,
    seq: u64,
    session_start: u64,
    /// Time the journal's finished steps and candidates took in earlier sessions.
    memo_spent: u64,
    running: Option<Knobs>,
    log_len: usize,
    card_fields: Vec<(&'static str, f64)>,
    card_max_output: u64,
    reasoning: bool,
    thinking_card: Option<bool>,
    thinking_off: Option<bool>,
    needle_gate: bool,
    tool_gate: bool,
    candidates: Vec<Candidate>,
    /// The journal text does not end with a newline.
    torn: bool,
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied()
}

impl<E: Engine, C: Clock, W: Write> Tuner<E, C, W> {
    pub fn new(engine: E, clock: C, writer: W, limits: Limits) -> Tuner<E, C, W> {
        Tuner {
            engine,
            clock,
            writer,
            limits: limits.sealed(),
        }
    }

    /// The engine, clock and writer back.
    pub fn into_parts(self) -> (E, C, W) {
        (self.engine, self.clock, self.writer)
    }

    /// Run the loop to its end, or resume the run `input.key` names from the journal: finished
    /// steps and candidates are taken from their records and not run again, and a run whose
    /// `done` record exists is returned as it is, without touching the engine. The engine is
    /// stopped when this returns.
    pub fn run(&mut self, input: &TuneInput<'_>) -> Result<Summary, TuneError> {
        if !input.key.valid() {
            return Err(TuneError::BadKey);
        }
        let base = input.baseline;
        if !base.fits {
            return Err(TuneError::BaselineDoesNotFit);
        }
        let base_knobs = Knobs::of(base);
        if !base_knobs.valid() {
            return Err(TuneError::BadBaseline);
        }
        let journal = Journal::read(input.journal, input.key)?;
        if let Some((knobs, args, ctx)) = &journal.start {
            if *knobs != base_knobs || *args != base.args() || *ctx != base.ctx {
                return Err(TuneError::JournalMismatch);
            }
        }
        if let Some(done) = &journal.done {
            return if done.baseline == base_knobs {
                Ok(done.clone())
            } else {
                Err(TuneError::JournalMismatch)
            };
        }

        let rec = input.card.recommended();
        let kwarg = input
            .card
            .thinking_toggle
            .as_ref()
            .is_some_and(|f| f.value == ThinkingToggle::EnableThinkingKwarg);
        let card_fields: Vec<(&'static str, f64)> = rec
            .native_request_fields()
            .into_iter()
            .filter(|(k, _)| *k != "n_predict")
            .collect();
        let mut run = Run {
            limits: self.limits,
            key: input.key,
            base,
            base_knobs,
            space: Space::of(base, input.max_gpu_layers),
            seq: journal.next_seq,
            journal,
            session_start: self.clock.now_ms(),
            memo_spent: 0,
            running: None,
            log_len: 0,
            card_fields,
            card_max_output: rec
                .max_output_tokens
                .unwrap_or(self.limits.default_max_output),
            reasoning: rec.reasoning,
            thinking_card: kwarg.then_some(rec.reasoning),
            thinking_off: kwarg.then_some(false),
            needle_gate: false,
            tool_gate: false,
            candidates: Vec::new(),
            torn: !input.journal.is_empty() && !input.journal.ends_with('\n'),
            engine: &mut self.engine,
            clock: &self.clock,
            writer: &mut self.writer,
        };
        let out = run.go();
        self.engine.stop();
        out
    }
}

impl<E: Engine, C: Clock, W: Write> Run<'_, E, C, W> {
    fn now(&self) -> u64 {
        self.clock.now_ms()
    }

    fn spent(&self) -> u64 {
        self.memo_spent
            .saturating_add(self.now().saturating_sub(self.session_start))
    }

    fn total_left(&self) -> u64 {
        self.limits.total_ms.saturating_sub(self.spent())
    }

    fn record(&mut self, event: Event) -> Result<(), TuneError> {
        if self.torn {
            // the journal ends in a line an interruption cut short: start on a fresh line
            self.writer
                .write_all(b"\n")
                .map_err(|e| StoreError::Io(e.kind()))?;
            self.torn = false;
        }
        let rec = Record {
            v: VERSION,
            key: self.key.clone(),
            seq: self.seq,
            at_ms: self.now(),
            event,
        };
        append(self.writer, &rec)?;
        self.seq = self.seq.saturating_add(1);
        Ok(())
    }

    /// The card's output budget, fitted to the context. Quality steps use this, never a small
    /// default: a too-low cap cuts a thinking model off before its answer.
    fn card_output(&self) -> (u64, bool) {
        let cap = self
            .card_max_output
            .min(self.base.ctx.saturating_sub(PROMPT_ROOM))
            .max(SHORT_OUTPUT);
        (cap, cap < self.card_max_output)
    }

    // ── Engine access ──────────────────────────────────────────────────────────────────────

    fn launch(&mut self, knobs: Knobs) -> Result<(), Fail> {
        if self.running == Some(knobs) {
            return Ok(());
        }
        self.engine.stop();
        self.running = None;
        self.log_len = 0;
        let left = self.total_left();
        if left == 0 {
            return Err(FailCode::TotalBudget.into());
        }
        let config = LaunchConfig {
            args: knobs.args(self.base),
            knobs,
            ctx: self.base.ctx,
            timeout_ms: self.limits.load_timeout_ms.min(left),
        };
        if let Err(e) = self.engine.launch(&config) {
            self.engine.stop();
            return Err(FailCode::from(e).into());
        }
        self.running = Some(knobs);
        Ok(())
    }

    /// Send one request (with retries on a timeout or transport error) and check, in the
    /// engine's request log, that every sampling value it carried arrived.
    fn send(
        &mut self,
        m: &mut Meter,
        request: &mut Request,
        fields: &[(&'static str, f64)],
        n_predict: u64,
    ) -> Result<Reply, Fail> {
        let mut last = FailCode::Timeout;
        for _ in 0..self.limits.attempts {
            let now = self.now();
            let left = self.total_left();
            if left == 0 {
                return Err(FailCode::TotalBudget.into());
            }
            if now >= m.deadline {
                return Err(FailCode::StepBudget.into());
            }
            request.timeout_ms = self
                .limits
                .request_timeout_ms
                .min(m.deadline - now)
                .min(left);
            m.requests = m.requests.saturating_add(1);
            match self.engine.request(request) {
                Ok(reply) => {
                    let log = self
                        .engine
                        .request_log()
                        .map_err(|_| Fail::from(FailCode::LogMissing))?;
                    let grew = log.len() == self.log_len.saturating_add(1);
                    self.log_len = log.len();
                    let Some(entry) = log.last().filter(|_| grew) else {
                        return Err(FailCode::LogMissing.into());
                    };
                    if let Some(field) = dropped_field(fields, n_predict, entry) {
                        return Err(Fail {
                            code: FailCode::SamplingDropped,
                            field: Some(field),
                        });
                    }
                    if reply.content.len() > MAX_ANSWER_BYTES {
                        return Err(FailCode::AnswerTooLarge.into());
                    }
                    return Ok(reply);
                }
                Err(e @ (EngineError::Timeout | EngineError::Transport)) => {
                    last = e.into();
                    if let Ok(log) = self.engine.request_log() {
                        self.log_len = log.len();
                    }
                }
                Err(e) => return Err(FailCode::from(e).into()),
            }
        }
        Err(last.into())
    }

    // ── Steps ──────────────────────────────────────────────────────────────────────────────

    /// Run one step on the engine with `knobs` (launching it if another configuration, or
    /// nothing, is running), inside the step's time budget.
    fn step(&mut self, kind: StepKind, knobs: Knobs) -> StepResult {
        let budget = match kind {
            StepKind::Smoke => self.limits.smoke_ms,
            StepKind::Speed => self.limits.speed_ms,
            StepKind::Quality => self.limits.quality_ms,
            StepKind::Needle => self.limits.needle_ms,
            StepKind::ToolCall | StepKind::MtpTune => self.limits.tool_ms,
        };
        let started = self.now();
        let mut m = Meter {
            started,
            deadline: started.saturating_add(budget),
            requests: 0,
        };
        let mut r = StepResult::new(kind);
        let out = match self.launch(knobs) {
            Err(f) => Err(f),
            Ok(()) => match kind {
                StepKind::Smoke => self.smoke(&mut m, &mut r),
                StepKind::Speed => self.speed(&mut m, &mut r),
                StepKind::Quality => self.quality(&mut m, &mut r),
                StepKind::Needle => self.needle(&mut m, &mut r),
                StepKind::ToolCall => self.tool(&mut m, &mut r),
                StepKind::MtpTune => Ok(()),
            },
        };
        match out {
            Ok(()) => r.status = Status::Pass,
            Err(f) => {
                r.status = Status::Fail;
                r.code = Some(f.code);
                r.field = f.field.map(str::to_string);
            }
        }
        r.requests = m.requests;
        r.elapsed_ms = self.now().saturating_sub(m.started);
        r
    }

    fn smoke(&mut self, m: &mut Meter, r: &mut StepResult) -> Result<(), Fail> {
        let fields = greedy_fields();
        r.max_output = SHORT_OUTPUT;
        r.total = 1;
        let mut request = Request {
            step: StepKind::Smoke,
            body: body(SMOKE_PROMPT, &fields, SHORT_OUTPUT, self.thinking_off, None),
            timeout_ms: 0,
        };
        let reply = self.send(m, &mut request, &fields, SHORT_OUTPUT)?;
        r.prompt_tokens = reply.timings.prompt_tokens;
        if reply.timings.predicted_tokens == 0 {
            return Err(FailCode::EmptyAnswer.into());
        }
        r.passed = 1;
        Ok(())
    }

    fn speed(&mut self, m: &mut Meter, r: &mut StepResult) -> Result<(), Fail> {
        let fields = greedy_fields();
        r.max_output = SHORT_OUTPUT;
        r.total = self.limits.speed_runs;
        let prompt = speed_prompt(self.base.ctx);
        let mut request = Request {
            step: StepKind::Speed,
            body: body(&prompt, &fields, SHORT_OUTPUT, self.thinking_off, None),
            timeout_ms: 0,
        };
        let (mut prefill, mut decode, mut first) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..self.limits.speed_runs {
            let reply = self.send(m, &mut request, &fields, SHORT_OUTPUT)?;
            let t = reply.timings;
            let positive = |v: f64| v.is_finite() && v > 0.0;
            if t.prompt_tokens == 0
                || t.predicted_tokens == 0
                || !positive(t.prompt_ms)
                || !positive(t.predicted_ms)
            {
                return Err(FailCode::BadTimings.into());
            }
            prefill.push(t.prompt_tokens as f64 / t.prompt_ms * 1000.0);
            decode.push(t.predicted_tokens as f64 / t.predicted_ms * 1000.0);
            first.push(reply.first_answer_ms);
            r.prompt_tokens = r.prompt_tokens.max(t.prompt_tokens);
            r.passed += 1;
        }
        let speed = match (median(prefill), median(decode), median(first)) {
            (Some(prefill_tps), Some(decode_tps), Some(first_answer_ms)) => Speed {
                prefill_tps: round3(prefill_tps),
                decode_tps: round3(decode_tps),
                first_answer_ms: round3(first_answer_ms),
            },
            _ => return Err(FailCode::BadTimings.into()),
        };
        if !speed.valid() {
            return Err(FailCode::BadTimings.into());
        }
        r.speed = Some(speed);
        Ok(())
    }

    fn quality(&mut self, m: &mut Meter, r: &mut StepResult) -> Result<(), Fail> {
        let fields = self.card_fields.clone();
        let (cap, clamped) = self.card_output();
        r.max_output = cap;
        r.output_clamped = clamped;
        r.reasoning = self.reasoning;
        let tasks = quality_tasks();
        r.total = tasks.len() as u32;
        let mut cap_hit = false;
        for task in tasks {
            let mut request = Request {
                step: StepKind::Quality,
                body: body(task.prompt, &fields, cap, self.thinking_card, None),
                timeout_ms: 0,
            };
            match self.send(m, &mut request, &fields, cap) {
                Ok(reply) => {
                    r.prompt_tokens = r.prompt_tokens.max(reply.timings.prompt_tokens);
                    cap_hit |= reply.hit_output_cap;
                    if task.passes(&reply.content) {
                        r.passed += 1;
                    }
                }
                // this task fails; the others are still asked
                Err(Fail {
                    code: FailCode::Timeout | FailCode::Transport | FailCode::AnswerTooLarge,
                    ..
                }) => {}
                Err(f) => return Err(f),
            }
        }
        if r.passed >= self.limits.quality_min_pass.min(r.total) {
            Ok(())
        } else if cap_hit {
            Err(FailCode::OutputCapHit.into())
        } else {
            Err(FailCode::QualityBelowBar.into())
        }
    }

    fn needle(&mut self, m: &mut Meter, r: &mut StepResult) -> Result<(), Fail> {
        r.total = NEEDLES;
        r.reasoning = self.reasoning;
        // tokens per corpus line, by the engine's own count
        let greedy = greedy_fields();
        let mut calibration = Request {
            step: StepKind::Needle,
            body: body(&calibration_prompt(), &greedy, 1, self.thinking_off, None),
            timeout_ms: 0,
        };
        let reply = self.send(m, &mut calibration, &greedy, 1)?;
        let per_line = reply.timings.prompt_tokens as f64 / CALIBRATION_LINES as f64;
        if !(2.0..=256.0).contains(&per_line) {
            return Err(FailCode::NeedleCalibration.into());
        }
        let lines = (NEEDLE_FILL_TOKENS as f64 / per_line) as u64;

        let room = self
            .base
            .ctx
            .saturating_sub(NEEDLE_FILL_TOKENS + NEEDLE_MARGIN_TOKENS);
        let cap = self.card_max_output.min(room).max(1);
        r.max_output = cap;
        r.output_clamped = cap < self.card_max_output;
        let fields = self.card_fields.clone();
        let mut request = Request {
            step: StepKind::Needle,
            body: body(
                &needle_prompt(lines),
                &fields,
                cap,
                self.thinking_card,
                None,
            ),
            timeout_ms: 0,
        };
        let reply = self.send(m, &mut request, &fields, cap)?;
        r.prompt_tokens = reply.timings.prompt_tokens;
        if r.prompt_tokens < NEEDLE_MIN_PROMPT_TOKENS {
            return Err(FailCode::NeedleShortFill.into());
        }
        r.passed = needles_found(&reply.content);
        if r.passed >= self.limits.needle_min_pass {
            Ok(())
        } else if reply.hit_output_cap {
            Err(FailCode::OutputCapHit.into())
        } else {
            Err(FailCode::NeedleBelowBar.into())
        }
    }

    fn tool(&mut self, m: &mut Meter, r: &mut StepResult) -> Result<(), Fail> {
        let fields = self.card_fields.clone();
        let (cap, clamped) = self.card_output();
        r.max_output = cap;
        r.output_clamped = clamped;
        r.reasoning = self.reasoning;
        r.total = 1;
        let mut request = Request {
            step: StepKind::ToolCall,
            body: body(
                TOOL_PROMPT,
                &fields,
                cap,
                self.thinking_card,
                Some(tool_schema()),
            ),
            timeout_ms: 0,
        };
        let reply = self.send(m, &mut request, &fields, cap)?;
        r.prompt_tokens = reply.timings.prompt_tokens;
        check_tool_call(&reply)?;
        r.passed = 1;
        Ok(())
    }

    // ── The run ────────────────────────────────────────────────────────────────────────────

    /// A baseline step: from the journal when it is there, else run and recorded.
    fn baseline_step(&mut self, kind: StepKind, applies: bool) -> Result<StepResult, TuneError> {
        if let Some(r) = self.journal.step(kind) {
            self.memo_spent = self.memo_spent.saturating_add(r.elapsed_ms);
            return Ok(r.clone());
        }
        let r = if applies {
            self.step(kind, self.base_knobs)
        } else {
            StepResult::skipped(kind)
        };
        self.record(Event::Step { result: r.clone() })?;
        Ok(r)
    }

    /// Try one candidate: from the journal when it is there, else measured and recorded. It is
    /// kept only when its speed step passes, its turn time beats the best by the required gain,
    /// and every gate the baseline passed (quality, needle, tool call) still passes.
    fn try_candidate(
        &mut self,
        knobs: Knobs,
        phase: Phase,
        best: &mut Best,
    ) -> Result<Tried, TuneError> {
        let c = match self.journal.candidate(&knobs) {
            Some(c) => {
                self.memo_spent = self.memo_spent.saturating_add(c.elapsed_ms);
                c.clone()
            }
            None => {
                if self.candidates.len() as u64 >= u64::from(self.limits.max_candidates) {
                    return Ok(Tried::Stop(Outcome::CandidateBudget));
                }
                if self.total_left() == 0 {
                    return Ok(Tried::Stop(Outcome::TimeBudget));
                }
                let started = self.now();
                let mut c = Candidate {
                    phase,
                    knobs,
                    verdict: Verdict::NotFaster,
                    speed: None,
                    turn_ms: None,
                    steps: Vec::new(),
                    elapsed_ms: 0,
                };
                let Some(verdict) = self.evaluate(&mut c, best) else {
                    // out of time part-way: nothing is recorded, the best so far stands
                    return Ok(Tried::Stop(Outcome::TimeBudget));
                };
                c.verdict = verdict;
                c.elapsed_ms = self.now().saturating_sub(started);
                self.record(Event::Candidate(c.clone()))?;
                c
            }
        };
        let kept = match (c.verdict, c.speed, c.turn_ms) {
            (Verdict::Kept, Some(speed), Some(turn_ms)) => {
                *best = Best {
                    knobs,
                    speed,
                    turn_ms,
                };
                true
            }
            _ => false,
        };
        self.candidates.push(c);
        Ok(if kept { Tried::Kept } else { Tried::Rejected })
    }

    /// `None` when the total time budget ran out before the candidate had a verdict.
    fn evaluate(&mut self, c: &mut Candidate, best: &Best) -> Option<Verdict> {
        if let Err(f) = self.launch(c.knobs) {
            return self.unless_out_of_time(Some(f.code), Verdict::LaunchFailed);
        }
        let speed = self.step(StepKind::Speed, c.knobs);
        let (measured, code) = (speed.speed.filter(|_| speed.passed()), speed.code);
        c.steps.push(speed);
        let Some(measured) = measured else {
            return self.unless_out_of_time(code, Verdict::SpeedFailed);
        };
        let turn_ms =
            measured.turn_ms(self.limits.ref_prompt_tokens, self.limits.ref_output_tokens);
        c.speed = Some(measured);
        c.turn_ms = Some(turn_ms);
        if !turn_ms.is_finite() || turn_ms > best.turn_ms * (1.0 - self.limits.min_gain) {
            return Some(Verdict::NotFaster);
        }
        let gates = [
            (StepKind::Quality, true, Verdict::QualityFailed),
            (StepKind::Needle, self.needle_gate, Verdict::NeedleFailed),
            (StepKind::ToolCall, self.tool_gate, Verdict::ToolFailed),
        ];
        for (kind, on, verdict) in gates {
            if !on {
                continue;
            }
            let r = self.step(kind, c.knobs);
            let (passed, code) = (r.passed(), r.code);
            c.steps.push(r);
            if !passed {
                return self.unless_out_of_time(code, verdict);
            }
        }
        Some(Verdict::Kept)
    }

    fn unless_out_of_time(&self, code: Option<FailCode>, verdict: Verdict) -> Option<Verdict> {
        (code != Some(FailCode::TotalBudget) && self.total_left() > 0).then_some(verdict)
    }

    fn done(
        &mut self,
        outcome: Outcome,
        failed_step: Option<StepKind>,
        steps: Vec<StepResult>,
        best: Option<&Best>,
    ) -> Result<Summary, TuneError> {
        let baseline_speed = steps
            .iter()
            .find(|s| s.step == StepKind::Speed)
            .and_then(|s| s.speed);
        let best_knobs = best.map_or(self.base_knobs, |b| b.knobs);
        let (cap, _) = self.card_output();
        let mut sampling: BTreeMap<String, f64> = self
            .card_fields
            .iter()
            .map(|(k, v)| ((*k).to_string(), *v))
            .collect();
        sampling.insert("n_predict".into(), cap as f64);
        let finished_ms = self.now();
        let summary = Summary {
            outcome,
            failed_step,
            baseline: self.base_knobs,
            baseline_args: self.base.args(),
            ctx: self.base.ctx,
            sampling,
            reasoning: self.reasoning,
            best: best_knobs,
            best_args: best_knobs.args(self.base),
            baseline_speed,
            best_speed: best.map(|b| b.speed).or(baseline_speed),
            steps,
            candidates: std::mem::take(&mut self.candidates),
            started_ms: self.journal.started_ms.unwrap_or(self.session_start),
            finished_ms,
            spent_ms: self.spent(),
        };
        self.record(Event::Done(summary.clone()))?;
        Ok(summary)
    }

    fn go(&mut self) -> Result<Summary, TuneError> {
        if self.journal.start.is_none() {
            self.record(Event::Start {
                baseline: self.base_knobs,
                baseline_args: self.base.args(),
                ctx: self.base.ctx,
            })?;
        }
        let mut steps: Vec<StepResult> = Vec::new();

        // Required steps: the model must load, be measurable and pass quality at card settings.
        for kind in [StepKind::Smoke, StepKind::Speed, StepKind::Quality] {
            let r = self.baseline_step(kind, true)?;
            let (passed, code) = (r.passed(), r.code);
            steps.push(r);
            if !passed {
                let outcome = if code == Some(FailCode::TotalBudget) {
                    Outcome::TimeBudget
                } else {
                    Outcome::Failed
                };
                return self.done(outcome, Some(kind), steps, None);
            }
        }
        // Gates a candidate must keep passing if the baseline passes them.
        let needle = self.baseline_step(StepKind::Needle, self.base.ctx >= NEEDLE_CTX)?;
        self.needle_gate = needle.passed();
        steps.push(needle);
        let tool = self.baseline_step(StepKind::ToolCall, true)?;
        self.tool_gate = tool.passed();
        steps.push(tool);

        let speed = steps
            .iter()
            .find(|s| s.step == StepKind::Speed)
            .and_then(|s| s.speed);
        let Some(speed) = speed else {
            return self.done(Outcome::Failed, Some(StepKind::Speed), steps, None);
        };
        let mut best = Best {
            knobs: self.base_knobs,
            speed,
            turn_ms: speed.turn_ms(self.limits.ref_prompt_tokens, self.limits.ref_output_tokens),
        };
        let mut stop: Option<Outcome> = None;

        // MTP tune: every draft depth of the ladder, when the baseline has a head.
        let mut mtp = StepResult::skipped(StepKind::MtpTune);
        if self.space.mtp {
            mtp.status = Status::Pass;
            for depth in MTP_LADDER {
                let knobs = Knobs {
                    mtp_draft: depth,
                    ..best.knobs
                };
                if knobs == self.base_knobs || self.seen(&knobs) {
                    continue;
                }
                match self.try_candidate(knobs, Phase::MtpTune, &mut best)? {
                    Tried::Kept => mtp.passed += 1,
                    Tried::Rejected => {}
                    Tried::Stop(outcome) => {
                        stop = Some(outcome);
                        break;
                    }
                }
                mtp.total += 1;
            }
            mtp.elapsed_ms = self.candidates.iter().map(|c| c.elapsed_ms).sum();
        }
        if stop.is_none() && self.journal.step(StepKind::MtpTune).is_none() {
            self.record(Event::Step {
                result: mtp.clone(),
            })?;
        }
        steps.push(mtp);

        // Coordinate search: one knob at a time, a move at a time while it keeps getting faster.
        let mut round = 0;
        while stop.is_none() {
            let mut improved = false;
            'knobs: for knob in Knob::ORDER {
                for up in [true, false] {
                    let mut moved = false;
                    while let Some(knobs) = self.space.step(&best.knobs, knob, up) {
                        if knobs == self.base_knobs || self.seen(&knobs) {
                            break;
                        }
                        match self.try_candidate(knobs, Phase::Search, &mut best)? {
                            Tried::Kept => moved = true,
                            Tried::Rejected => break,
                            Tried::Stop(outcome) => {
                                stop = Some(outcome);
                                break 'knobs;
                            }
                        }
                    }
                    if moved {
                        improved = true;
                        break;
                    }
                }
            }
            round += 1;
            if stop.is_none() {
                if !improved {
                    stop = Some(Outcome::Peak);
                } else if round >= self.limits.max_rounds {
                    stop = Some(Outcome::CandidateBudget);
                }
            }
        }
        self.done(stop.unwrap_or(Outcome::Peak), None, steps, Some(&best))
    }

    /// Whether this configuration was already tried in this run.
    fn seen(&self, knobs: &Knobs) -> bool {
        self.candidates.iter().any(|c| c.knobs == *knobs)
    }
}
