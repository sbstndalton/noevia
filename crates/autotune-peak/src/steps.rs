//! Step vocabulary, the fixed synthetic prompts and their scripted checks, and request bodies.

use crate::engine::{EngineError, LogEntry, Reply};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// The steps, in the order they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StepKind {
    Smoke,
    Speed,
    Quality,
    Needle,
    ToolCall,
    MtpTune,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Pass,
    Fail,
    /// The step does not apply (context under 131072 for the needle, no MTP head).
    Skipped,
}

/// Why a step failed. Fixed codes only: no prompt, answer or engine text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailCode {
    LaunchFailed,
    OutOfMemory,
    Timeout,
    Transport,
    Rejected,
    ContextOverflow,
    /// A sampling value the request carried is not what the engine's request log shows.
    SamplingDropped,
    /// The engine's request log has no entry for the request.
    LogMissing,
    EmptyAnswer,
    /// An answer stopped at the output cap.
    OutputCapHit,
    AnswerTooLarge,
    BadTimings,
    QualityBelowBar,
    /// The corpus could not be sized from the calibration request.
    NeedleCalibration,
    /// The engine counted fewer prompt tokens than a 128K fill needs.
    NeedleShortFill,
    NeedleBelowBar,
    ToolCallMissing,
    ToolCallInvalid,
    /// The step used up its own time budget.
    StepBudget,
    /// The run used up its total time budget.
    TotalBudget,
}

impl From<EngineError> for FailCode {
    fn from(e: EngineError) -> FailCode {
        match e {
            EngineError::LaunchFailed => FailCode::LaunchFailed,
            EngineError::OutOfMemory => FailCode::OutOfMemory,
            EngineError::Timeout => FailCode::Timeout,
            EngineError::Transport => FailCode::Transport,
            EngineError::Rejected => FailCode::Rejected,
            EngineError::ContextOverflow => FailCode::ContextOverflow,
        }
    }
}

/// Rounds a measured figure to three decimals, so it survives the JSONL journal exactly:
/// a short decimal parses back to the same `f64`, a 17-digit one may come back one unit
/// off, and a resumed run must compare candidates on the very numbers a fresh run saw.
pub(crate) fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Measured speed: the median of the speed step's runs.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Speed {
    pub prefill_tps: f64,
    pub decode_tps: f64,
    /// Time to the first answer token.
    pub first_answer_ms: f64,
}

impl Speed {
    /// The one figure candidates are compared on: the time a reference turn takes
    /// (`prompt_tokens` to read, `output_tokens` to write). Lower is faster.
    pub fn turn_ms(&self, prompt_tokens: u64, output_tokens: u64) -> f64 {
        round3(
            (prompt_tokens as f64 / self.prefill_tps + output_tokens as f64 / self.decode_tps)
                * 1000.0,
        )
    }

    pub(crate) fn valid(&self) -> bool {
        let ok = |v: f64| v.is_finite() && v > 0.0;
        ok(self.prefill_tps)
            && ok(self.decode_tps)
            && self.first_answer_ms.is_finite()
            && self.first_answer_ms >= 0.0
    }
}

/// One step's outcome: numbers and codes only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepResult {
    pub step: StepKind,
    pub status: Status,
    pub code: Option<FailCode>,
    /// With [`FailCode::SamplingDropped`]: the engine's name of the field (`top_k`, ...).
    pub field: Option<String>,
    /// Requests sent, retries included.
    pub requests: u32,
    pub elapsed_ms: u64,
    /// Checks passed / checks made (tasks, needles, runs, candidates kept / tried).
    pub passed: u32,
    pub total: u32,
    pub speed: Option<Speed>,
    /// The largest prompt the engine counted in this step.
    pub prompt_tokens: u64,
    /// The output cap the step's requests carried.
    pub max_output: u64,
    /// The cap is lower than the card's because the context cannot hold the card's.
    pub output_clamped: bool,
    /// Thinking was asked for.
    pub reasoning: bool,
}

impl StepResult {
    pub(crate) fn new(step: StepKind) -> StepResult {
        StepResult {
            step,
            status: Status::Fail,
            code: None,
            field: None,
            requests: 0,
            elapsed_ms: 0,
            passed: 0,
            total: 0,
            speed: None,
            prompt_tokens: 0,
            max_output: 0,
            output_clamped: false,
            reasoning: false,
        }
    }

    pub(crate) fn skipped(step: StepKind) -> StepResult {
        StepResult {
            status: Status::Skipped,
            ..StepResult::new(step)
        }
    }

    pub fn passed(&self) -> bool {
        self.status == Status::Pass
    }
}

// ── Sampling in the engine's native fields ─────────────────────────────────────────────────

/// Keys the engine reads as integers.
const INTEGER_KEYS: [&str; 2] = ["top_k", "n_predict"];
/// The seed every request carries, so a rerun asks the engine for the same draw.
pub const SEED: u64 = 3068;

/// Greedy settings for the smoke and speed steps, in the engine's native keys.
pub fn greedy_fields() -> Vec<(&'static str, f64)> {
    vec![
        ("temperature", 0.0),
        ("top_p", 1.0),
        ("top_k", 0.0),
        ("min_p", 0.0),
    ]
}

/// A request body the engine server parses itself. Every sampling value is a top-level key under
/// the engine's own name; nothing is left for a client SDK to translate (it would drop `top_k`,
/// `min_p` and `repeat_penalty`). `thinking` sets the template's `enable_thinking` kwarg when the
/// template has one.
pub fn body(
    prompt: &str,
    fields: &[(&'static str, f64)],
    n_predict: u64,
    thinking: Option<bool>,
    tools: Option<Value>,
) -> Value {
    let mut m = Map::new();
    m.insert(
        "messages".into(),
        json!([{ "role": "user", "content": prompt }]),
    );
    for (k, v) in fields {
        if *k == "n_predict" {
            continue;
        }
        let v = if INTEGER_KEYS.contains(k) {
            json!(*v as u64)
        } else {
            json!(*v)
        };
        m.insert((*k).into(), v);
    }
    m.insert("n_predict".into(), json!(n_predict));
    m.insert("seed".into(), json!(SEED));
    m.insert("stream".into(), json!(false));
    m.insert("cache_prompt".into(), json!(false));
    if let Some(on) = thinking {
        m.insert(
            "chat_template_kwargs".into(),
            json!({ "enable_thinking": on }),
        );
    }
    if let Some(t) = tools {
        m.insert("tools".into(), t);
    }
    Value::Object(m)
}

/// The first sampling field of `sent` (plus `n_predict`) the engine's log entry does not show
/// with the sent value.
pub fn dropped_field(
    sent: &[(&'static str, f64)],
    n_predict: u64,
    entry: &LogEntry,
) -> Option<&'static str> {
    let same = |k: &str, v: f64| {
        entry
            .applied
            .get(k)
            .is_some_and(|got| (got - v).abs() <= 1e-6 * v.abs().max(1.0))
    };
    for (k, v) in sent {
        if *k != "n_predict" && !same(k, *v) {
            return Some(*k);
        }
    }
    (!same("n_predict", n_predict as f64)).then_some("n_predict")
}

// ── Quality: a fixed small synthetic task set with scripted checks ─────────────────────────

/// How an answer is checked. No judging: exact, token or parse checks only.
#[derive(Clone, Copy, Debug)]
pub enum Check {
    /// The last whole number in the answer is this.
    LastInteger(i64),
    /// The answer contains this text.
    Contains(&'static str),
    /// The answer's last word, less trailing punctuation, is one of these.
    LastWord(&'static [&'static str]),
    /// The text from the first `{` to the last `}` parses as exactly this JSON object of integers.
    JsonObject(&'static [(&'static str, i64)]),
    /// The last non-empty line is exactly these items, comma separated (case and spaces ignored).
    List(&'static [&'static str]),
}

/// One quality task.
#[derive(Clone, Copy, Debug)]
pub struct Task {
    pub id: &'static str,
    pub prompt: &'static str,
    pub check: Check,
}

const TASKS: [Task; 6] = [
    Task {
        id: "multiply",
        prompt: "What is 17 times 23? Reply with the number only.",
        check: Check::LastInteger(391),
    },
    Task {
        id: "marbles",
        prompt: "A crate holds 3 boxes with 4 marbles in each box. 5 marbles are taken out. How many marbles are left? Reply with the number only.",
        check: Check::LastInteger(7),
    },
    Task {
        id: "echo",
        prompt: "Repeat this code exactly and write nothing else: QA-7341-ZETA",
        check: Check::Contains("QA-7341-ZETA"),
    },
    Task {
        id: "json",
        prompt: "Reply with only a JSON object in which the key \"a\" is 1 and the key \"b\" is 2.",
        check: Check::JsonObject(&[("a", 1), ("b", 2)]),
    },
    Task {
        id: "sort",
        prompt: "Sort these words alphabetically and reply with only the words on one line, separated by commas: pear, apple, mango",
        check: Check::List(&["apple", "mango", "pear"]),
    },
    Task {
        id: "compare",
        prompt: "Which number is larger, 0.8 or 0.75? Reply with the number only.",
        check: Check::LastWord(&["0.8", "0.80"]),
    },
];

/// The quality task set. Fixed: the same tasks for every model and every candidate.
pub fn quality_tasks() -> &'static [Task] {
    &TASKS
}

fn last_integer(answer: &str) -> Option<i64> {
    let b = answer.as_bytes();
    let end = b.iter().rposition(u8::is_ascii_digit)?;
    let mut start = end;
    while start > 0 && b.get(start - 1).is_some_and(u8::is_ascii_digit) {
        start -= 1;
    }
    // a digit run inside a decimal ("0.75") is not a whole number
    if start > 1
        && b.get(start - 1) == Some(&b'.')
        && b.get(start - 2).is_some_and(u8::is_ascii_digit)
    {
        return None;
    }
    let neg = start > 0 && b.get(start - 1) == Some(&b'-');
    let n: i64 = answer.get(start..=end)?.parse().ok()?;
    Some(if neg { -n } else { n })
}

impl Task {
    /// Whether `answer` (the answer text, thinking already removed) passes this task's check.
    pub fn passes(&self, answer: &str) -> bool {
        match self.check {
            Check::LastInteger(n) => last_integer(answer) == Some(n),
            Check::Contains(s) => answer.contains(s),
            Check::LastWord(words) => answer
                .split_whitespace()
                .next_back()
                .map(|w| w.trim_end_matches(['.', ',', '!', '*', '`']))
                .map(|w| w.trim_start_matches(['*', '`']))
                .is_some_and(|w| words.contains(&w)),
            Check::JsonObject(want) => {
                let (Some(a), Some(z)) = (answer.find('{'), answer.rfind('}')) else {
                    return false;
                };
                let Some(Ok(Value::Object(got))) =
                    answer.get(a..=z).map(serde_json::from_str::<Value>)
                else {
                    return false;
                };
                got.len() == want.len()
                    && want
                        .iter()
                        .all(|(k, v)| got.get(*k).and_then(Value::as_i64) == Some(*v))
            }
            Check::List(want) => {
                let Some(line) = answer.lines().rev().find(|l| !l.trim().is_empty()) else {
                    return false;
                };
                let got: Vec<String> = line
                    .trim()
                    .trim_end_matches('.')
                    .split(',')
                    .map(|w| w.trim().to_ascii_lowercase())
                    .collect();
                got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g == w)
            }
        }
    }
}

// ── Smoke and speed prompts ────────────────────────────────────────────────────────────────

pub const SMOKE_PROMPT: &str = "Reply with the single word: ready";
/// Output cap of the smoke request and of each speed run.
pub const SHORT_OUTPUT: u64 = 256;
/// Corpus lines in the speed prompt (about 3K tokens), less on a small context.
pub const SPEED_LINES: u64 = 200;

/// The speed step's prompt: synthetic entries to read, then a short instruction.
pub fn speed_prompt(ctx: u64) -> String {
    let lines = SPEED_LINES.min(ctx / 64).max(8);
    let mut s = String::new();
    for i in 0..lines {
        s.push_str(&corpus_line(i));
        s.push('\n');
    }
    s.push_str("Count from 1 to 60, one number per line.");
    s
}

// ── 128K needle: a synthetic corpus with ten needles ───────────────────────────────────────

/// The context the needle step proves.
pub const NEEDLE_CTX: u64 = 131_072;
/// Tokens of corpus the needle prompt aims for: nine tenths of [`NEEDLE_CTX`].
pub const NEEDLE_FILL_TOKENS: u64 = NEEDLE_CTX / 10 * 9;
/// The engine must count at least this many prompt tokens for the step to count as a 128K fill.
pub const NEEDLE_MIN_PROMPT_TOKENS: u64 = NEEDLE_CTX / 10 * 8;
/// Tokens kept free between the fill, the output cap and the context end.
pub const NEEDLE_MARGIN_TOKENS: u64 = 1024;
/// Corpus lines in the calibration request that measures tokens per line.
pub const CALIBRATION_LINES: u64 = 256;
/// Most corpus lines a needle prompt may have.
pub const MAX_CORPUS_LINES: u64 = 60_000;

const NEEDLE_NAMES: [&str; 10] = [
    "QA-ALDER", "QA-BIRCH", "QA-CEDAR", "QA-DOVER", "QA-ELDER", "QA-FERRO", "QA-GROVE", "QA-HAZEL",
    "QA-IRONS", "QA-JUNIP",
];
pub const NEEDLES: u32 = NEEDLE_NAMES.len() as u32;

fn mix(i: u64) -> u64 {
    i.wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407)
        >> 33
}

/// Line `i` of the synthetic corpus. Same `i`, same line.
pub fn corpus_line(i: u64) -> String {
    let x = mix(i);
    format!(
        "Entry {i:06}: shelf {} holds item {}.",
        x % 97,
        (x >> 8) % 10_000
    )
}

/// The ten needles as (name, six-digit code).
pub fn needles() -> Vec<(&'static str, u32)> {
    NEEDLE_NAMES
        .iter()
        .zip(0u64..)
        .map(|(n, i)| (*n, 100_000 + (mix(i + 7919) % 900_000) as u32))
        .collect()
}

/// `lines` corpus lines with the ten needles spread evenly through them, then the question.
pub fn needle_prompt(lines: u64) -> String {
    let lines = lines.min(MAX_CORPUS_LINES);
    let needles = needles();
    let mut at = needles
        .iter()
        .zip(0u64..)
        .map(|(n, i)| (lines * (2 * i + 1) / 20, n))
        .peekable();
    let mut s = String::with_capacity((lines as usize).saturating_mul(44));
    for i in 0..lines {
        while let Some((_, (name, code))) = at.next_if(|(pos, _)| *pos <= i) {
            s.push_str(&format!("The access code for {name} is {code}.\n"));
        }
        s.push_str(&corpus_line(i));
        s.push('\n');
    }
    for (_, (name, code)) in at {
        s.push_str(&format!("The access code for {name} is {code}.\n"));
    }
    s.push_str(
        "Using only the entries above, give the access code for each of these names, one per line as name: code. Names: ",
    );
    s.push_str(&NEEDLE_NAMES.join(", "));
    s
}

/// The calibration prompt: [`CALIBRATION_LINES`] corpus lines, to measure tokens per line.
pub fn calibration_prompt() -> String {
    let mut s = String::new();
    for i in 0..CALIBRATION_LINES {
        s.push_str(&corpus_line(i));
        s.push('\n');
    }
    s
}

/// How many needle codes the answer has.
pub fn needles_found(answer: &str) -> u32 {
    needles()
        .iter()
        .filter(|(_, code)| answer.contains(&code.to_string()))
        .count() as u32
}

// ── Tool call: one synthetic tool ──────────────────────────────────────────────────────────

pub const TOOL_NAME: &str = "lookup_order";
pub const TOOL_ORDER_ID: &str = "QA-1042";
pub const TOOL_PROMPT: &str = "Use the lookup_order tool to look up order QA-1042.";

/// The synthetic tool's schema, in the chat API's `tools` shape.
pub fn tool_schema() -> Value {
    json!([{
        "type": "function",
        "function": {
            "name": TOOL_NAME,
            "description": "Look up one order by its id.",
            "parameters": {
                "type": "object",
                "properties": { "order_id": { "type": "string" } },
                "required": ["order_id"]
            }
        }
    }])
}

/// Most tool calls of one reply that are looked at.
pub const MAX_TOOL_CALLS: usize = 16;
/// Largest tool-call argument text that is parsed.
pub const MAX_TOOL_ARGUMENT_BYTES: usize = 16 * 1024;

/// `Ok` when the reply has a call of the synthetic tool whose arguments parse to the asked order.
pub fn check_tool_call(reply: &Reply) -> Result<(), FailCode> {
    if reply.tool_calls.is_empty() {
        return Err(FailCode::ToolCallMissing);
    }
    let ok = reply.tool_calls.iter().take(MAX_TOOL_CALLS).any(|c| {
        c.name == TOOL_NAME
            && c.arguments.len() <= MAX_TOOL_ARGUMENT_BYTES
            && serde_json::from_str::<Value>(&c.arguments).is_ok_and(|v| {
                v.as_object().is_some_and(|o| {
                    o.len() == 1 && o.get("order_id").and_then(Value::as_str) == Some(TOOL_ORDER_ID)
                })
            })
    });
    if ok {
        Ok(())
    } else {
        Err(FailCode::ToolCallInvalid)
    }
}
