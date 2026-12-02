//! #3534: the thinking cap fires before the engine's own output budget is spent. The reasoning sizes
//! are those of a recorded reply (one effort-High essay prompt: 8,177 reasoning frames, 23,553 characters,
//! which the engine counted as its whole 8,192-token output budget, about 2.9 characters a token).
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use chat_turn::cap::{Cap, Cut, Step};
use context_fit::thinking;

const ENGINE_BUDGET_TOKENS: u64 = 8192;
const RECORDED_TOKENS: u64 = 8192;

fn lens() -> Vec<usize> {
    include_str!("fixtures/thinking-cap-3534-essay-lens.txt")
        .trim()
        .split(',')
        .map(|n| n.parse().unwrap())
        .collect()
}

fn frame(delta: &str) -> Vec<u8> {
    format!("data: {{\"choices\":[{{\"delta\":{delta}}}]}}\n\n").into_bytes()
}

/// Feeds the recorded reasoning frames; the characters passed on before a cut (None: no cut).
fn replay(cap_tokens: u64) -> (Option<Cut>, usize) {
    let mut cap = Cap::new(cap_tokens);
    let mut passed = 0;
    for n in lens() {
        let text = "x".repeat(n);
        match cap.step(Some(&frame(&format!(
            "{{\"reasoning_content\":\"{text}\"}}"
        )))) {
            Step::Pass(_) => passed += n,
            Step::Cut { cut, .. } => return (Some(cut), passed),
            Step::End => unreachable!(),
        }
    }
    match cap.step(None) {
        Step::Cut { cut, .. } => (Some(cut), passed),
        _ => (None, passed),
    }
}

fn real_tokens(chars: usize) -> f64 {
    chars as f64 * RECORDED_TOKENS as f64 / lens().iter().sum::<usize>() as f64
}

#[test]
fn the_recorded_essay_is_cut_by_the_cap_before_the_engine_budget_is_spent() {
    // The old policy: High = min(8192, 8192 - 1024) = 7168 tokens, estimated at four characters each.
    let (cut, passed) = replay(7168);
    assert_eq!(
        cut,
        Some(Cut::Cap),
        "the cap must cut the reasoning, not the engine"
    );
    assert!(passed <= 20_000, "cut after {passed} characters");
    assert!(real_tokens(passed) < (ENGINE_BUDGET_TOKENS - 1024) as f64);
}

#[test]
fn effort_high_now_thinks_at_most_4096_tokens_and_leaves_the_answer_room() {
    let cap = thinking::thinking_cap("high", 8192);
    assert_eq!(cap, 4096);
    let (cut, passed) = replay(cap);
    assert_eq!(cut, Some(Cut::Cap));
    // 4,096 tokens at 2.5 characters.
    assert!(passed <= 10_240, "cut after {passed} characters");
    assert!(
        real_tokens(passed) <= 3_600.0,
        "{} real tokens",
        real_tokens(passed)
    );
    assert!(real_tokens(passed) + 1024.0 < ENGINE_BUDGET_TOKENS as f64);
}

#[test]
fn the_answer_reserve_holds_at_every_effort_and_output_budget() {
    for effort in ["low", "default", "high", "unknown-level"] {
        for context in [
            0u64, 1024, 4096, 8192, 12_000, 32_768, 50_176, 131_072, 2_000_000,
        ] {
            let budget = thinking::output_budget(context);
            let cap = thinking::thinking_cap(effort, budget);
            assert!(
                cap + thinking::MIN_ANSWER_TOKENS <= budget.max(thinking::MIN_ANSWER_TOKENS),
                "{effort}/{context}: cap {cap} of budget {budget}"
            );
            assert!(
                cap <= if effort == "high" { 4096 } else { 2048 },
                "{effort}/{context}"
            );
        }
    }
    assert_eq!(thinking::thinking_cap("low", 8192), 512);
    assert_eq!(thinking::thinking_cap("default", 8192), 2048);
}

#[test]
fn a_live_token_count_in_the_stream_beats_the_character_estimate() {
    // Few characters but the engine says 5,000 tokens are written: cut.
    let mut cap = Cap::new(4096);
    assert!(matches!(
        cap.step(Some(&frame(r#"{"reasoning_content":"a"}"#))),
        Step::Pass(_)
    ));
    let usage = b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"b\"}}],\"usage\":{\"completion_tokens\":5000}}\n\n";
    assert!(matches!(
        cap.step(Some(usage)),
        Step::Cut { cut: Cut::Cap, .. }
    ));
    // Many characters but the engine says 100 tokens: pass.
    let mut cap = Cap::new(4096);
    let timings = format!(
        "data: {{\"choices\":[{{\"delta\":{{\"reasoning_content\":\"{}\"}}}}],\"timings\":{{\"predicted_n\":100}}}}\n\n",
        "x".repeat(30_000)
    );
    assert!(matches!(cap.step(Some(timings.as_bytes())), Step::Pass(_)));
}

fn usage_frame(chars: usize, usage: &str) -> Vec<u8> {
    format!(
        "data: {{\"choices\":[{{\"delta\":{{\"reasoning_content\":\"{}\"}}}}],{usage}}}\n\n",
        "x".repeat(chars)
    )
    .into_bytes()
}

#[test]
fn a_stale_zero_live_count_on_every_chunk_leaves_the_character_estimate_on() {
    // Some OpenAI-compatible providers send `usage.completion_tokens: 0` on every chunk. 12,000 chars is over
    // floor(4096 * 2.5) = 10,240, so the cap cuts although every frame says 0 tokens (as core does).
    let mut cap = Cap::new(4096);
    let zero = r#""usage":{"completion_tokens":0}"#;
    assert!(matches!(
        cap.step(Some(&usage_frame(6000, zero))),
        Step::Pass(_)
    ));
    assert!(matches!(
        cap.step(Some(&usage_frame(6000, zero))),
        Step::Cut { cut: Cut::Cap, .. }
    ));
    // Under the estimate it passes.
    let mut cap = Cap::new(4096);
    assert!(matches!(
        cap.step(Some(&usage_frame(100, zero))),
        Step::Pass(_)
    ));
}

#[test]
fn only_json_numbers_that_are_whole_and_not_negative_count_as_a_live_count() {
    // Node: Number.isSafeInteger(n) && n >= 0. Strings, booleans, fractions and negatives are ignored, so the
    // character estimate decides (few chars: pass; and none of them can force a cut at 1 char).
    for bad in [
        r#""""#,
        r#""5000""#,
        "false",
        "true",
        "5000.5",
        "-1",
        "null",
        "{}",
        "[5000]",
    ] {
        let mut cap = Cap::new(4096);
        let usage = format!(r#""usage":{{"completion_tokens":{bad}}}"#);
        assert!(
            matches!(cap.step(Some(&usage_frame(1, &usage))), Step::Pass(_)),
            "{bad} must be ignored"
        );
        // And an ignored value does not hide the estimate: a long reasoning still cuts.
        assert!(
            matches!(
                cap.step(Some(&usage_frame(11_000, &usage))),
                Step::Cut { cut: Cut::Cap, .. }
            ),
            "{bad}"
        );
    }
    // An invalid completion_tokens falls through to timings.predicted_n, as in Node.
    let mut cap = Cap::new(4096);
    let both = r#""usage":{"completion_tokens":""},"timings":{"predicted_n":5000}"#;
    assert!(matches!(
        cap.step(Some(&usage_frame(1, both))),
        Step::Cut { cut: Cut::Cap, .. }
    ));
}
