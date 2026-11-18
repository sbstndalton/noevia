//! The engine behind a trait: launch, request, request log, stop.

use crate::knobs::Knobs;
use crate::steps::StepKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Why the engine could not do what was asked. A fixed code, never engine output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EngineError {
    /// The engine did not come up with this configuration.
    LaunchFailed,
    /// The engine ran out of memory loading or running this configuration.
    OutOfMemory,
    /// The launch or request passed its timeout. The implementation has given up on it.
    Timeout,
    /// The connection failed or the reply could not be read.
    Transport,
    /// The engine refused the request.
    Rejected,
    /// The prompt and output do not fit the context.
    ContextOverflow,
}

/// What to launch: the argv items for the engine (fixed items, no shell; never sampling flags)
/// and the same knob values typed.
#[derive(Clone, Debug, PartialEq)]
pub struct LaunchConfig {
    pub args: Vec<String>,
    pub knobs: Knobs,
    pub ctx: u64,
    /// The engine must be answering within this, or the launch fails with
    /// [`EngineError::Timeout`].
    pub timeout_ms: u64,
}

/// One request. `body` is the JSON the engine server itself parses: sampling is in the engine's
/// native keys at the top level (`top_k`, `min_p`, `repeat_penalty`, `n_predict`, ...). An
/// implementation must send it unchanged; a client SDK that rebuilds the body drops those keys
/// without an error, which the loop then reports as [`crate::FailCode::SamplingDropped`].
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub step: StepKind,
    pub body: Value,
    /// The implementation must return by then ([`EngineError::Timeout`]) and stop the generation.
    pub timeout_ms: u64,
}

/// The engine's own timing figures for one request.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Timings {
    pub prompt_tokens: u64,
    pub prompt_ms: f64,
    pub predicted_tokens: u64,
    pub predicted_ms: f64,
}

/// A tool call the engine parsed out of the answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolCall {
    pub name: String,
    /// The arguments as the engine returned them (JSON text).
    pub arguments: String,
}

/// The engine's answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    /// The answer text without any thinking block.
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub timings: Timings,
    /// From sending the request to the first answer token (after any thinking).
    pub first_answer_ms: f64,
    /// The generation stopped at the output cap, not at an end token.
    pub hit_output_cap: bool,
}

/// One line of the engine's request log: the sampling values the engine says it ran a request
/// with, under its own names (`temperature`, `top_p`, `top_k`, `min_p`, `presence_penalty`,
/// `repeat_penalty`, `n_predict`). A value the request did not carry shows the engine's default
/// here, which is how a dropped field is seen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LogEntry {
    pub applied: BTreeMap<String, f64>,
}

/// The engine under test. One model, one instance at a time.
pub trait Engine {
    /// Start the engine with this configuration and wait until it answers. Called only when no
    /// instance is running.
    fn launch(&mut self, config: &LaunchConfig) -> Result<(), EngineError>;
    /// Send one request and wait for the whole answer.
    fn request(&mut self, request: &Request) -> Result<Reply, EngineError>;
    /// The engine's request log since the last launch, oldest first: one entry per request the
    /// engine ran. Read from the engine (its log or its reply's own settings echo), never from
    /// what the client meant to send.
    fn request_log(&mut self) -> Result<Vec<LogEntry>, EngineError>;
    /// Stop the running instance, if any, and wait for it to be gone.
    fn stop(&mut self);
}

/// Wall time in milliseconds since the Unix epoch. Passed in so the loop itself never reads a
/// clock and tests run on a scripted one.
pub trait Clock {
    fn now_ms(&self) -> u64;
}
