//! The planner link over fixtures (real plans the autoengine saved) and fake planners (shell
//! scripts standing in for `ae-plan`; no model is read or loaded).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use autoengine_link::{preset_options, run_plan, Plan, PlanCommand, RunError, Unapplied};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;
use std::time::{Duration, Instant};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "autoengine-link-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Writing a fake planner excludes every spawn in this binary. A thread that forks while another
/// still holds a script open for writing hands that descriptor to its child until the child's
/// exec, and exec of the script then fails with ETXTBSY (seen as SpawnFailed).
static SPAWN: RwLock<()> = RwLock::new(());

fn fake(dir: &Path, body: &str) -> PathBuf {
    let p = dir.join("ae-plan");
    let _w = SPAWN.write().unwrap_or_else(|e| e.into_inner());
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// `run_plan` under the shared side of [`SPAWN`]: no script is open for writing while it forks.
fn run(cmd: &PlanCommand, deadline: Duration, stop: &dyn Fn() -> bool) -> Result<String, RunError> {
    let _r = SPAWN.read().unwrap_or_else(|e| e.into_inner());
    run_plan(cmd, deadline, stop)
}

fn cmd(bin: PathBuf) -> PlanCommand {
    PlanCommand {
        bin,
        gguf: "m/model.gguf".into(),
        hw: None,
        rules: None,
        images: vec!["prod".into()],
        ctx: None,
        models_root: None,
    }
}

#[test]
fn dense_plan_chooses_best_predicted_with_mtp() {
    let plan = Plan::parse(&fixture("dense-mtp-1gpu.json")).unwrap();
    assert_eq!(plan.candidates.len(), 3);
    let c = plan.choose().unwrap();
    assert_eq!(c.role, "best-predicted");
    let (opts, not) = preset_options(c, None, None);
    let get = |k: &str| opts.iter().find(|(o, _)| *o == k).map(|(_, v)| v.as_str());
    assert_eq!(get("ctx-size"), c.ctx.map(|n| n.to_string()).as_deref());
    assert_eq!(get("flash-attn"), Some("on"));
    assert_eq!(get("spec-type"), Some("draft-mtp"));
    assert_eq!(get("spec-draft-n-max"), Some("3"));
    assert_eq!(get("temp"), None, "no card: no sampling");
    assert_eq!(get("split-mode"), Some("none"));
    assert_eq!(get("main-gpu"), Some("0"));
    assert_eq!(get("n-cpu-moe"), Some(""));
    assert!(!not.contains(&Unapplied::CpuExperts));
}

fn value<'a>(opts: &'a [(&'static str, String)], key: &str) -> Option<&'a str> {
    opts.iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.as_str())
}

#[test]
fn expert_layers_split_devices_and_threads_reach_the_preset() {
    // Two cards with CPU expert layers and an uneven split.
    let plan = Plan::parse(&fixture("moe-tiered.json")).unwrap();
    let c = plan.choose().unwrap();
    assert_eq!(c.role, "best-predicted");
    let (opts, not) = preset_options(c, None, None);
    assert_eq!(value(&opts, "n-cpu-moe"), Some("28"));
    assert_eq!(value(&opts, "tensor-split"), Some("73,25"));
    assert_eq!(value(&opts, "split-mode"), Some("layer"));
    assert_eq!(value(&opts, "main-gpu"), Some(""), "removed, not left over");
    assert_eq!(value(&opts, "threads"), Some("16"));
    assert!(not.is_empty(), "{not:?}");
    // One card tiered (the production GPU0 bundle sample): the other card stays out.
    let plan = Plan::parse(&fixture("moe-gpu0-tiered.json")).unwrap();
    let (opts, not) = preset_options(plan.choose().unwrap(), None, None);
    assert_eq!(value(&opts, "split-mode"), Some("none"));
    assert_eq!(value(&opts, "main-gpu"), Some("0"));
    assert_eq!(value(&opts, "tensor-split"), Some(""));
    assert_eq!(value(&opts, "n-cpu-moe"), Some("13"));
    assert_eq!(not, vec![Unapplied::Env]);
}

#[test]
fn a_placement_the_preset_cannot_say_is_never_applied_in_part() {
    for (devices, split) in [
        ("[1,2]", "null"),
        ("[0]", "[3,1]"),
        ("[0,1]", "[0,0]"),
        ("[0,1]", r#"["a","b"]"#),
        (r#"["x"]"#, "null"),
        ("[16]", "null"),
    ] {
        let plan = Plan::parse(&format!(
            r#"{{"candidates":[{{"engine":"llamacpp","role":"reference","devices":{devices},"tensor_split":{split},"predicted":{{"fit":true}}}}]}}"#
        ))
        .unwrap();
        assert_eq!(plan.choose(), None, "{devices} {split}");
        assert!(plan.refusal().contains("cannot set yet"));
        let (opts, not) = preset_options(&plan.candidates[0], None, None);
        assert!(opts.is_empty(), "{devices} {split}: {opts:?}");
        assert!(not.contains(&Unapplied::Devices), "{not:?}");
    }
    // The KV cache off the device is still not carried.
    let plan = Plan::parse(
        r#"{"candidates":[{"engine":"llamacpp","role":"reference","kv_offload":false,"predicted":{"fit":true}}]}"#,
    )
    .unwrap();
    assert_eq!(plan.choose(), None);
}

#[test]
fn a_model_that_fits_nowhere_says_so() {
    let plan = Plan::parse(&fixture("dense-gpu0.json")).unwrap();
    assert_eq!(plan.choose(), None);
    assert_eq!(
        plan.refusal(),
        "The tuning engine found no setting that fits this model."
    );
}

#[test]
fn other_engine_path_is_never_chosen() {
    let mut v: serde_json::Value = serde_json::from_str(&fixture("moe-a3b.json")).unwrap();
    for c in v["candidates"].as_array_mut().unwrap() {
        if c["role"] != "best-other-path" {
            c["predicted"]["fit"] = serde_json::Value::Bool(false);
        }
    }
    let plan = Plan::parse(&v.to_string()).unwrap();
    assert_eq!(
        plan.choose(),
        None,
        "only the other engine fits: nothing to apply"
    );
}

#[test]
fn a_two_card_best_is_applied_as_a_split() {
    let plan = Plan::parse(&fixture("dense-mtp.json")).unwrap();
    let c = plan.choose().unwrap();
    assert_eq!(c.role, "best-predicted");
    let (opts, _) = preset_options(c, None, None);
    assert_eq!(value(&opts, "split-mode"), Some("layer"));
    assert_eq!(value(&opts, "tensor-split"), Some(""));
}

#[test]
fn a_one_card_tune_never_takes_a_two_card_plan() {
    let plan = Plan::parse(&fixture("dense-mtp.json")).unwrap();
    assert_eq!(plan.choose_within(Some(1)).unwrap().role, "reference");
    let both = Plan::parse(&fixture("moe-tiered.json")).unwrap();
    assert_eq!(both.choose_within(Some(1)), None);
}

#[test]
fn reference_is_the_fallback() {
    let mut v: serde_json::Value = serde_json::from_str(&fixture("dense-mtp.json")).unwrap();
    for c in v["candidates"].as_array_mut().unwrap() {
        if c["role"] != "reference" {
            c["predicted"]["fit"] = serde_json::Value::Bool(false);
        }
    }
    let plan = Plan::parse(&v.to_string()).unwrap();
    assert_eq!(plan.choose().unwrap().role, "reference");
}

#[test]
fn malformed_plans_fail_closed() {
    for bad in [
        "",
        "[]",
        "{}",
        r#"{"candidates": {}}"#,
        r#"{"candidates": [{"label": "x"}]}"#,
        r#"{"candidates": [{"engine": "llamacpp", "spec": 3}]}"#,
    ] {
        assert_eq!(Plan::parse(bad), Err(RunError::Malformed), "{bad:?}");
    }
    let many = format!(
        r#"{{"candidates": [{}]}}"#,
        vec![r#"{"engine":"llamacpp"}"#; 17].join(",")
    );
    assert_eq!(Plan::parse(&many), Err(RunError::Malformed));
    // Out-of-range numbers are dropped, not applied.
    let p = Plan::parse(
        r#"{"candidates":[{"engine":"llamacpp","role":"reference","ctx":99999999999,"batch":0,"kv_type":"q3_weird","predicted":{"fit":true}}]}"#,
    )
    .unwrap();
    let (opts, not) = preset_options(p.choose().unwrap(), None, None);
    assert!(opts.is_empty(), "{opts:?}");
    assert_eq!(not, vec![Unapplied::KvType]);
}

#[test]
fn card_sampling_is_carried_and_context_capped() {
    let plan = Plan::parse(&fixture("dense-mtp.json")).unwrap();
    let c = plan.choose().unwrap();
    let card = model_card_settings::parse(&model_card_settings::Inputs {
        generation_config: Some(model_card_settings::Source {
            bytes: br#"{"temperature": 0.6, "top_p": 0.95, "top_k": 20, "min_p": 0.0}"#,
            revision: "0123456789abcdef0123456789abcdef01234567",
        }),
        ..Default::default()
    });
    let rec = card.recommended();
    let (opts, _) = preset_options(c, Some(&rec), Some(4096));
    let get = |k: &str| opts.iter().find(|(o, _)| *o == k).map(|(_, v)| v.as_str());
    assert_eq!(get("ctx-size"), Some("4096"));
    assert_eq!(get("temp"), Some("0.6"));
    assert_eq!(get("top-p"), Some("0.95"));
    assert_eq!(get("top-k"), Some("20"));
    assert_eq!(get("min-p"), Some("0"));
}

#[test]
fn fake_planner_round_trip() {
    let d = scratch("ok");
    let plan = d.join("plan.json");
    std::fs::write(&plan, fixture("dense-mtp-1gpu.json")).unwrap();
    // The fake checks it got exactly the fixed argv.
    let bin = fake(
        &d,
        &format!(
            "[ \"$*\" = 'plan m/model.gguf --images prod --no-reference' ] || exit 7\ncat '{}'",
            plan.display()
        ),
    );
    let out = run(&cmd(bin), Duration::from_secs(10), &|| false).unwrap();
    assert_eq!(Plan::parse(&out).unwrap().candidates.len(), 3);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn fake_planner_failures() {
    let d = scratch("fail");
    let bin = fake(&d, "echo secret-path-on-stderr >&2; exit 3");
    let e = run(&cmd(bin), Duration::from_secs(10), &|| false).unwrap_err();
    assert_eq!(e, RunError::Failed(Some(3)));
    assert!(!e.message().contains("secret"));

    let bin = fake(&d, "head -c 5000000 /dev/zero");
    assert_eq!(
        run(&cmd(bin), Duration::from_secs(20), &|| false),
        Err(RunError::TooLarge)
    );

    let missing = d.join("nope");
    assert_eq!(
        run(&cmd(missing), Duration::from_secs(1), &|| false),
        Err(RunError::NotInstalled)
    );
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn deadline_kills_the_whole_group() {
    let d = scratch("slow");
    let marker = d.join("child-alive");
    // A grandchild that would write the marker after 3 s if it survived the group kill.
    let bin = fake(
        &d,
        &format!("(sleep 3; touch '{}') &\nsleep 30", marker.display()),
    );
    let t = Instant::now();
    assert_eq!(
        run(&cmd(bin.clone()), Duration::from_millis(300), &|| false),
        Err(RunError::Timeout)
    );
    assert!(t.elapsed() < Duration::from_secs(5));

    let stop = AtomicBool::new(false);
    let t = Instant::now();
    let r = std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            stop.store(true, Ordering::SeqCst);
        });
        run(&cmd(bin), Duration::from_secs(30), &|| {
            stop.load(Ordering::SeqCst)
        })
    });
    assert_eq!(r, Err(RunError::Cancelled));
    assert!(t.elapsed() < Duration::from_secs(5));
    std::thread::sleep(Duration::from_secs(4));
    assert!(!marker.exists(), "a grandchild outlived the group kill");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_descendant_that_leaves_the_group_cannot_hold_the_run() {
    // setsid puts a sleeper (4 s, so nothing outlives the test long) in its own session, holding
    // stdout open past the group kill.
    let d = scratch("setsid");
    let bin = fake(&d, "setsid sleep 4 &\nsleep 30");
    let t = Instant::now();
    let r = run(&cmd(bin), Duration::from_millis(300), &|| false);
    assert_eq!(r, Err(RunError::Timeout));
    assert!(t.elapsed() < Duration::from_secs(6), "{:?}", t.elapsed());
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn spawn_errors_distinguish_not_installed_from_other_failures() {
    let d = scratch("spawn-err");

    // Missing executable -> NotInstalled (ENOENT).
    let missing = d.join("does-not-exist");
    assert_eq!(
        run(&cmd(missing), Duration::from_secs(1), &|| false),
        Err(RunError::NotInstalled)
    );

    // Non-executable file -> SpawnFailed (PermissionDenied), never NotInstalled.
    let non_exec = d.join("not-executable");
    {
        let _w = SPAWN.write().unwrap_or_else(|e| e.into_inner());
        std::fs::write(&non_exec, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&non_exec, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let err = run(&cmd(non_exec.clone()), Duration::from_secs(1), &|| false).unwrap_err();
    assert_eq!(err, RunError::SpawnFailed);
    assert_ne!(err.message(), RunError::NotInstalled.message());
    assert!(!err.message().contains(&non_exec.display().to_string()));
    assert!(!err.message().to_ascii_lowercase().contains("permission"));

    // Directory path -> SpawnFailed (EACCES), never NotInstalled.
    let subdir = d.join("dir-not-bin");
    std::fs::create_dir(&subdir).unwrap();
    assert_eq!(
        run(&cmd(subdir), Duration::from_secs(1), &|| false),
        Err(RunError::SpawnFailed)
    );

    // Invalid executable format -> SpawnFailed (ENOEXEC), never NotInstalled.
    let bad_exec = d.join("bad-format");
    {
        let _w = SPAWN.write().unwrap_or_else(|e| e.into_inner());
        std::fs::write(&bad_exec, b"\x7fBAD").unwrap();
        std::fs::set_permissions(&bad_exec, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let err = run(&cmd(bad_exec.clone()), Duration::from_secs(1), &|| false).unwrap_err();
    assert_eq!(err, RunError::SpawnFailed);
    assert!(!err.message().contains(&bad_exec.display().to_string()));

    std::fs::remove_dir_all(d).unwrap();
}
