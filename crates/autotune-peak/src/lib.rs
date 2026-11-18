//! The scripted tune loop for a downloaded model (noevia#3068 part 3): from the hardware
//! baseline ([`hw_baseline::Baseline`], part 2) and the model hub card's settings
//! ([`model_card_settings::CardSettings`], part 1), measure step by step to the fastest
//! configuration that still passes every check, and journal each result.
//!
//! Nothing here guesses, learns or asks a model to judge: every pass or fail is an exact, token
//! or parse check on fixed synthetic prompts, and the same engine behaviour gives the same run.
//! The crate does no IO of its own. The engine is behind [`Engine`], time behind [`Clock`], and
//! records go through a writer the caller passes in.
//!
//! This is a new crate, not an extension of `autotune-plan`: that planner's model is one step at
//! a time over context rungs and KV types, byte-for-byte equal to its JavaScript twin, with no
//! notion of speed, card settings or a search over engine knobs. The two do not share a plan
//! shape, so the peak loop stands alone and reuses the baseline's flags ([`Baseline::args`]).
//! The detect, check, then benchmark shape follows
//! github.com/bramvanoploo/strata-performance-setup (MIT; ideas only, no code taken).
//!
//! [`Baseline::args`]: hw_baseline::Baseline::args
//!
//! # Steps
//!
//! In order, each inside its own time budget, each request tried at most [`Limits::attempts`]
//! times (only a timeout or a transport error is retried, a wrong answer never):
//!
//! 1. **Smoke**: launch with the baseline and get one short answer.
//! 2. **Speed**: a fixed synthetic prompt, greedy, [`Limits::speed_runs`] times; the medians of
//!    prefill tok/s, decode tok/s and time to first answer, from the engine's own timings.
//! 3. **Quality at card settings**: six fixed synthetic tasks ([`quality_tasks`]) sent with the
//!    card's sampling, the card's thinking mode and the card's output budget; five must pass.
//! 4. **128K needle**, only when the baseline context is at least 131072: a synthetic corpus
//!    filling nine tenths of 131072 tokens (sized by a calibration request, counted by the
//!    engine) with ten needles; nine must be recalled.
//! 5. **Tool call**: one synthetic tool; the reply must carry a call of it whose arguments parse
//!    to the asked value.
//! 6. **MTP tune**, when the baseline has an MTP head: every draft depth of [`MTP_LADDER`] as a
//!    candidate.
//!
//! Smoke, speed and quality are required: when one fails on the baseline the run ends as
//! [`Outcome::Failed`]. The needle and tool-call results are recorded either way, and become
//! gates for candidates only if the baseline passes them.
//!
//! Then a **coordinate search** over ubatch, batch, KV type, the offload count and the MTP draft
//! depth ([`Space`]): one knob at a time, one ladder move at a time, continuing in a direction
//! while it keeps winning. A candidate is relaunched and measured; it is kept only when its
//! reference turn time ([`Speed::turn_ms`]) is lower than the best by at least
//! [`Limits::min_gain`] *and* quality, and the needle and tool gates, still pass at card
//! settings. A faster configuration that fails a gate is rejected and recorded with its verdict.
//! The search ends when a whole round keeps nothing ([`Outcome::Peak`]), or at the candidate,
//! round or time budget (the best so far is the result).
//!
//! # Sampling goes in the engine's native fields, and is checked there
//!
//! OpenAI-style client SDKs silently drop `top_k`, `min_p` and the repeat penalty. Every request
//! body here ([`body`]) carries the sampling as top-level keys under the engine's own names
//! ([`model_card_settings::Recommended::native_request_fields`]), and after every request the
//! loop reads the engine's request log ([`Engine::request_log`]) and compares each value it sent
//! with what the engine says it applied. A value that did not arrive fails the step with
//! [`FailCode::SamplingDropped`] and the field's name; it is never retried and never ignored.
//!
//! A card's settings (thinking on, temperature near 1.0, a long output budget) are not greedy
//! test settings. The quality, needle and tool steps send the card's output budget (lowered only
//! to what the context can hold, and recorded as `output_clamped` when it is), not a small
//! default: a too-low cap cuts a thinking model off before its answer and makes it look worse.
//! An answer that stops at the cap is reported as [`FailCode::OutputCapHit`].
//!
//! # Journal, resume and bounds
//!
//! Each finished step and candidate is appended as one JSON line ([`Record`]) keyed by run id,
//! model sha, card revision and hardware fingerprint; the last line of a run is its [`Summary`]
//! (baseline, every step result, every candidate, the chosen configuration, timestamps). A run
//! that is interrupted is resumed by calling [`Tuner::run`] again with the journal text:
//! finished steps and candidates are read back, not run again, and their time still counts
//! against the budget. [`compact`] trims a journal to the newest result per model and hardware.
//! Records hold numbers, fixed codes and engine flags, never prompt or answer text.
//!
//! Everything is bounded: total time, time per step, time per launch and request, tries per
//! request, candidates, rounds ([`Limits::sealed`]); answer, corpus, journal and line sizes.
//! Nothing here panics.

mod engine;
mod knobs;
mod steps;
mod store;
mod tune;

pub use engine::{
    Clock, Engine, EngineError, LaunchConfig, LogEntry, Reply, Request, Timings, ToolCall,
};
pub use knobs::{
    Knob, Knobs, Kv, OffloadMove, Space, BATCH_LADDER, MAX_BATCH, MAX_LAYERS, MAX_MTP_DRAFT,
    MTP_LADDER, UBATCH_LADDER,
};
pub use steps::{
    body, calibration_prompt, check_tool_call, corpus_line, dropped_field, greedy_fields,
    needle_prompt, needles, needles_found, quality_tasks, speed_prompt, tool_schema, Check,
    FailCode, Speed, Status, StepKind, StepResult, Task, CALIBRATION_LINES, MAX_CORPUS_LINES,
    MAX_TOOL_ARGUMENT_BYTES, MAX_TOOL_CALLS, NEEDLES, NEEDLE_CTX, NEEDLE_FILL_TOKENS,
    NEEDLE_MARGIN_TOKENS, NEEDLE_MIN_PROMPT_TOKENS, SEED, SHORT_OUTPUT, SMOKE_PROMPT, SPEED_LINES,
    TOOL_NAME, TOOL_ORDER_ID, TOOL_PROMPT,
};
pub use store::{
    append, compact, hardware_fingerprint, needs_compaction, Candidate, Caps, Event, Journal,
    Outcome, Phase, Record, RunKey, StoreError, Summary, Verdict, MAX_ID_BYTES, MAX_JOURNAL_BYTES,
    MAX_LINE_BYTES, MAX_LIST, VERSION,
};
pub use tune::{Limits, TuneError, TuneInput, Tuner, MAX_ANSWER_BYTES, PROMPT_ROOM};

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;
