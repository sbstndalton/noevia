//! The vendored planner itself (vendor/ae-plan), when its binary is given in AUTOENGINE_PLAN_BIN
//! (CI and the build host build it with its own lock first); skipped otherwise. A synthetic GGUF
//! header (no weights) stands in for a model: the planner reads only the header.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use autoengine_link::{preset_options, run_plan, Plan, PlanCommand};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn share(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/ae-plan/share")
        .join(name)
}

#[test]
fn the_vendored_planner_plans_a_synthetic_model_with_the_production_documents() {
    let Some(bin) = std::env::var_os("AUTOENGINE_PLAN_BIN").map(PathBuf::from) else {
        eprintln!("AUTOENGINE_PLAN_BIN not set: the real planner is not run here");
        return;
    };
    let root = std::env::temp_dir().join(format!("autoengine-real-{}", std::process::id()));
    std::fs::create_dir_all(root.join("qa")).unwrap();
    let gguf = root.join("qa/synthetic.gguf");
    std::fs::write(
        &gguf,
        std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/synthetic-llama.gguf"),
        )
        .unwrap(),
    )
    .unwrap();
    // The header says 4.5 GiB of weights; a sparse file of that size, nothing written.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&gguf)
        .unwrap()
        .set_len(4_831_838_208)
        .unwrap();
    let cmd = PlanCommand {
        bin: std::fs::canonicalize(bin).unwrap(),
        gguf: "qa/synthetic.gguf".into(),
        hw: Some(share("planner-hw-gpu0.json")),
        rules: Some(share("rules.json")),
        images: vec!["prod".into()],
        ctx: None,
        models_root: Some(root.clone()),
    };
    let out = run_plan(&cmd, Duration::from_secs(60), &|| false);
    std::fs::remove_dir_all(&root).unwrap();
    let text = out.unwrap();
    let plan = Plan::parse(&text).unwrap();
    eprintln!(
        "candidates: {:?}",
        plan.candidates
            .iter()
            .map(|c| (&c.label, &c.role, &c.devices, c.n_cpu_moe, c.fit))
            .collect::<Vec<_>>()
    );
    match plan.choose() {
        Some(c) => {
            assert!(c.applicable() && c.fit && c.devices.len() <= 1, "{c:?}");
            let (opts, _) = preset_options(c, None, None);
            assert!(opts.iter().any(|(k, _)| *k == "ctx-size"), "{opts:?}");
        }
        None => assert!(!plan.refusal().is_empty()),
    }
}
