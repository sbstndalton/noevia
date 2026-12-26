//! Provider backend for Novie's ask-bigger: his sign-ins through the CLI runner, or a fake provider in tests.

use super::types::{AskProviderId, MAX_ANSWER_BYTES};
use crate::cli_provider_routes::{call_within, RunnerPaths};
use cli_runner_proto::{Cli, Op, Refusal, Request as RunnerRequest, TurnLine, TurnRequest};
use serde_json::Value;
use std::time::Duration;
use tokio::io::AsyncBufReadExt as _;
use tokio::sync::oneshot;

const STATUS_TIMEOUT: Duration = Duration::from_secs(10);
const TURN_START_TIMEOUT: Duration = Duration::from_secs(60);

/// Readiness reported for one sign-in provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    NotSignedIn,
    WrongVersion,
    Unavailable,
}

/// Result of a provider run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done {
        text: String,
        cut: bool,
        warning_reset: Option<i64>,
    },
    Refused,
    SignedOut,
    Paused {
        until: Option<i64>,
    },
    Failed,
}

/// Handle to cancel a running question (either in the runner by `turn_id`, or a fake future).
#[derive(Clone, Debug)]
pub enum CancelTarget {
    Runner { cli: Cli, turn_id: Option<u64> },
    Fake,
}

/// Checks whether `provider` is ready via the CLI runner (`installed && turns && state == "signed_in" && pinned`).
/// Older runners omit `pinned` (deserializes as `false`), returning [`Readiness::WrongVersion`].
pub async fn runner_readiness(paths: &RunnerPaths, account: &str, provider: AskProviderId) -> Readiness {
    let cli = provider.cli();
    let Ok(conn) = call_within(
        STATUS_TIMEOUT,
        paths,
        account,
        Op::Status,
        Some(cli),
        RunnerRequest::default(),
    )
    .await
    else {
        return Readiness::Unavailable;
    };
    if !conn.answer.ok {
        return Readiness::Unavailable;
    }
    let Some(facts) = conn
        .answer
        .providers
        .as_deref()
        .and_then(|list| list.iter().find(|f| f.cli == cli))
    else {
        return Readiness::Unavailable;
    };
    // Read `pinned` from the raw JSON line so this server builds independently of the runner PR
    // while still failing closed (older runners omit `pinned` -> None -> WrongVersion).
    let pinned = serde_json::from_str::<Value>(conn.raw_first.trim_end())
        .ok()
        .and_then(|v| {
            v.get("providers")?
                .as_array()?
                .iter()
                .find(|p| p.get("cli").and_then(Value::as_str) == Some(cli.as_str()))?
                .get("pinned")?
                .as_bool()
        })
        .unwrap_or(false);
    if !facts.installed || !facts.turns || !pinned {
        return Readiness::WrongVersion;
    }
    if facts.state != "signed_in" {
        return Readiness::NotSignedIn;
    }
    Readiness::Ready
}

/// Starts one sign-in turn with ONLY `question` as the prompt (no history, tools, files or memory).
/// Calls `on_started` with the runner's `turn_id` before streaming so preemption/stop can cancel that exact turn.
pub async fn run_runner_turn(
    paths: &RunnerPaths,
    account: &str,
    provider: AskProviderId,
    model: Option<String>,
    question: String,
    started_tx: oneshot::Sender<Result<CancelTarget, RunnerStartErr>>,
) -> Outcome {
    let cli = provider.cli();
    let req = RunnerRequest {
        turn: Some(TurnRequest {
            prompt: question,
            model,
            effort: None,
        }),
        ..RunnerRequest::default()
    };
    let conn = match call_within(TURN_START_TIMEOUT, paths, account, Op::Turn, Some(cli), req).await
    {
        Ok(c) if c.answer.ok => c,
        Ok(c) => {
            let err = match c.answer.refusal {
                Some(Refusal::Busy) => RunnerStartErr::Busy,
                Some(Refusal::NotInstalled) => RunnerStartErr::NotReady,
                _ => RunnerStartErr::Failed,
            };
            let _ = started_tx.send(Err(err));
            return Outcome::Failed;
        }
        Err(_) => {
            let _ = started_tx.send(Err(RunnerStartErr::Failed));
            return Outcome::Failed;
        }
    };
    let turn_id = conn.answer.turn_id;
    let _ = started_tx.send(Ok(CancelTarget::Runner { cli, turn_id }));

    let mut lines = conn.rest.lines();
    let mut text = String::new();
    let mut cut = false;
    let mut warning_reset: Option<i64> = None;
    let mut saw_result = false;
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(parsed) = serde_json::from_str::<TurnLine>(&line) else {
            return Outcome::Failed;
        };
        match parsed {
            TurnLine::Turn { ev } => match classify_turn_event(&ev, &mut text, &mut cut) {
                EventStep::Continue => {}
                EventStep::Warning(reset) => warning_reset = reset.or(warning_reset),
                EventStep::ResultOk => saw_result = true,
                EventStep::Terminal(out) => return out,
            },
            TurnLine::End => break,
        }
    }
    if saw_result {
        Outcome::Done {
            text,
            cut,
            warning_reset,
        }
    } else {
        Outcome::Failed
    }
}

pub enum RunnerStartErr {
    Busy,
    NotReady,
    Failed,
}

enum EventStep {
    Continue,
    Warning(Option<i64>),
    ResultOk,
    Terminal(Outcome),
}

fn classify_turn_event(ev: &Value, text: &mut String, cut: &mut bool) -> EventStep {
    match ev.get("type").and_then(Value::as_str) {
        Some("init") => EventStep::Continue,
        Some("text") => {
            if let Some(chunk) = ev.get("text").and_then(Value::as_str) {
                let left = MAX_ANSWER_BYTES.saturating_sub(text.len());
                if left == 0 {
                    *cut = true;
                } else if chunk.len() <= left {
                    text.push_str(chunk);
                } else {
                    let mut end = left;
                    while !chunk.is_char_boundary(end) {
                        end -= 1;
                    }
                    if let Some(head) = chunk.get(..end) {
                        text.push_str(head);
                    }
                    *cut = true;
                }
            }
            EventStep::Continue
        }
        Some("rate_limit") => {
            if ev.get("status").and_then(Value::as_str) == Some("allowed_warning") {
                EventStep::Warning(ev.get("resetsAt").and_then(Value::as_i64))
            } else {
                EventStep::Continue
            }
        }
        Some("result") => {
            if ev.get("ok").and_then(Value::as_bool) == Some(true) {
                EventStep::ResultOk
            } else {
                EventStep::Terminal(Outcome::Failed)
            }
        }
        Some("error") => {
            let kind = ev.get("kind").and_then(Value::as_str).unwrap_or("failed");
            let resets = ev.get("resetsAt").and_then(Value::as_i64);
            let out = match kind {
                "refused" => Outcome::Refused,
                "not_signed_in" => Outcome::SignedOut,
                "usage_limit" | "pause" => Outcome::Paused { until: resets },
                _ => Outcome::Failed,
            };
            EventStep::Terminal(out)
        }
        // Any unexpected event (e.g. tool_use) fails closed without relaying it.
        _ => EventStep::Terminal(Outcome::Failed),
    }
}

/// Cancels a running question's exact `turn_id` on the runner.
pub async fn cancel_runner_turn(paths: &RunnerPaths, account: &str, cli: Cli, turn_id: Option<u64>) {
    let _ = call_within(
        STATUS_TIMEOUT,
        paths,
        account,
        Op::TurnCancel,
        Some(cli),
        RunnerRequest {
            turn_id,
            ..RunnerRequest::default()
        },
    )
    .await;
}
