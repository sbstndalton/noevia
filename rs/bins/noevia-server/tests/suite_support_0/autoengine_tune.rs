//! Auto-tune through the autoengine planner, the default (AUTOTUNE_RUNNER_IMPL unset): the start
//! runs a planner (a fake `ae-plan` script printing a saved plan; no model is read or loaded),
//! applies its chosen candidate through the native preset save, and every auto-tune route answers
//! from this job. Node's auto-tune bridges are never asked.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
use super::calibration_support;
use super::mcp_support as support;
use calibration_support as cal;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use support::*;

const PATH: &str = "/api/models/autotune";
const PLAN: &str =
    include_str!("../../../../crates/autoengine-link/tests/fixtures/dense-mtp-1gpu.json");

fn node(r: &Seen) -> (Duration, String) {
    if r.method == "POST" && r.path == "/internal/model-maintenance/load-refusal" {
        reply("200 OK", r#"{"refusal":null}"#)
    } else if r.method == "POST" && r.path == "/internal/models/facts" {
        // Core's inference budget (the preset save estimates against it).
        reply("200 OK", r#"{"budget":{"budgetGib":64},"sidecarNames":[]}"#)
    } else {
        reply("404 Not Found", r#"{"error":"Not found"}"#)
    }
}

fn planner(dir: &Path, body: &str) -> PathBuf {
    let p = dir.join("ae-plan");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// `planner`: the fake's script body (`None`: no planner installed).
async fn rig(
    planner_body: Option<&str>,
    extra: &[(&'static str, String)],
) -> (tempfile::TempDir, Front, Upstream, Arc<cal::Engine>) {
    rig_with(planner_body, extra, None).await
}

fn state_file(dir: &Path, e: &cal::Engine) -> PathBuf {
    use sha2::{Digest, Sha256};
    let hash: String = Sha256::digest(e.base().as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    dir.join(format!("autoengine-tune-{hash}.json"))
}

async fn rig_with(
    planner_body: Option<&str>,
    extra: &[(&'static str, String)],
    state: Option<&str>,
) -> (tempfile::TempDir, Front, Upstream, Arc<cal::Engine>) {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    up.set(node);
    let (e, mut env) = cal::native(d.path(), true).await;
    if let Some(text) = state {
        std::fs::write(state_file(d.path(), &e), text).unwrap();
    }
    let plan = d.path().join("plan.json");
    std::fs::write(&plan, PLAN).unwrap();
    let bin = match planner_body {
        Some(b) => planner(d.path(), &b.replace("$PLAN", &plan.display().to_string())),
        None => d.path().join("missing-ae-plan"),
    };
    env.push(("NOEVIA_RUST_AUTOENGINE_PLAN", bin.display().to_string()));
    for (k, f) in [
        ("NOEVIA_RUST_AUTOENGINE_HW", "hw.json"),
        ("NOEVIA_RUST_AUTOENGINE_RULES", "rules.json"),
    ] {
        std::fs::write(d.path().join(f), "{}").unwrap();
        env.push((k, d.path().join(f).display().to_string()));
    }
    env.push(("NOEVIA_RUST_AUTOENGINE_MODELS_PREFIX", "/models".into()));
    env.push(("NOEVIA_LEGACY_UPSTREAM", up.base()));
    env.push(("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()));
    env.extend(extra.iter().cloned());
    let f = front_env(d.path(), true, &env).await;
    (d, f, up, e)
}

fn no_bridge(up: &Upstream) {
    for r in up.seen() {
        assert!(
            !r.path.contains("autotune"),
            "Node asked: {} {}",
            r.method,
            r.path
        );
    }
}

async fn status(f: &Front) -> Value {
    let (s, v) = get(f.addr, &format!("{PATH}?model={}", cal::MODEL), ADMIN).await;
    assert_eq!(s, 200, "{v}");
    v
}

async fn settled(f: &Front) -> Value {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let v = status(f).await;
        if v["job"]["status"] != "running" {
            return v;
        }
        assert!(Instant::now() < deadline, "job still running: {v}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn start_body() -> String {
    json!({"model": cal::MODEL, "confirmPause": true}).to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tune_plans_applies_and_is_listed_without_node() {
    // The fake checks the fixed argv: the model below the router's mount, the default image.
    let (d, f, up, _e) = rig(
        Some(&format!(
            "case \"$*\" in 'plan {} --hw '*'/hw.json --rules '*'/rules.json --images prod --no-reference') ;; *) exit 9;; esac\n[ -n \"$AE_MODELS_ROOT\" ] || exit 8\ncat '$PLAN'",
            cal::FILE
        )),
        &[],
    )
    .await;
    let (s, v) = write(f.addr, "POST", PATH, ADMIN, &start_body()).await;
    assert_eq!(s, 202, "{v}");
    assert_eq!(v["status"], "running");
    assert_eq!(v["mode"], "autoengine");
    assert_eq!(v["queueProgress"], json!({"done": 0, "total": 1}), "{v}");
    let v = settled(&f).await;
    assert_eq!(v["job"]["status"], "passed", "{v}");
    assert_eq!(
        v["job"]["queueProgress"],
        json!({"done": 1, "total": 1}),
        "{v}"
    );
    let entry = &v["history"][0];
    assert_eq!(entry["plan"], "autoengine:prod/tensor+mtp", "{v}");
    assert_eq!(entry["spec"], "draft-mtp");
    // The model file path stays inside the front.
    assert!(!v["job"].to_string().contains("/models/"), "{v}");
    assert!(!v["history"].to_string().contains("/models/"), "{v}");
    let ini = cal::ini(d.path());
    assert!(ini.contains("spec-type = draft-mtp"), "{ini}");
    assert!(ini.contains("flash-attn = on"), "{ini}");
    // Listed as tuned now.
    let (s, v) = get(f.addr, &format!("{PATH}/untuned"), ADMIN).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["models"], json!([]), "{v}");
    assert_eq!(v["skipped"][0]["model"], cal::MODEL);
    // Finished: clear works, cancel has nothing to cancel.
    let (s, v) = write(f.addr, "POST", "/api/models/autotune/cancel", ADMIN, "{}").await;
    assert_eq!((s, &v["error"]), (409, &json!("No auto-tune is running.")));
    let (s, v) = write(f.addr, "POST", "/api/models/autotune/clear", ADMIN, "{}").await;
    assert_eq!((s, v), (200, json!({"cleared": true})));
    assert_eq!(status(&f).await["job"], Value::Null);
    no_bridge(&up);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_planner_installed_falls_back_to_the_trial_runner_never_node() {
    let (_d, f, up, _e) = rig(None, &[]).await;
    // The trial runner's own status shape (its KV candidates) and its own admission refusal.
    let v = status(&f).await;
    assert_eq!(v["kvCandidates"], json!(["bf16", "q8_0"]), "{v}");
    let (s, v) = write(f.addr, "POST", PATH, ADMIN, "{}").await;
    assert_eq!(s, 400, "{v}");
    no_bridge(&up);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failing_planner_fails_the_job_with_fixed_text() {
    let (d, f, up, _e) = rig(Some("echo /secret/path >&2; exit 4"), &[]).await;
    let before = cal::ini(d.path());
    let (s, _) = write(f.addr, "POST", PATH, ADMIN, &start_body()).await;
    assert_eq!(s, 202);
    let v = settled(&f).await;
    assert_eq!(v["job"]["status"], "failed", "{v}");
    assert_eq!(
        v["job"]["queueProgress"],
        json!({"done": 0, "total": 1}),
        "{v}"
    );
    assert_eq!(
        v["job"]["error"],
        "The tuning engine could not plan this model."
    );
    assert!(!v.to_string().contains("secret"));
    assert_eq!(cal::ini(d.path()), before);
    no_bridge(&up);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_stops_the_planner_before_anything_is_saved() {
    let (d, f, up, _e) = rig(Some("sleep 30; cat '$PLAN'"), &[]).await;
    let before = cal::ini(d.path());
    let (s, _) = write(f.addr, "POST", PATH, ADMIN, &start_body()).await;
    assert_eq!(s, 202);
    // A second start while one runs is refused.
    let (s, _) = write(f.addr, "POST", PATH, ADMIN, &start_body()).await;
    assert_eq!(s, 409);
    let (s, v) = write(f.addr, "POST", "/api/models/autotune/cancel", ADMIN, "{}").await;
    assert_eq!(s, 202, "{v}");
    let t = Instant::now();
    let v = settled(&f).await;
    assert!(t.elapsed() < Duration::from_secs(10));
    assert_eq!(v["job"]["status"], "cancelled", "{v}");
    assert_eq!(cal::ini(d.path()), before);
    no_bridge(&up);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_and_kv_settings_are_not_offered() {
    let (_d, f, up, _e) = rig(Some("cat '$PLAN'"), &[]).await;
    let (s, v) = write(f.addr, "POST", "/api/models/autotune/resume", ADMIN, "{}").await;
    assert_eq!((s, v), (404, json!({"error": "Auto-tune is unavailable"})));
    let (s, v) = write(
        f.addr,
        "POST",
        "/api/models/autotune/settings",
        ADMIN,
        &json!({"model": cal::MODEL, "allowQ5Kv": true}).to_string(),
    )
    .await;
    assert_eq!(
        (s, v),
        (404, json!({"error": "Auto-tune settings are unavailable"}))
    );
    // Members are refused as before.
    let (s, _) = write(f.addr, "POST", PATH, MEMBER, &start_body()).await;
    assert_eq!(s, 403);
    no_bridge(&up);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_trial_runner_is_still_an_explicit_choice() {
    // AUTOTUNE_RUNNER_IMPL=rust: the in-repo runner answers; the planner is never run.
    let (d, f, _up, _e) = rig(
        Some("touch \"$(dirname \"$0\")/ran\"; cat '$PLAN'"),
        &[("AUTOTUNE_RUNNER_IMPL", "rust".into())],
    )
    .await;
    let v = status(&f).await;
    assert_eq!(v["kvCandidates"], json!(["bf16", "q8_0"]), "{v}");
    let _ = write(f.addr, "POST", PATH, ADMIN, "{}").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!d.path().join("ran").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_marks_a_running_job_interrupted() {
    let saved = json!({"job": {"id": "j1", "model": cal::MODEL, "status": "running", "mode": "autoengine", "startedAt": 1}, "history": {}});
    let (_d, f, up, _e) = rig_with(Some("cat '$PLAN'"), &[], Some(&saved.to_string())).await;
    let v = status(&f).await;
    assert_eq!(v["job"]["status"], "interrupted", "{v}");
    let (s, v) = write(f.addr, "POST", "/api/models/autotune/clear", ADMIN, "{}").await;
    assert_eq!((s, v), (200, json!({"cleared": true})));
    no_bridge(&up);
}

fn card_dir(root: &Path, model: &str) -> PathBuf {
    let dir = root.join(model);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("revision"),
        "0123456789abcdef0123456789abcdef01234567\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("generation_config.json"),
        r#"{"temperature": 0.6, "top_p": 0.95, "top_k": 20, "min_p": 0.0}"#,
    )
    .unwrap();
    dir
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cards_recommended_sampling_is_saved_with_the_plan() {
    let cards = tempfile::tempdir().unwrap();
    card_dir(cards.path(), cal::MODEL);
    let (d, f, up, _e) = rig(
        Some("cat '$PLAN'"),
        &[(
            "NOEVIA_RUST_AUTOENGINE_CARDS_DIR",
            cards.path().display().to_string(),
        )],
    )
    .await;
    let (s, _) = write(f.addr, "POST", PATH, ADMIN, &start_body()).await;
    assert_eq!(s, 202);
    let v = settled(&f).await;
    assert_eq!(v["job"]["status"], "passed", "{v}");
    assert_eq!(v["history"][0]["sampling"]["top-k"], "20", "{v}");
    let ini = cal::ini(d.path());
    for line in ["temp = 0.6", "top-p = 0.95", "top-k = 20", "min-p = 0"] {
        assert!(ini.contains(line), "{line}: {ini}");
    }
    no_bridge(&up);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_symlinked_card_directory_is_not_read() {
    let cards = tempfile::tempdir().unwrap();
    let real = card_dir(cards.path(), "elsewhere");
    std::os::unix::fs::symlink(&real, cards.path().join(cal::MODEL)).unwrap();
    let (d, f, _up, _e) = rig(
        Some("cat '$PLAN'"),
        &[(
            "NOEVIA_RUST_AUTOENGINE_CARDS_DIR",
            cards.path().display().to_string(),
        )],
    )
    .await;
    let (s, _) = write(f.addr, "POST", PATH, ADMIN, &start_body()).await;
    assert_eq!(s, 202);
    let v = settled(&f).await;
    assert_eq!(v["job"]["status"], "passed", "{v}");
    assert!(!cal::ini(d.path()).contains("top-k = 20"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_system_routing_model_is_refused_with_nodes_text() {
    // Ported from core routes/models.test.cjs (the Node start this replaces): the router lists
    // laya-mini, the system routing model; starting it is a 400 with Node's sentence.
    let (d, f, up, _e) = rig(Some("cat '$PLAN'"), &[]).await;
    let before = cal::ini(d.path());
    let (s, v) = write(
        f.addr,
        "POST",
        PATH,
        ADMIN,
        &json!({"model": "laya-mini", "confirmPause": true}).to_string(),
    )
    .await;
    assert_eq!(
        (s, &v["error"]),
        (400, &json!("System routing model — not tuned")),
        "{v}"
    );
    assert_eq!(cal::ini(d.path()), before);
    // And it is never in the untuned list.
    let (_, v) = get(f.addr, &format!("{PATH}/untuned"), ADMIN).await;
    assert!(!v.to_string().contains("laya-mini"), "{v}");
    no_bridge(&up);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_row_without_model_args_is_found_through_its_models_ini_section() {
    // laya-mini is the system model; synth's row loses its --model argument (an engine that
    // does not report args): the file comes from models.ini, as Node's tuner read it.
    let (d, f, up, e) = rig(Some("cat '$PLAN'"), &[]).await;
    e.no_args.store(true, std::sync::atomic::Ordering::Release);
    let (s, v) = get(f.addr, &format!("{PATH}/untuned"), ADMIN).await;
    assert_eq!(s, 200);
    assert_eq!(v["models"], json!([cal::MODEL]), "{v}");
    let (s, _) = write(f.addr, "POST", PATH, ADMIN, &start_body()).await;
    assert_eq!(s, 202);
    assert_eq!(settled(&f).await["job"]["status"], "passed");
    assert!(cal::ini(d.path()).contains("spec-type = draft-mtp"));
    no_bridge(&up);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_models_ini_change_during_the_plan_saves_nothing() {
    // The fake planner marks that it runs (the tuner has read models.ini's revision by then), then
    // waits before answering.
    let (d, f, up, _e) = rig(
        Some("touch \"$(dirname \"$0\")/planning\"; sleep 2; cat '$PLAN'"),
        &[],
    )
    .await;
    let (s, _) = write(f.addr, "POST", PATH, ADMIN, &start_body()).await;
    assert_eq!(s, 202);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !d.path().join("planning").exists() {
        assert!(Instant::now() < deadline, "the planner never started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Someone edits models.ini while the planner runs.
    let ini = d.path().join("models.ini");
    let edited = format!(
        "{}\n; edited by hand\n",
        std::fs::read_to_string(&ini).unwrap()
    );
    std::fs::write(&ini, &edited).unwrap();
    let v = settled(&f).await;
    assert_eq!(v["job"]["status"], "failed", "{v}");
    assert!(
        v["job"]["error"]
            .as_str()
            .unwrap()
            .contains("changed while it was being tuned"),
        "{v}"
    );
    assert_eq!(std::fs::read_to_string(&ini).unwrap(), edited);
    no_bridge(&up);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_symlinked_model_file_is_never_handed_to_the_planner() {
    let (d, f, up, _e) = rig(Some("touch \"$(dirname \"$0\")/ran\"; cat '$PLAN'"), &[]).await;
    let file = d.path().join("models").join(cal::FILE);
    let elsewhere = d.path().join("elsewhere.gguf");
    std::fs::rename(&file, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
    let (s, _) = write(f.addr, "POST", PATH, ADMIN, &start_body()).await;
    assert_eq!(s, 202);
    let v = settled(&f).await;
    assert_eq!(v["job"]["status"], "failed", "{v}");
    assert_eq!(v["job"]["error"], "That model cannot be tuned.");
    assert!(!d.path().join("ran").exists(), "the planner ran");
    no_bridge(&up);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bulk_job_queue_progress_counts_only_passed_models() {
    // 3 untuned models: first fails, second passes, third fails -> done must be 1/3 (never 2/3).
    let (d, f, up, e) = rig(
        Some("case \"$2\" in extra-unloaded-0.gguf) cat '$PLAN';; *) exit 4;; esac"),
        &[],
    )
    .await;
    e.extra_unloaded
        .store(2, std::sync::atomic::Ordering::Release);
    let models_dir = d.path().join("models");
    let synth_bytes = std::fs::read(models_dir.join(cal::FILE)).unwrap();
    for name in ["extra-unloaded-0.gguf", "extra-unloaded-1.gguf"] {
        std::fs::write(models_dir.join(name), &synth_bytes).unwrap();
    }
    let ini_path = d.path().join("models.ini");
    let mut ini = std::fs::read_to_string(&ini_path).unwrap();
    ini.push_str(
        "\n[extra-unloaded-0]\nmodel = /models/extra-unloaded-0.gguf\nctx-size = 4096\n\n[extra-unloaded-1]\nmodel = /models/extra-unloaded-1.gguf\nctx-size = 4096\n",
    );
    std::fs::write(&ini_path, ini).unwrap();

    let (s, v) = write(
        f.addr,
        "POST",
        PATH,
        ADMIN,
        &json!({"untuned": true, "confirmPause": true}).to_string(),
    )
    .await;
    assert_eq!(s, 202, "{v}");
    assert_eq!(v["queueProgress"], json!({"done": 0, "total": 3}), "{v}");

    let v = settled(&f).await;
    assert_eq!(v["job"]["status"], "passed", "{v}");
    assert_eq!(
        v["job"]["queueProgress"],
        json!({"done": 1, "total": 3}),
        "{v}"
    );
    let statuses: Vec<(&str, &str)> = v["job"]["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["model"].as_str().unwrap(), m["status"].as_str().unwrap()))
        .collect();
    assert_eq!(
        statuses,
        vec![
            (cal::MODEL, "failed"),
            ("extra-unloaded-0", "passed"),
            ("extra-unloaded-1", "failed"),
        ]
    );
    no_bridge(&up);
}
