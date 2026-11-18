//! The release qualification is required, not an optional debug-test substitute.
#![allow(clippy::panic)]

const WORKFLOW: &str = include_str!("../../../.github/workflows/ci.yml");
const STEP_NAME: &str = "      - name: Optimized code-actions performance qualification (#1328)";
const STEP_RUN: &str = "        run: cargo test --locked --release -p code-actions --test deep_find --test properties -- --test-threads=1";
/// The only job-level condition allowed: it waits for jobs.changes (runner routing) yet runs whatever
/// that job's result, so only a cancelled workflow run, which skips every job, can stop the job.
const ROUTING_ONLY_IF: &str = "if: ${{ !cancelled() }}";

/// The `rust:` job, up to the next top-level job key.
fn rust_job(workflow: &str) -> Result<&str, String> {
    let (_, rest) = workflow
        .split_once("\n  rust:\n")
        .ok_or("required Rust workspace job missing")?;
    let end = rest
        .match_indices('\n')
        .map(|(at, _)| at + 1)
        .find(|&at| {
            let line = rest.get(at..).unwrap_or("");
            line.starts_with("  ") && !line.starts_with("   ") && !line.starts_with("  #")
        })
        .unwrap_or(rest.len());
    Ok(rest.get(..end).unwrap_or(rest))
}

fn check(workflow: &str) -> Result<(), String> {
    let rust = rust_job(workflow)?;
    let (prefix, steps) = rust
        .split_once("    steps:\n")
        .ok_or("Rust job has no steps")?;
    for line in prefix.lines().map(str::trim_start) {
        let skippable = line.starts_with("if:") && line != ROUTING_ONLY_IF;
        if skippable || line.starts_with("continue-on-error:") {
            return Err(format!(
                "Rust job cannot condition away qualification: {line}"
            ));
        }
    }
    let debug_position = steps
        .find("run: cargo test --locked --workspace")
        .ok_or("debug semantic suite missing")?;
    let lines: Vec<&str> = steps.lines().collect();
    let start = lines
        .iter()
        .position(|line| *line == STEP_NAME)
        .ok_or("mandatory optimized phase missing")?;
    // The step is exactly its name and run lines: no if:, continue-on-error or other key can follow.
    let body: Vec<&str> = lines
        .iter()
        .skip(start + 1)
        .take_while(|line| line.starts_with("        ") || line.trim().is_empty())
        .filter(|line| !line.trim().is_empty())
        .copied()
        .collect();
    if body != [STEP_RUN] {
        return Err(format!("optimized phase must be unconditional: {body:?}"));
    }
    let release_position = steps.find(STEP_NAME).unwrap_or(0);
    if release_position < debug_position {
        return Err("qualification must follow semantic suite".into());
    }
    Ok(())
}

#[test]
fn optimized_performance_phase_is_unconditional_and_covers_both_targets() {
    if let Err(problem) = check(WORKFLOW) {
        panic!("{problem}");
    }
}

fn rejected(workflow: &str, case: &str) -> String {
    match check(workflow) {
        Ok(()) => panic!("guard accepted a workflow that can skip qualification: {case}"),
        Err(problem) => problem,
    }
}

#[test]
fn guard_rejects_conditions_that_can_skip_qualification() {
    let routing = format!("    {ROUTING_ONLY_IF}\n");
    assert!(WORKFLOW.contains(&routing), "fixture drifted");
    let skipping_job_conditions = [
        "    if: ${{ !cancelled() && needs.changes.outputs.full != 'false' }}\n",
        "    if: ${{ always() && github.event_name == 'push' }}\n",
        "    if: false\n",
        "    if: ${{ !cancelled() }}\n    continue-on-error: true\n",
    ];
    for condition in skipping_job_conditions {
        let workflow = WORKFLOW.replacen(&routing, condition, 1);
        let problem = rejected(&workflow, condition);
        assert!(problem.contains("cannot condition away"), "{problem}");
    }
    let step = format!("{STEP_NAME}\n{STEP_RUN}\n");
    for extra in [
        "        if: github.event_name == 'push'\n",
        "        continue-on-error: true\n",
    ] {
        let workflow = WORKFLOW.replacen(&step, &format!("{step}{extra}"), 1);
        let problem = rejected(&workflow, extra);
        assert!(problem.contains("must be unconditional"), "{problem}");
        let workflow = WORKFLOW.replacen(&step, &format!("{STEP_NAME}\n{extra}{STEP_RUN}\n"), 1);
        rejected(&workflow, extra);
    }
    let missing = WORKFLOW.replacen(&step, "", 1);
    rejected(&missing, "missing phase");
}
