//! Owner local-context compaction rule tests (2026-12-13):
//! - T = min(300_000, hard_ctx - R) with R = max(32_768, 12% of hard_ctx) (proportional clamp < 80K)
//! - Router `/models` args and `ctx_size` extraction with safe fallback (no model names)
//! - Pre-compaction save hook guaranteed to run strictly BEFORE compaction
//! - Deterministic C6 prefix order keeping system prompt, active goal, open decisions, tool state,
//!   and last N turns word for word
//! - Compacting long sessions to ~0.5 * T with resilient extractive fallback (never hard-erroring)
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::sync::{Arc, Mutex};

use context_fit::{
    apply_summary, build_compacted_prefix, compact_overflow, compact_overflow_with_ceiling,
    extract_hard_ctx_from_model_entry, fingerprint, parse_ctx_size_from_args,
    remap_saved_to_raw_history, resolve_hard_ctx, CompactionPolicy, PreservedState, Refused, Saved,
    COMPACTION_THRESHOLD_CAP, FALLBACK_HARD_CTX, HEADER_ACTIVE_GOAL, HEADER_OPEN_DECISIONS,
    HEADER_SUMMARY, HEADER_TOOL_STATE, OVERFLOW_RESERVE_FLOOR,
};
use js_json::{wtf16, JValue};

fn msg(role: &str, content: &str) -> JValue {
    JValue::obj([
        ("role", JValue::Str(role.into())),
        ("content", JValue::Str(content.into())),
    ])
}

fn tool_call(id: &str, name: &str, args: &str) -> JValue {
    JValue::obj([
        ("role", JValue::Str("assistant".into())),
        ("content", JValue::Null),
        (
            "tool_calls",
            JValue::Arr(vec![JValue::obj([
                ("id", JValue::Str(id.into())),
                ("type", JValue::Str("function".into())),
                (
                    "function",
                    JValue::obj([
                        ("name", JValue::Str(name.into())),
                        ("arguments", JValue::Str(args.into())),
                    ]),
                ),
            ])]),
        ),
    ])
}

fn tool_result(id: &str, content: &str) -> JValue {
    JValue::obj([
        ("role", JValue::Str("tool".into())),
        ("tool_call_id", JValue::Str(id.into())),
        ("content", JValue::Str(content.into())),
    ])
}

#[test]
fn threshold_computed_for_32k_128k_262k_1m_and_fallback() {
    // 32K preset: R clamped proportionally so T stays positive and usable.
    let p32 = CompactionPolicy::for_hard_ctx(32_768);
    assert_eq!(p32.hard_ctx, 32_768);
    assert_eq!(p32.reserve, 13_108);
    assert_eq!(p32.threshold, 19_660);
    assert_eq!(p32.target, 9_830);
    assert!(p32.threshold > 0 && p32.reserve > 0);
    assert_eq!(p32.threshold + p32.reserve, 32_768);
    assert!(p32.hard_ceiling > p32.threshold && p32.hard_ceiling < p32.hard_ctx);

    // 128K preset (binary 131_072 and decimal 128_000): R = 32_768, T = hard_ctx - 32_768.
    let p128_bin = CompactionPolicy::for_hard_ctx(131_072);
    assert_eq!(p128_bin.reserve, OVERFLOW_RESERVE_FLOOR);
    assert_eq!(p128_bin.threshold, 131_072 - 32_768);
    assert_eq!(p128_bin.target, p128_bin.threshold / 2);

    let p128_dec = CompactionPolicy::for_hard_ctx(128_000);
    assert_eq!(p128_dec.reserve, OVERFLOW_RESERVE_FLOOR);
    assert_eq!(p128_dec.threshold, 128_000 - 32_768);

    // 262K preset (262_144): 12% = 31_458 < 32_768 => R = 32_768, T = 229_376 (~230K).
    let p262 = CompactionPolicy::for_hard_ctx(262_144);
    assert_eq!(p262.reserve, 32_768);
    assert_eq!(p262.threshold, 229_376);
    assert_eq!(p262.target, 114_688);
    assert!(p262.in_reserve_zone(235_000));
    assert!(!p262.reserve_exhausted(235_000));
    assert!(p262.reserve_exhausted(260_000));

    // ~341K inflection: T reaches 300_000 cap.
    let p341 = CompactionPolicy::for_hard_ctx(341_000);
    assert_eq!(p341.reserve, 40_920);
    assert_eq!(p341.threshold, COMPACTION_THRESHOLD_CAP);

    // 1M presets (binary 1_048_576 and decimal 1_000_000): 12% reserve, T capped at 300_000.
    let p1m_bin = CompactionPolicy::for_hard_ctx(1_048_576);
    assert_eq!(p1m_bin.reserve, 125_830);
    assert_eq!(p1m_bin.threshold, COMPACTION_THRESHOLD_CAP);
    assert_eq!(p1m_bin.target, 150_000);

    let p1m_dec = CompactionPolicy::for_hard_ctx(1_000_000);
    assert_eq!(p1m_dec.reserve, 120_000);
    assert_eq!(p1m_dec.threshold, COMPACTION_THRESHOLD_CAP);
    assert_eq!(p1m_dec.target, 150_000);

    // Unknown / invalid reported ctx falls back safely to 8192.
    assert_eq!(resolve_hard_ctx(None), FALLBACK_HARD_CTX);
    assert_eq!(resolve_hard_ctx(Some(0)), FALLBACK_HARD_CTX);
    assert_eq!(resolve_hard_ctx(Some(1024)), FALLBACK_HARD_CTX);
    assert_eq!(resolve_hard_ctx(Some(262_144)), 262_144);
}

#[test]
fn extracts_hard_ctx_from_router_models_args_and_ctx_size() {
    assert_eq!(
        parse_ctx_size_from_args(&["--ctx-size".into(), "262144".into()]),
        Some(262_144)
    );
    assert_eq!(
        parse_ctx_size_from_args(&["-c".into(), "131072".into()]),
        Some(131_072)
    );
    assert_eq!(
        parse_ctx_size_from_args(&["--ctx-size=1048576".into()]),
        Some(1_048_576)
    );
    // Last flag wins, matching engine CLI parsing.
    assert_eq!(
        parse_ctx_size_from_args(&[
            "--ctx-size".into(),
            "32768".into(),
            "-c".into(),
            "262144".into(),
        ]),
        Some(262_144)
    );
    // Explicit 0 resolves to meta.n_ctx_train.
    let zero_entry = JValue::obj([
        (
            "status",
            JValue::obj([(
                "args",
                JValue::Arr(vec![
                    JValue::Str("--ctx-size".into()),
                    JValue::Str("0".into()),
                ]),
            )]),
        ),
        (
            "meta",
            JValue::obj([("n_ctx_train", JValue::Num(131_072.0))]),
        ),
    ]);
    assert_eq!(
        extract_hard_ctx_from_model_entry(&zero_entry),
        Some(131_072)
    );

    // recipe_options.ctx_size wins when present.
    let live_entry = JValue::obj([
        (
            "recipe_options",
            JValue::obj([("ctx_size", JValue::Num(262_144.0))]),
        ),
        (
            "status",
            JValue::obj([(
                "args",
                JValue::Arr(vec![
                    JValue::Str("--ctx-size".into()),
                    JValue::Str("32768".into()),
                ]),
            )]),
        ),
    ]);
    assert_eq!(
        extract_hard_ctx_from_model_entry(&live_entry),
        Some(262_144)
    );

    // Unknown entry returns None (caller applies safe fallback).
    assert_eq!(
        extract_hard_ctx_from_model_entry(&JValue::Obj(Vec::new())),
        None
    );
}

#[tokio::test]
async fn save_hook_is_called_strictly_before_compaction() {
    let order: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
    let saved_cp = Arc::new(Mutex::new(None));

    let mut messages = vec![msg(
        "system",
        "System policy.\nProject goal: Deliver synthetic audit report.",
    )];
    for i in 0..24 {
        messages.push(msg(
            "user",
            &format!(
                "Turn {i}: Open decision: keep gate #{i} strict. {}",
                "a".repeat(2400)
            ),
        ));
        messages.push(msg(
            "assistant",
            &format!("Completed turn {i}. {}", "b".repeat(2400)),
        ));
    }
    messages.push(msg("user", "Final active turn."));

    let order_hook = Arc::clone(&order);
    let cp_slot = Arc::clone(&saved_cp);
    let order_sum = Arc::clone(&order);
    let order_status = Arc::clone(&order);

    let out = compact_overflow(
        &messages,
        &JValue::Arr(Vec::new()),
        32_768,
        "post_step_overflow",
        None,
        1_700_000_000_000,
        move |cp| {
            let order_hook = Arc::clone(&order_hook);
            let cp_slot = Arc::clone(&cp_slot);
            async move {
                order_hook.lock().unwrap().push("save_checkpoint");
                *cp_slot.lock().unwrap() = Some(cp);
                Ok(())
            }
        },
        move |_prev, batch, _max| {
            let order_sum = Arc::clone(&order_sum);
            async move {
                order_sum.lock().unwrap().push("summarize");
                Ok(JValue::Str(format!("Summary of {} messages.", batch.len())))
            }
        },
        &mut |_text, _id| {
            order_status.lock().unwrap().push("status");
        },
    )
    .await
    .unwrap();

    let events = order.lock().unwrap().clone();
    assert_eq!(events.first().copied(), Some("save_checkpoint"));
    assert!(events.contains(&"summarize"));
    let save_idx = events.iter().position(|e| *e == "save_checkpoint").unwrap();
    let sum_idx = events.iter().position(|e| *e == "summarize").unwrap();
    assert!(
        save_idx < sum_idx,
        "save hook must run strictly before compaction summarize: {events:?}"
    );

    let cp = saved_cp.lock().unwrap().clone().unwrap();
    assert_eq!(cp.reason, "post_step_overflow");
    assert_eq!(cp.hard_ctx, 32_768);
    assert_eq!(cp.threshold, 19_660);
    assert_eq!(cp.target, 9_830);
    assert_eq!(
        cp.preserved.active_goal.as_deref(),
        Some("Deliver synthetic audit report.")
    );
    assert!(out.compacted);
    assert!(
        out.meter.used <= CompactionPolicy::for_hard_ctx(32_768).target,
        "compacted meter {} should be <= target {}",
        out.meter.used,
        CompactionPolicy::for_hard_ctx(32_768).target
    );
}

#[tokio::test]
async fn prefix_order_is_deterministic_and_preserves_required_sections_verbatim() {
    let sys_text = "System prompt verbatim: follow strict synthetic fixture rules.";
    let goal_text = "Ship deterministic compaction without data loss.";
    let decision_1 = "Keep failover strict on empty summary.";
    let decision_2 = "Preserve exact tool call arguments.";
    let tool_entry = "read_item({\"id\":\"item-7\"}) => status=ok count=42";

    let mut messages = vec![msg("system", sys_text)];
    for i in 0..16 {
        messages.push(msg(
            "user",
            &format!("Older task {i}: {}", "x".repeat(2500)),
        ));
        messages.push(msg(
            "assistant",
            &format!("Older reply {i}: {}", "y".repeat(2500)),
        ));
    }
    messages.push(msg("user", "Check item-7 now."));
    messages.push(tool_call("c-7", "read_item", r#"{"id":"item-7"}"#));
    messages.push(tool_result("c-7", "status=ok count=42"));
    messages.push(msg("assistant", "Item-7 verified with count=42."));

    let explicit = PreservedState {
        active_goal: Some(goal_text.to_owned()),
        open_decisions: vec![decision_1.to_owned(), decision_2.to_owned()],
        tool_state: vec![tool_entry.to_owned()],
    };

    let run_once = || async {
        compact_overflow(
            &messages,
            &JValue::Arr(Vec::new()),
            32_768,
            "post_step_overflow",
            Some(&explicit),
            1_700_000_000_000,
            |_| async { Ok(()) },
            |_prev, batch, _| async move {
                Ok(JValue::Str(format!(
                    "Deterministic summary of {} msgs.",
                    batch.len()
                )))
            },
            &mut |_, _| {},
        )
        .await
        .unwrap()
    };

    let first = run_once().await;
    let second = run_once().await;

    // Byte-for-byte deterministic prefix for C6 prompt-cache stability.
    assert_eq!(
        wtf16::stringify(&JValue::Arr(first.messages.clone())),
        wtf16::stringify(&JValue::Arr(second.messages.clone()))
    );

    // Exact order: system prompt -> preserved state block -> last N turns verbatim.
    assert_eq!(first.messages[0].get("role").as_str(), Some("system"));
    assert_eq!(first.messages[0].get("content").as_str(), Some(sys_text));

    assert_eq!(first.messages[1].get("role").as_str(), Some("assistant"));
    let block = first.messages[1].get("content").as_str().unwrap();
    let idx_goal = block.find(HEADER_ACTIVE_GOAL).unwrap();
    let idx_dec = block.find(HEADER_OPEN_DECISIONS).unwrap();
    let idx_tool = block.find(HEADER_TOOL_STATE).unwrap();
    let idx_sum = block.find(HEADER_SUMMARY).unwrap();
    assert!(
        idx_goal < idx_dec && idx_dec < idx_tool && idx_tool < idx_sum,
        "section order violated:\n{block}"
    );
    assert!(block.contains(goal_text));
    assert!(block.contains(decision_1));
    assert!(block.contains(decision_2));
    assert!(block.contains(tool_entry));

    // Last turn kept word for word after the preserved block.
    let tail = &first.messages[2..];
    assert!(tail
        .iter()
        .any(|m| m.get("content").as_str() == Some("Check item-7 now.")));
    assert!(tail
        .iter()
        .any(|m| m.get("content").as_str() == Some("Item-7 verified with count=42.")));

    // Direct helper determinism check.
    let rebuilt = build_compacted_prefix(
        &[msg("system", sys_text)],
        &explicit,
        Some("Concise summary."),
        &[msg("user", "Next step")],
    );
    assert_eq!(rebuilt.len(), 3);
    assert_eq!(rebuilt[0].get("content").as_str(), Some(sys_text));
    assert_eq!(rebuilt[2].get("content").as_str(), Some("Next step"));
}

#[tokio::test]
async fn overflow_compaction_falls_back_to_extractive_summary_without_error() {
    let mut messages = vec![msg("system", "Synthetic system prompt.")];
    for i in 0..30 {
        messages.push(msg("user", &format!("Step {i}: {}", "q".repeat(3000))));
        messages.push(msg(
            "assistant",
            &format!("Answer {i}: {}", "r".repeat(3000)),
        ));
    }
    messages.push(msg("user", "Current task turn."));

    let policy = CompactionPolicy::for_hard_ctx(131_072);
    let out = compact_overflow(
        &messages,
        &JValue::Arr(Vec::new()),
        131_072,
        "reserve_exhausted",
        None,
        1_700_000_000_000,
        |_| async { Ok(()) },
        |_prev, _batch, _| async { Err(Refused("upstream busy".into())) },
        &mut |_, _| {},
    )
    .await
    .unwrap();

    assert!(out.compacted);
    assert!(out.used_extractive_fallback);
    assert!(
        out.meter.used <= policy.target,
        "used {} should be <= 0.5*T ({})",
        out.meter.used,
        policy.target
    );
}

#[tokio::test]
async fn shrink_tail_preserves_newest_tool_result() {
    let mut messages = vec![
        msg("system", "Synthetic system prompt."),
        msg("user", "Inspect the older outputs and edit the active file."),
    ];
    for i in 0..6 {
        let id = format!("old-{i}");
        messages.push(tool_call(&id, "grep_logs", r#"{"pattern":"warn"}"#));
        messages.push(tool_result(
            &id,
            &format!("OLD_{i}:{}", "o".repeat(20_000)),
        ));
    }
    let newest_payload = format!("ACTIVE_FILE_HEAD:{}ACTIVE_FILE_TAIL", "n".repeat(30_000));
    messages.push(tool_call("new-6", "read_file", r#"{"path":"active.rs"}"#));
    messages.push(tool_result("new-6", &newest_payload));

    let out = compact_overflow_with_ceiling(
        &messages,
        &JValue::Arr(Vec::new()),
        131_072,
        "reserve_exhausted_upstream",
        None,
        1_700_000_000_000,
        Some(30_000),
        |_| async { Ok(()) },
        |_prev, _batch, _| async { Ok(JValue::Str("Summary.".into())) },
        &mut |_, _| {},
    )
    .await
    .unwrap();

    assert!(out.compacted);
    assert!(out.meter.used <= 30_000);

    let newest = out
        .messages
        .iter()
        .find(|m| {
            m.get("role").as_str() == Some("tool")
                && m.get("tool_call_id").as_str() == Some("new-6")
        })
        .unwrap();
    assert_eq!(
        newest.get("content").as_str(),
        Some(newest_payload.as_str()),
        "newest 30 KB tool result must remain verbatim while older tool results shrink first"
    );

    let oldest = out
        .messages
        .iter()
        .find(|m| {
            m.get("role").as_str() == Some("tool")
                && m.get("tool_call_id").as_str() == Some("old-0")
        })
        .unwrap();
    assert!(
        oldest.get("content").as_str().unwrap().len() < 20_000,
        "oldest tool result must be shrunk before newer ones"
    );
}

#[test]
fn remap_saved_to_raw_history_maps_multi_compaction_and_rejects_in_flight_tools() {
    let sys = msg("system", "Synthetic system prompt.");
    let mut raw_original = Vec::new();
    for i in 0..8 {
        raw_original.push(msg("user", &format!("u{i}")));
        raw_original.push(msg("assistant", &format!("a{i}")));
    }

    // Prior summary covered first 6 non-system messages.
    let prior_saved = Saved {
        summary: Some("prior".into()),
        covered: 6,
        prefix: Some(fingerprint(&JValue::Arr(raw_original[..6].to_vec()))),
        compacted_at: Some(100),
    };
    let (applied, applied_cov) = apply_summary(&raw_original, &prior_saved);
    assert_eq!(applied_cov, 6);

    // 1. Clean multi-compaction cut covering 4 more raw messages (total 10).
    let mut in_flight = vec![sys.clone()];
    in_flight.extend(applied.clone());
    let compacted_clean = Saved {
        summary: Some("updated".into()),
        covered: 5, // 1 synthetic summary + 4 raw messages
        prefix: Some("in-flight-hash".into()),
        compacted_at: Some(200),
    };
    let remapped =
        remap_saved_to_raw_history(&in_flight, &compacted_clean, &raw_original, 6).unwrap();
    assert_eq!(remapped.covered, 10);
    let (_, replayed) = apply_summary(&raw_original, &remapped);
    assert_eq!(replayed, 10);

    // 2. Cut covering zero new raw messages returns None (preserve valid prior snapshot).
    let compacted_noop = Saved {
        summary: Some("updated".into()),
        covered: 1,
        prefix: Some("in-flight-hash".into()),
        compacted_at: Some(200),
    };
    assert!(remap_saved_to_raw_history(&in_flight, &compacted_noop, &raw_original, 6).is_none());

    // 3. Cut crossing into unfolded in-flight tool messages returns None (never corrupt snapshot).
    let mut in_flight_tools = vec![sys];
    in_flight_tools.push(tool_call("c1", "read_file", "{}"));
    in_flight_tools.push(tool_result("c1", "payload"));
    let compacted_tools = Saved {
        summary: Some("updated".into()),
        covered: 2,
        prefix: Some("tool-hash".into()),
        compacted_at: Some(200),
    };
    assert!(
        remap_saved_to_raw_history(&in_flight_tools, &compacted_tools, &raw_original, 0).is_none()
    );
}
