//! The native chat executor's bridges to Node, answered by this process (slice 1 of the chat executor
//! plan, `NOEVIA_RUST_CHAT_BRIDGES=1`): the engine facts and the post-reply saves a native turn used to ask
//! core for over `/internal/chat/*`, and step supervision (core `step-supervision.cjs` through the
//! `supervise` op).
//!
//! Switch `NOEVIA_RUST_CHAT_BRIDGES` (strict: unset, empty or `0` is off, exactly `1` is on, anything else
//! refuses the start). Off, nothing here is called and every bridge call is the one it always was (the
//! request bytes, the answers and the events are unchanged).
//!
//! On, in [`chat_native`](crate::chat_native)'s `FrontHost`:
//! - `health`, `load`, `tools-allowed`, `tools-unsupported`, `runtime`, `busy` and `prefill` are answered the
//!   way `NOEVIA_RUST_CHAT_PREPARE=1` already answers them (chat_prepare_native.rs), when the front owns the
//!   model manager (a router is configured); without one they stay core's.
//! - `title-auto-named`, `title-save`, `tool-used` and `usage` are chat_saves.rs's (`NOEVIA_RUST_CHAT_SAVES`
//!   is implied; the usage half still needs core's `NOEVIA_RUST_USAGE_WRITES=1` beside it, so that exactly one
//!   process writes usage.json).
//! - `supervise` is [`supervise`] here: the step supervisor over the decision service, with the same
//!   fallbacks as step-supervision.cjs. A case it cannot answer exactly as core does (a cut that would split
//!   a surrogate pair, a TypeSafe temper outside js_pow's range, a store that cannot be read) is asked of
//!   core's `supervise` op as before; no answer there is `continue`, as ever.
//!
//! What this slice does NOT make Node-free (the Node-stopped rehearsal of 2026-11-24 stopped every chat
//! turn): the engine step's lease asks the model-load decision (`/internal/model-maintenance/load-refusal`)
//! unless `NOEVIA_RUST_LOAD_REFUSAL=rust`, and the lease is Node's unless `NOEVIA_RUST_ADMISSION_LATCH=rust`.
//! [`startup_note`] says so when this switch is on without them.
//!
//! Named differences from core's supervise op: the stepSupervision feature is read once, by the prepared
//! frame (`supervise: true`), not again at each round; the decision lane and deadline are this process's.

use crate::chat_decision_native::{self as decisions, Supervised};
use crate::decision_state::Backend;
use crate::App;
use js_json::JValue;
use std::sync::Arc;
use std::time::Duration;

pub const SWITCH: &str = "NOEVIA_RUST_CHAT_BRIDGES";

/// Strict: unset, empty or `0` is off; exactly `1` is on; anything else is an error (the start is refused).
pub fn parse_switch(raw: Option<&str>) -> Result<bool, String> {
    match raw {
        None | Some("") | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(format!("{SWITCH} must be unset, 0 or 1")),
    }
}

/// One line at start when the switch is on but a Node-off chat turn would still need Node for the engine
/// step (see the module notes); `None` when both prerequisites are set.
pub fn startup_note(load_refusal: Option<&str>, admission_latch: Option<&str>) -> Option<String> {
    let mut missing = Vec::new();
    if load_refusal != Some("rust") {
        missing.push("NOEVIA_RUST_LOAD_REFUSAL=rust");
    }
    if admission_latch != Some("rust") {
        missing.push("NOEVIA_RUST_ADMISSION_LATCH=rust");
    }
    (!missing.is_empty()).then(|| {
        format!(
            "noevia-server: chat bridges on; a chat turn still needs Node for its engine step without {}",
            missing.join(" and ")
        )
    })
}

/// The groups of bridge a front answers, for the once-per-process proof line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Engine,
    Supervise,
}

/// One line per group and process the first time the front answers it instead of core.
pub fn answered_here(group: Group) {
    static SEEN: [std::sync::Once; 2] = [std::sync::Once::new(), std::sync::Once::new()];
    let (slot, name) = match group {
        Group::Engine => (0, "engine facts"),
        Group::Supervise => (1, "supervise"),
    };
    if let Some(once) = SEEN.get(slot) {
        once.call_once(|| {
            eprintln!("noevia-server: chat bridges: {name} answered by the front ({SWITCH})");
        });
    }
}

// ── step-supervision.cjs ──────────────────────────────────────────────────────────────────────────

/// `ESCALATE_MIN_SCORE`, `ESCALATE_MARGIN`, `EPSILON`.
const ESCALATE_MIN_SCORE: f64 = 0.6;
const ESCALATE_MARGIN: f64 = 0.3;
const EPSILON: f64 = 1e-9;
/// The supervisor's own deadline cap (`getDeadlineMs` must be an integer in 1..=2000).
const MAX_DEADLINE_MS: f64 = 2000.0;

/// `confidentEscalation(scores)`: every choice scored, `escalate` at least the bar and the margin ahead of
/// the better of the other two.
pub fn confident_escalation(scores: &[(String, f64)]) -> bool {
    let get = |id: &str| scores.iter().find(|(k, _)| k == id).map(|(_, v)| *v);
    let (Some(c), Some(v), Some(e)) = (get("continue"), get("verify"), get("escalate")) else {
        return false;
    };
    if ![c, v, e].iter().all(|x| x.is_finite()) {
        return false;
    }
    let runner_up = c.max(v);
    e >= ESCALATE_MIN_SCORE - EPSILON && e - runner_up >= ESCALATE_MARGIN - EPSILON
}

/// `getDeadlineMs()` as `decide` reads it: an integer from 1 to 2000, else the round is not asked.
pub fn deadline_ms(timeout: &JValue) -> Option<u64> {
    match timeout {
        JValue::Num(n) if n.fract() == 0.0 && (1.0..=MAX_DEADLINE_MS).contains(n) =>
        {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Some(*n as u64)
        }
        _ => None,
    }
}

/// `/^ERROR/i` over a tool output (no `u` flag: ASCII case folding only).
fn starts_with_error(text: &str) -> bool {
    text.as_bytes()
        .get(..5)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"error"))
}

/// An ambiguous tool failure is never reinterpreted as a successful step.
pub fn has_error_output(outputs: &[(String, String)]) -> bool {
    outputs
        .iter()
        .any(|(role, content)| role == "tool" && starts_with_error(content))
}

/// `text.slice(-n)` by UTF-16 units; `None` when the cut would begin inside a surrogate pair (core would
/// send the lone unit; this port does not guess).
fn last_units(text: &str, n: usize) -> Option<String> {
    let units = js_json::wtf16::len(text);
    if units <= n {
        return Some(text.to_owned());
    }
    let all: Vec<u16> = text.encode_utf16().collect();
    let tail = all.get(units - n..)?;
    if tail.first().is_some_and(|u| (0xDC00..0xE000).contains(u)) {
        return None;
    }
    Some(String::from_utf16_lossy(tail))
}

/// `text.slice(0, n)` by UTF-16 units; `None` when the cut would split a pair.
fn first_units(text: &str, n: usize) -> Option<String> {
    let all: Vec<u16> = text.encode_utf16().collect();
    if all.len() <= n {
        return Some(text.to_owned());
    }
    let head = all.get(..n)?;
    if head.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) {
        return None;
    }
    Some(String::from_utf16_lossy(head))
}

/// decision-endpoint.cjs `decide`'s state: `JSON.stringify({goal, outputs: last three {role, content tail}})`.
pub fn state_text(goal: &str, outputs: &[(String, String)]) -> Option<String> {
    let goal = first_units(goal, 300)?;
    let from = outputs.len().saturating_sub(3);
    let mut rows = Vec::new();
    for (role, content) in outputs.get(from..)? {
        rows.push(js_json::JValue::obj([
            ("role", JValue::Str(role.clone())),
            ("content", JValue::Str(last_units(content, 150)?)),
        ]));
    }
    Some(chat_turn::js::stringify(&JValue::obj([
        ("goal", JValue::Str(goal)),
        ("outputs", JValue::Arr(rows)),
    ])))
}

/// What the supervisor says after a service answer: step-supervision.cjs's weak-escalate rule (#1456).
/// `(action, fell_back)`: `fell_back` is the log's `weak-escalate` when a read-only round's `escalate` was not
/// confident.
pub fn after_answer(
    action: &str,
    scores: &[(String, f64)],
    wrote: bool,
) -> (&'static str, Option<&'static str>) {
    match action {
        "escalate" if !wrote && !confident_escalation(scores) => {
            ("continue", Some("weak-escalate"))
        }
        "escalate" => ("escalate", None),
        "verify" => ("verify", None),
        _ => ("continue", None),
    }
}

/// A log entry's `cause` as step-supervision.cjs writes it: absent on an accepted answer, null on a weak
/// escalate, the text-free code on a fallback.
enum Cause<'a> {
    Absent,
    Null,
    Code(&'a str),
}

/// `round`, `action`, `fellBack` and `cause`, as step-supervision.cjs logs them (text-free).
fn log_entry(round: i32, action: &str, fell_back: Option<&str>, cause: Cause<'_>) -> JValue {
    let mut items = vec![
        ("round".to_string(), JValue::Num(f64::from(round))),
        ("action".to_string(), JValue::from(action)),
        (
            "fellBack".to_string(),
            fell_back.map_or(JValue::Null, JValue::from),
        ),
    ];
    match cause {
        Cause::Absent => {}
        Cause::Null => items.push(("cause".to_string(), JValue::Null)),
        Cause::Code(c) => items.push(("cause".to_string(), JValue::from(c))),
    }
    JValue::Obj(items)
}

/// What [`supervise`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The answer of the supervise op: `continue`, `verify` or `escalate`.
    Action(&'static str),
    /// Not answerable here exactly as core does: ask core's op.
    AskCore,
}

/// The cases step-supervision.cjs answers `continue` for before any decision call, nothing logged: an input the
/// op refuses (400, read as `continue`), `round >= 2`, an ambiguous tool failure.
fn answered_early(round: i32, outputs: &[(String, String)]) -> bool {
    !(0..=3).contains(&round) || outputs.len() > 8 || round >= 2 || has_error_output(outputs)
}

/// step-supervision.cjs `decide` + `superviseNextStep` for the round's last outputs (`role`, `content`
/// pairs already cut to 1500 units by the executor), `goal` the turn's message, `wrote` whether a write was
/// about to run. `gone` ends the call as the client leaving ends core's (`aborted`: `continue`).
pub async fn supervise(
    app: &Arc<App>,
    round: i32,
    outputs: &[(String, String)],
    goal: &str,
    wrote: bool,
    gone: impl std::future::Future<Output = ()>,
) -> Verdict {
    if answered_early(round, outputs) {
        return Verdict::Action("continue");
    }
    let Some((backend, timeout)) = crate::chat_prepare_native::read_decision(app).await else {
        return Verdict::AskCore;
    };
    let dir = app.config.data_dir.clone();
    let log = move |entry: JValue| {
        if let Some(dir) = dir.clone() {
            tokio::task::spawn_blocking(move || {
                crate::chat_framing_native::decision_log(&dir, "supervise", &entry);
            });
        }
    };
    judge(
        backend.as_ref(),
        &timeout,
        round,
        outputs,
        goal,
        wrote,
        gone,
        log,
    )
    .await
}

/// [`supervise`] over the decision settings it read (`backend`, the saved `timeoutMs`), logging through `log`.
#[allow(clippy::too_many_arguments)]
pub async fn judge(
    backend: Option<&Backend>,
    timeout: &JValue,
    round: i32,
    outputs: &[(String, String)],
    goal: &str,
    wrote: bool,
    gone: impl std::future::Future<Output = ()>,
    log: impl Fn(JValue),
) -> Verdict {
    if answered_early(round, outputs) {
        return Verdict::Action("continue");
    }
    let Some(ms) = deadline_ms(timeout) else {
        return Verdict::Action("continue");
    };
    // `provider.decide` throws "Decision service unavailable" when no backend is configured.
    let Some(backend) = backend else {
        log(log_entry(
            round,
            "continue",
            Some("error"),
            Cause::Code("exception"),
        ));
        return Verdict::Action("continue");
    };
    let Some(state) = state_text(goal, outputs) else {
        return Verdict::AskCore;
    };
    let (question, options) = decisions::supervision_words(backend.wording);
    let deadline = tokio::time::Instant::now() + Duration::from_millis(ms);
    let asked = tokio::select! {
        r = decisions::supervise_choice(backend, &state, question, &options, deadline) => Some(r),
        () = gone => None,
    };
    match asked {
        None => {
            log(log_entry(
                round,
                "continue",
                Some("no-decision"),
                Cause::Code("aborted"),
            ));
            Verdict::Action("continue")
        }
        Some(Supervised::Unmatched) => Verdict::AskCore,
        Some(Supervised::Cause(cause)) => {
            // A deadline is `no-decision`; any other failure is the catch's `error`.
            let fell = if cause == "deadline" {
                "no-decision"
            } else {
                "error"
            };
            log(log_entry(
                round,
                "continue",
                Some(fell),
                Cause::Code(&cause),
            ));
            Verdict::Action("continue")
        }
        Some(Supervised::Answer(action, scores)) => {
            let (acted, fell) = after_answer(&action, &scores, wrote);
            let c = if fell.is_some() {
                Cause::Null
            } else {
                Cause::Absent
            };
            log(log_entry(round, acted, fell, c));
            Verdict::Action(acted)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn scores(c: f64, v: f64, e: f64) -> Vec<(String, f64)> {
        vec![
            ("continue".into(), c),
            ("verify".into(), v),
            ("escalate".into(), e),
        ]
    }

    #[test]
    fn the_switch_is_strict() {
        assert_eq!(parse_switch(None), Ok(false));
        assert_eq!(parse_switch(Some("")), Ok(false));
        assert_eq!(parse_switch(Some("0")), Ok(false));
        assert_eq!(parse_switch(Some("1")), Ok(true));
        for bad in ["true", "on", "01", " 1", "1 ", "2", "native"] {
            assert!(parse_switch(Some(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_startup_note_names_what_a_node_off_turn_still_needs() {
        assert_eq!(startup_note(Some("rust"), Some("rust")), None);
        let n = startup_note(None, Some("rust")).unwrap();
        assert!(n.contains("NOEVIA_RUST_LOAD_REFUSAL=rust") && !n.contains("LATCH"));
        let n = startup_note(Some("rust"), None).unwrap();
        assert!(n.contains("NOEVIA_RUST_ADMISSION_LATCH=rust") && !n.contains("LOAD_REFUSAL"));
        assert!(startup_note(Some("1"), Some("1"))
            .unwrap()
            .contains(" and "));
    }

    #[test]
    fn a_confident_escalation_needs_the_bar_and_the_margin() {
        // 0.6 against 0.4 is the boundary the epsilon admits in core.
        assert!(confident_escalation(&scores(0.1, 0.3, 0.6)));
        assert!(!confident_escalation(&scores(0.1, 0.4, 0.5)));
        assert!(confident_escalation(&scores(0.0, 0.35, 0.65)));
        assert!(!confident_escalation(&scores(0.05, 0.45, 0.5)));
        // A missing choice or a non-finite score is not confident.
        assert!(!confident_escalation(&scores(0.1, 0.3, f64::NAN)));
        assert!(!confident_escalation(&[("escalate".into(), 0.9)]));
    }

    #[test]
    fn a_weak_escalate_of_a_read_only_round_only_continues() {
        assert_eq!(
            after_answer("escalate", &scores(0.1, 0.4, 0.5), false),
            ("continue", Some("weak-escalate"))
        );
        assert_eq!(
            after_answer("escalate", &scores(0.1, 0.4, 0.5), true),
            ("escalate", None)
        );
        assert_eq!(
            after_answer("escalate", &scores(0.0, 0.2, 0.8), false),
            ("escalate", None)
        );
        assert_eq!(
            after_answer("verify", &scores(0.2, 0.7, 0.1), false),
            ("verify", None)
        );
        assert_eq!(
            after_answer("continue", &scores(0.9, 0.05, 0.05), true),
            ("continue", None)
        );
    }

    #[test]
    fn the_deadline_is_an_integer_up_to_two_seconds() {
        assert_eq!(deadline_ms(&JValue::Num(1500.0)), Some(1500));
        assert_eq!(deadline_ms(&JValue::Num(1.0)), Some(1));
        assert_eq!(deadline_ms(&JValue::Num(2000.0)), Some(2000));
        for bad in [0.0, 2001.0, 1.5, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(deadline_ms(&JValue::Num(bad)), None, "{bad}");
        }
        assert_eq!(deadline_ms(&JValue::from("1500")), None);
        assert_eq!(deadline_ms(&JValue::Null), None);
    }

    #[test]
    fn an_error_text_from_a_tool_is_never_read_as_a_success() {
        let t = |c: &str| vec![("tool".to_string(), c.to_string())];
        assert!(has_error_output(&t("ERROR: nope")));
        assert!(has_error_output(&t("error: nope")));
        assert!(has_error_output(&t("Error")));
        assert!(!has_error_output(&t("an ERROR later")));
        assert!(!has_error_output(&t("err")));
        // Only a tool's output counts.
        assert!(!has_error_output(&[(
            "assistant".to_string(),
            "ERROR".to_string()
        )]));
    }

    #[test]
    fn the_state_is_core_s_json_with_the_cuts() {
        let long = "x".repeat(400);
        let outs: Vec<(String, String)> = (0..5)
            .map(|i| ("tool".to_string(), format!("{i}{}", "y".repeat(200))))
            .collect();
        let s = state_text(&long, &outs).unwrap();
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["goal"].as_str().unwrap().len(), 300);
        let rows = v["outputs"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["content"].as_str().unwrap().len(), 150);
        assert!(rows[0]["content"]
            .as_str()
            .unwrap()
            .chars()
            .all(|c| c == 'y'));
        // Key order is the wire: goal, then outputs (role before content).
        assert!(s.starts_with("{\"goal\":\"x"));
        assert!(s.contains("{\"role\":\"tool\",\"content\":\"y"));
    }

    #[test]
    fn a_cut_inside_a_surrogate_pair_is_left_to_core() {
        // 299 units then a pair: the goal's cut at 300 would split it.
        let goal = format!("{}😀", "a".repeat(299));
        assert_eq!(state_text(&goal, &[]), None);
        // A pair wholly inside the cut is kept.
        let goal = format!("{}😀", "a".repeat(298));
        assert!(state_text(&goal, &[]).is_some());
        // The tail cut at 150 splitting a pair.
        let content = format!("😀{}", "b".repeat(149));
        assert_eq!(state_text("g", &[("tool".into(), content)]), None);
    }
}
