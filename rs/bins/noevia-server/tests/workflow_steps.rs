//! What a workflow's step can do is an exact list: ask the local model, fetch from or send to a public address, check the
//! system, put a note in the feed. Another ability, one swapped for another, or a new part of the server that a step
//! reaches fails here, so that the rule at `server_workflows::runner::Ports` is looked at before the list is changed.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const FLOWS: &str = "bins/noevia-server/src/flows.rs";
const DRAFT: &str = "bins/noevia-server/src/flows/draft.rs";
const RUNNER: &str = "crates/server-workflows/src/runner.rs";
const DEFINITION: &str = "crates/server-workflows/src/definition.rs";

fn root() -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    here.canonicalize().unwrap()
}

/// The code without white space, whole-line comments and the tests at its end.
fn code(at: &str) -> String {
    let text = std::fs::read_to_string(root().join(at)).unwrap();
    let all: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .flat_map(str::split_whitespace)
        .collect();
    match all.find("#[cfg(test)]mod") {
        Some(end) => all[..end].to_owned(),
        None => all,
    }
}

fn between<'a>(code: &'a str, from: &str, to: &str) -> &'a str {
    let start = code.find(from).unwrap_or_else(|| panic!("{from} is gone")) + from.len();
    let rest = &code[start..];
    &rest[..rest.find(to).unwrap_or_else(|| panic!("{to} is gone"))]
}

/// `<before><name>` for every name that follows `before`. Anything but a name there is kept as it is, and fits no list.
fn after(code: &str, before: &str) -> BTreeSet<String> {
    code.match_indices(before)
        .map(|(i, _)| {
            let rest = &code[i + before.len()..];
            let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let end = rest.find(|c: char| !word(c)).unwrap_or(rest.len());
            format!("{before}{}", if end == 0 { &rest[..1] } else { &rest[..end] })
        })
        .collect()
}

fn set<const N: usize>(names: [&str; N]) -> BTreeSet<String> {
    names.map(str::to_owned).into()
}

#[test]
fn a_run_has_these_abilities_and_no_other() {
    // Whole, so that one can't change what it takes or gives either.
    let abilities = between(&code(RUNNER), "pubtraitPorts:Send+Sync{", "}").to_owned();
    let abilities: Vec<&str> = abilities.split_inclusive(';').collect();
    assert_eq!(
        abilities,
        [
            "fnmodel<'a>(&'aself,system:&'astr,prompt:&'astr,max_tokens:u32,)->BoxFut<'a,Result<String,StepError>>;",
            "fnhttp<'a>(&'aself,method:Method,url:&'astr,body:&'astr,)->BoxFut<'a,Result<String,StepError>>;",
            "fnsystem_check(&self)->BoxFut<'_,Result<String,StepError>>;",
            "fnnotify<'a>(&'aself,title:&'astr,body:&'astr)->BoxFut<'a,Result<(),StepError>>;",
        ]
    );
}

#[test]
fn a_definition_can_ask_for_these_steps_and_no_other() {
    let text = std::fs::read_to_string(root().join(DEFINITION)).unwrap();
    let steps = &text[text.find("pub enum Action {").unwrap()..];
    let steps = &steps[..steps.find("\n}").unwrap()];
    // The names one level in, whatever each holds.
    let names: BTreeSet<String> = steps
        .lines()
        .skip(1)
        .filter_map(|l| l.strip_prefix("    "))
        .filter(|l| l.starts_with(|c: char| c.is_ascii_uppercase()))
        .map(|l| l.trim_end_matches([' ', '{', ',']).to_owned())
        .collect();
    let known = ["Condition", "Http", "Model", "Notify", "SystemCheck", "Transform"];
    assert_eq!(names, set(known));
}

/// The abilities themselves are only as narrow as what stands behind them.
#[test]
fn behind_the_abilities_only_these_parts_of_the_server_are_reached() {
    let flows = code(FLOWS);
    let ports = between(&flows, "structServerPorts<", "fnstatus_report(");
    let mut reached = BTreeSet::new();
    for before in ["self.svc.", "self.svc.egress.", "agents.", "agents.store.", "engine."] {
        reached.extend(after(ports, before));
    }
    assert_eq!(
        reached,
        set([
            "self.svc.agents",
            "self.svc.egress",
            "self.svc.engine",
            "self.svc.model_turn",
            "self.svc.egress.request",
            "self.svc.egress.send",
            // When it is quiet, and the feed.
            "agents.as_ref",
            "agents.wait_until_quiet",
            "agents.interactive_arrives",
            "agents.decide_speak_v1",
            "agents.decide_gate_feed_post",
            "agents.store",
            "agents.store.add_feed",
            "engine.as_ref",
            "engine.models",
            "engine.preferred",
            "engine.complete",
        ])
    );
}

#[test]
fn the_files_that_run_a_workflow_use_these_parts_and_no_other() {
    let used = |at: &str| -> BTreeSet<String> {
        let code = code(at);
        let mut used = after(&code, "crate::");
        // Other crates of this server.
        used.extend(after(&code, "server_").into_iter().filter(|name| {
            code.contains(&format!("{name}::"))
        }));
        used
    };
    assert_eq!(
        used(FLOWS),
        set([
            "crate::agents_runner",
            "crate::config",
            "crate::egress",
            "crate::identity",
            "crate::mcp_egress",
            "server_account",
            "server_agents",
            "server_auth",
            "server_workflows",
        ])
    );
    assert_eq!(
        used(DRAFT),
        set(["crate::identity", "server_auth", "server_workflows"])
    );
    assert_eq!(
        used(RUNNER),
        set(["crate::definition", "crate::template"])
    );
    // Nobody else gives a run its abilities.
    let mut files = Vec::new();
    rust_files(&root().join("bins"), &mut files);
    rust_files(&root().join("crates"), &mut files);
    let givers: BTreeSet<String> = files
        .into_iter()
        .map(|at| at.strip_prefix(root()).unwrap().to_str().unwrap().to_owned())
        .filter(|at| !at.contains("/tests/") && !at.ends_with("tests.rs"))
        .filter(|at| {
            let code = code(at);
            code.contains("server_workflows") && code.contains("Portsfor")
        })
        .collect();
    assert_eq!(givers, set([FLOWS, DRAFT]));
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let at = entry.unwrap().path();
        if at.is_dir() {
            rust_files(&at, out);
        } else if at.extension().is_some_and(|e| e == "rs") {
            out.push(at);
        }
    }
}
