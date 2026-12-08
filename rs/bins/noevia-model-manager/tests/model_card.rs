//! The card fetch against a fake Hub on loopback, and the scripted placement over what it read.
//! No network: every repo, file and figure here is synthetic.
#![cfg(feature = "native-download-plan")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
use axum::{
    http::{header, Method, StatusCode, Uri},
    response::IntoResponse,
    Router,
};
#[cfg(all(feature = "native-section-writes", feature = "native-safe-defaults"))]
use noevia_model_manager::section_writes::{Outcome, SectionWrites};
use noevia_model_manager::{
    add,
    card::{self, CardError, Cards, MAX_INFO_BYTES},
    engine_facts::{EngineFacts, GpuFact},
    host::{HostPoint, HostResponse},
    placement::{self, Machine, Request},
    setup,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
};

const QUANT: &str = "qa-org/synthetic-GGUF";
const BASE: &str = "qa-org/synthetic";
const REV_Q: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const REV_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const GB: u64 = 1_000_000_000;

#[derive(Clone)]
enum Answer {
    Ok(Vec<u8>),
    Redirect(String),
    Status(u16),
}

type Routes = HashMap<String, Answer>;
type Seen = Arc<Mutex<Vec<String>>>;

/// A server that answers by path (the query is recorded, not matched) and 404s the rest.
async fn serve(routes: Routes) -> (String, Seen) {
    let seen: Seen = Seen::default();
    let log = seen.clone();
    let routes = Arc::new(routes);
    let app = Router::new().fallback(move |uri: Uri| {
        let (routes, log) = (routes.clone(), log.clone());
        async move {
            log.lock().unwrap().push(uri.to_string());
            match routes.get(uri.path()).cloned() {
                Some(Answer::Ok(body)) => body.into_response(),
                Some(Answer::Redirect(to)) => {
                    (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, to)]).into_response()
                }
                Some(Answer::Status(code)) => StatusCode::from_u16(code).unwrap().into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (origin, seen)
}

fn info(revision: &str, files: &[(&str, u64)], extra: Value) -> Answer {
    let siblings: Vec<Value> = files
        .iter()
        .map(|(name, size)| json!({"rfilename": name, "size": size}))
        .collect();
    let mut body = json!({"sha": revision, "siblings": siblings});
    body.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    Answer::Ok(body.to_string().into_bytes())
}

fn text(body: &str) -> Answer {
    Answer::Ok(body.as_bytes().to_vec())
}

fn resolve(repo: &str, revision: &str, file: &str) -> String {
    format!("/{repo}/resolve/{revision}/{file}")
}

/// A quant repo made from a base model, as the Hub describes both.
fn hub() -> Routes {
    let mut routes = Routes::new();
    routes.insert(
        format!("/api/models/{QUANT}"),
        info(
            REV_Q,
            &[
                ("README.md", 100),
                ("synthetic-Q4_K_M.gguf", 9 * GB),
                ("synthetic-Q8_0.gguf", 28 * GB),
                ("synthetic-BF16-00001-of-00002.gguf", 36 * GB),
                ("synthetic-BF16-00002-of-00002.gguf", 35 * GB),
            ],
            json!({"gguf": {"architecture": "syntheticmoe", "context_length": 131072}}),
        ),
    );
    routes.insert(
        resolve(QUANT, REV_Q, "README.md"),
        text(&format!("---\nbase_model: {BASE}\n---\n# Synthetic GGUF\n")),
    );
    routes.insert(
        format!("/api/models/{BASE}"),
        info(
            REV_B,
            &[
                ("README.md", 100),
                ("generation_config.json", 100),
                ("config.json", 100),
                ("tokenizer_config.json", 100),
            ],
            json!({"pipeline_tag": "text-generation"}),
        ),
    );
    routes.insert(resolve(BASE, REV_B, "README.md"), text("# Synthetic\n"));
    routes.insert(
        resolve(BASE, REV_B, "generation_config.json"),
        text(r#"{"do_sample": true, "temperature": 0.6, "top_p": 0.9, "top_k": 30}"#),
    );
    routes.insert(
        resolve(BASE, REV_B, "config.json"),
        text(
            r#"{"model_type": "synthetic_moe", "max_position_embeddings": 131072,
                "hidden_size": 4096, "num_hidden_layers": 40, "num_attention_heads": 32,
                "num_key_value_heads": 8, "num_experts": 64, "num_experts_per_tok": 8}"#,
        ),
    );
    routes.insert(
        resolve(BASE, REV_B, "tokenizer_config.json"),
        text(r#"{"chat_template": "{{ messages }}"}"#),
    );
    routes
}

fn source<'a>(view: &'a Value, repo: &str, file: &str) -> &'a Value {
    view["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["repo"] == repo && s["file"] == file)
        .unwrap_or_else(|| panic!("no source {repo}/{file} in {view}"))
}

#[tokio::test]
async fn a_card_is_read_at_pinned_commits_and_then_from_the_cache() {
    let (origin, seen) = serve(hub()).await;
    let data = tempfile::tempdir().unwrap();
    let cards = Cards::with_origin(data.path(), &origin).unwrap();
    let card = cards.card(QUANT, None).await.unwrap();
    assert_eq!(card.base, Some((BASE.to_owned(), REV_B.to_owned())));
    let view = card.view(Some("synthetic-Q4_K_M.gguf"));
    assert_eq!(view["revision"], REV_Q);
    assert_eq!(view["kind"], "chat");
    assert_eq!(view["architecture"], "syntheticmoe");
    assert_eq!(view["chatTemplate"], true);
    assert_eq!(view["contextLength"], 131_072);
    assert_eq!(view["sampling"]["temperature"], 0.6);
    assert_eq!(view["sampling"]["top_k"], 30.0);
    assert_eq!(view["preset"]["temp"], "0.6");
    assert_eq!(view["preset"]["top-p"], "0.9");
    assert_eq!(view["fileBytes"], 9 * GB);
    assert_eq!(view["quant"], "Q4_K_M");
    let asked = seen.lock().unwrap().clone();
    assert!(asked.iter().all(|p| !p.contains("/main/")), "{asked:?}");
    // A file a repo does not list is not asked for.
    assert!(!asked.iter().any(|p| p.contains("chat_template.jinja")));
    assert_eq!(
        source(&view, BASE, "chat_template.jinja")["status"],
        "absent"
    );

    // A new process on the same data folder asks only which commit is newest.
    let again = Cards::with_origin(data.path(), &origin).unwrap();
    let before = seen.lock().unwrap().len();
    let second = again.card(QUANT, None).await.unwrap();
    assert_eq!(second.view(None)["preset"], view["preset"]);
    let new = seen.lock().unwrap()[before..].to_vec();
    assert!(new.iter().all(|p| p.starts_with("/api/models/")), "{new:?}");
}

#[tokio::test]
async fn a_redirect_off_the_origin_is_refused_and_one_on_it_is_followed() {
    let (elsewhere, other) = serve(Routes::new()).await;
    let mut routes = hub();
    routes.insert(
        resolve(BASE, REV_B, "generation_config.json"),
        Answer::Redirect(format!("{elsewhere}/stolen")),
    );
    let Some(Answer::Ok(config)) = routes.remove(&resolve(BASE, REV_B, "config.json")) else {
        panic!("config fixture");
    };
    routes.insert(
        resolve(BASE, REV_B, "config.json"),
        Answer::Redirect("/api/resolve-cache/config.json".into()),
    );
    routes.insert("/api/resolve-cache/config.json".into(), Answer::Ok(config));
    let (origin, _) = serve(routes).await;
    let data = tempfile::tempdir().unwrap();
    let cards = Cards::with_origin(data.path(), &origin).unwrap();
    let card = cards.card(QUANT, None).await.unwrap();
    let view = card.view(None);
    assert_eq!(
        source(&view, BASE, "generation_config.json")["status"],
        "refused"
    );
    assert_eq!(source(&view, BASE, "config.json")["status"], "read");
    assert!(other.lock().unwrap().is_empty());

    // The repo description itself may not be sent elsewhere either.
    let mut routes = Routes::new();
    routes.insert(
        format!("/api/models/{QUANT}"),
        Answer::Redirect(format!("{elsewhere}/info")),
    );
    let (origin, _) = serve(routes).await;
    let cards = Cards::with_origin(data.path(), &origin).unwrap();
    assert_eq!(
        cards.card(QUANT, None).await.unwrap_err(),
        CardError::OffOrigin
    );
    assert!(other.lock().unwrap().is_empty());
}

#[tokio::test]
async fn oversized_answers_are_not_kept() {
    let mut routes = hub();
    routes.insert(
        resolve(BASE, REV_B, "config.json"),
        Answer::Ok(vec![b' '; model_card_settings::MAX_JSON_BYTES + 1]),
    );
    let (origin, _) = serve(routes).await;
    let data = tempfile::tempdir().unwrap();
    let cards = Cards::with_origin(data.path(), &origin).unwrap();
    let view = cards.card(QUANT, None).await.unwrap().view(None);
    assert_eq!(source(&view, BASE, "config.json")["status"], "too-large");
    let cached = data
        .path()
        .join("card-cache")
        .join(BASE)
        .join(REV_B)
        .join("config.json");
    assert!(!cached.exists());

    let mut routes = Routes::new();
    routes.insert(
        format!("/api/models/{QUANT}"),
        Answer::Ok(vec![b' '; MAX_INFO_BYTES + 1]),
    );
    let (origin, _) = serve(routes).await;
    let cards = Cards::with_origin(data.path(), &origin).unwrap();
    assert_eq!(
        cards.card(QUANT, None).await.unwrap_err(),
        CardError::TooLarge
    );
}

#[tokio::test]
async fn hub_refusals_and_bad_names_are_named() {
    let mut routes = Routes::new();
    routes.insert("/api/models/qa-org/gated".into(), Answer::Status(401));
    routes.insert("/api/models/qa-org/busy".into(), Answer::Status(429));
    routes.insert("/api/models/qa-org/broken".into(), Answer::Status(500));
    routes.insert("/api/models/qa-org/junk".into(), text("not json"));
    let (origin, seen) = serve(routes).await;
    let data = tempfile::tempdir().unwrap();
    let cards = Cards::with_origin(data.path(), &origin).unwrap();
    for (repo, want) in [
        ("qa-org/gated", CardError::Gated),
        ("qa-org/busy", CardError::RateLimited),
        ("qa-org/broken", CardError::Unreachable),
        ("qa-org/junk", CardError::Unreachable),
        ("qa-org/gone", CardError::NotFound),
    ] {
        assert_eq!(cards.card(repo, None).await.unwrap_err(), want, "{repo}");
    }
    let asked = seen.lock().unwrap().len();
    for repo in [
        "qa-org",
        "a/b/c",
        "../x",
        "qa-org/..",
        "qa-org/x?y",
        "https://elsewhere.invalid/x",
    ] {
        assert_eq!(
            cards.card(repo, None).await.unwrap_err(),
            CardError::BadRepo,
            "{repo}"
        );
    }
    assert_eq!(
        cards.card(QUANT, Some("main")).await.unwrap_err(),
        CardError::BadRevision
    );
    assert_eq!(seen.lock().unwrap().len(), asked);
}

fn machine() -> Machine {
    machine_with(true)
}

fn machine_with(docker_read: bool) -> Machine {
    let gpu = |id: &str| GpuFact {
        id: id.to_owned(),
        pci: None,
        vram_total_mib: 16 * 1024,
        source: "env",
    };
    let host = HostResponse {
        current: Some(HostPoint {
            ts: 0.0,
            cpu_pct: 0.0,
            mem_used_gb: 8.0,
            mem_total_gb: 96.0,
            mem_available_gb: 88.0,
            gtt_used_gb: None,
        }),
        history: vec![],
        hostname: None,
        engine: Some(EngineFacts {
            gpus: Some(vec![gpu("card0"), gpu("card1")]),
            docker_read,
            engine_mem_limit_gb: None,
            other_services_gb: docker_read.then_some(6.0),
            sampled_ago_s: None,
        }),
    };
    Machine::of(&host, Path::new("/nonexistent-drm")).unwrap()
}

fn request(file: &str, mode: &str, budget_gib: Option<u64>) -> Request {
    let mut body = json!({"repo": QUANT, "file": file, "mode": mode});
    if let Some(gib) = budget_gib {
        body["budgetGib"] = gib.into();
    }
    Request::parse(body.to_string().as_bytes()).unwrap()
}

async fn planned(cards: &Cards, request: &Request) -> Result<Value, (u16, &'static str)> {
    let models = tempfile::tempdir().unwrap();
    placement::run(cards, models.path(), request, &machine()).await
}

#[tokio::test]
async fn the_two_modes_place_three_sizes_on_two_cards() {
    let (origin, _) = serve(hub()).await;
    let data = tempfile::tempdir().unwrap();
    let cards = Cards::with_origin(data.path(), &origin).unwrap();
    for (file, bytes) in [
        ("synthetic-Q4_K_M.gguf", 9 * GB),
        ("synthetic-Q8_0.gguf", 28 * GB),
        ("synthetic-BF16-00001-of-00002.gguf", 71 * GB),
    ] {
        let one = planned(&cards, &request(file, "single-gpu", None))
            .await
            .unwrap();
        let all = planned(&cards, &request(file, "all-gpus", None))
            .await
            .unwrap();
        for plan in [&one, &all] {
            assert_eq!(plan["fits"], true, "{plan}");
            assert_eq!(plan["fileBytes"], bytes);
            assert_eq!(plan["layersKnown"], true);
            assert_eq!(plan["preset"]["temp"], "0.6");
            assert_eq!(plan["card"]["kind"], "chat");
        }
        assert_eq!(one["devices"], json!([0]), "{one}");
        assert_eq!(one["keptFree"], json!([1]));
        assert_eq!(one["preset"]["split-mode"], "none");
        assert!(one["preset"].get("tensor-split").is_none());
        assert_eq!(all["devices"], json!([0, 1]), "{all}");
        assert_eq!(all["keptFree"], json!([]));
        assert_eq!(all["preset"]["split-mode"], "layer");
        assert!(all["preset"]["tensor-split"].is_string());
        // Both cards together never need more RAM than one.
        assert!(
            all["estimate"]["ramMib"].as_f64() <= one["estimate"]["ramMib"].as_f64(),
            "{one}\n{all}"
        );
    }
}

#[tokio::test]
async fn the_budget_the_file_and_an_unknown_shape_are_told_apart() {
    let (origin, _) = serve(hub()).await;
    let data = tempfile::tempdir().unwrap();
    let cards = Cards::with_origin(data.path(), &origin).unwrap();
    let big = planned(
        &cards,
        &request("synthetic-BF16-00001-of-00002.gguf", "all-gpus", Some(48)),
    )
    .await
    .unwrap();
    assert_eq!(big["fits"], false, "{big}");
    assert!(big["problem"]
        .as_str()
        .unwrap()
        .contains("inference budget"));
    let missing = planned(&cards, &request("nope.gguf", "all-gpus", None)).await;
    assert_eq!(missing.unwrap_err().0, 404);
    let readme = planned(&cards, &request("README.md", "all-gpus", None)).await;
    assert_eq!(readme.unwrap_err().0, 400);

    let mut routes = hub();
    routes.remove(&resolve(BASE, REV_B, "config.json"));
    let (origin, _) = serve(routes).await;
    let data = tempfile::tempdir().unwrap();
    let cards = Cards::with_origin(data.path(), &origin).unwrap();
    let guess = planned(
        &cards,
        &request("synthetic-Q4_K_M.gguf", "single-gpu", None),
    )
    .await
    .unwrap();
    assert_eq!(guess["layersKnown"], false, "{guess}");
    assert_eq!(guess["preset"]["n-gpu-layers"], "auto");
    assert_eq!(guess["preset"]["fit"], "on");
    assert!(guess["preset"].get("ctx-size").is_none());
    assert!(guess["preset"].get("n-cpu-moe").is_none());
}

#[test]
fn a_plan_request_is_checked() {
    for body in [
        r#"[]"#,
        r#"{"file":"m.gguf","mode":"all-gpus"}"#,
        r#"{"repo":"a/b","mode":"all-gpus"}"#,
        r#"{"repo":"a/b","file":"m.gguf","mode":"both"}"#,
        r#"{"repo":"a/b","file":"m.gguf","mode":"single-gpu","gpu":-1}"#,
        r#"{"repo":"a/b","file":"m.gguf","mode":"single-gpu","gpu":99}"#,
    ] {
        assert!(Request::parse(body.as_bytes()).is_err(), "{body}");
    }
    let ok = Request::parse(br#"{"repo":"a/b","file":"m.gguf","mode":"single-gpu","gpu":1}"#);
    assert_eq!(ok.unwrap().gpu, Some(1));
}

#[test]
fn the_machine_is_unknown_until_the_sampler_knows_it() {
    let host = HostResponse {
        current: None,
        history: vec![],
        hostname: None,
        engine: None,
    };
    assert!(Machine::of(&host, Path::new("/nonexistent-drm")).is_none());
    let view = machine().view();
    assert_eq!(view["supported"], true);
    assert_eq!(view["devices"][1]["vramTotalMib"], 16384);
    assert_eq!(view["ram"]["usableForModelsMib"], 90 * 1024);
    assert_eq!(view["ram"]["otherServicesKnown"], true);
    // Unreadable Docker facts are not "no other services": only what is available now counts.
    let blind = machine_with(false).view();
    assert_eq!(blind["ram"]["usableForModelsMib"], 88 * 1024);
    assert_eq!(blind["ram"]["otherServicesKnown"], false);
    assert_eq!(view["modes"], json!(["single-gpu", "all-gpus"]));
}

fn record(file: &str, mode: &str) -> setup::Setup {
    setup::Setup {
        section: "synthetic-Q4_K_M".into(),
        repo: QUANT.into(),
        file: file.into(),
        mode: mode.into(),
        created_at: 1,
        applied: None,
        card: None,
    }
}

#[cfg(all(feature = "native-section-writes", feature = "native-safe-defaults"))]
#[tokio::test]
async fn a_download_with_a_placement_is_set_up_with_it_and_the_cards_settings() {
    let (origin, _) = serve(hub()).await;
    let data = tempfile::tempdir().unwrap();
    let cards = Cards::with_origin(data.path(), &origin).unwrap();
    let models = tempfile::tempdir().unwrap();
    std::fs::write(models.path().join("synthetic-Q4_K_M.gguf"), b"synthetic").unwrap();
    let ini = models.path().join("models.ini");
    let writes = SectionWrites::new(&ini, (1024, 2048));
    writes.set_safe_models(models.path());
    let plan = planned(&cards, &request("synthetic-Q4_K_M.gguf", "all-gpus", None)).await;
    let asked = setup::Asked {
        setup: record("synthetic-Q4_K_M.gguf", "all-gpus"),
        plan: plan.map_err(|(_, m)| m),
    };
    let (outcome, laid) = writes.native_defaults_asked("synthetic-Q4_K_M", &asked);
    let Outcome::Json(200, body) = outcome else {
        panic!("{outcome:?}")
    };
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["placement"]["applied"], true, "{body}");
    assert_eq!(body["placement"]["problem"], Value::Null);
    let text = std::fs::read_to_string(&ini).unwrap();
    for line in [
        "split-mode = layer",
        "tensor-split = ",
        "temp = 0.6",
        "top-p = 0.9",
        "top-k = 30",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    for key in &laid {
        assert!(
            text.contains(&format!("\n{key} = ")),
            "{key} was not written\n{text}"
        );
    }
    assert!(!text.contains("threads"), "{text}");
    // One name for the GPU layers, never `ngl` and `n-gpu-layers` side by side.
    assert!(!text.contains("n-gpu-layers"), "{text}");
    assert_eq!(text.matches("\nngl = ").count(), 1, "{text}");
    assert!(!text.contains("ctx-size = 8192"), "{text}");
    let done = asked.done(&laid);
    assert_eq!(done.card.unwrap()["kind"], "chat");
    assert_eq!(done.applied.unwrap()["fits"], true);

    // A plan that does not fit leaves the plain safe defaults and says why.
    std::fs::remove_file(&ini).unwrap();
    let plan = planned(
        &cards,
        &request("synthetic-BF16-00001-of-00002.gguf", "all-gpus", Some(48)),
    )
    .await;
    let asked = setup::Asked {
        setup: record("synthetic-BF16-00001-of-00002.gguf", "all-gpus"),
        plan: plan.map_err(|(_, m)| m),
    };
    let (outcome, laid) = writes.native_defaults_asked("synthetic-Q4_K_M", &asked);
    assert!(matches!(outcome, Outcome::Json(200, _)));
    assert!(laid.is_empty());
    let text = std::fs::read_to_string(&ini).unwrap();
    assert!(text.contains("ctx-size = 8192"), "{text}");
    assert!(!text.contains("split-mode"), "{text}");
    assert!(asked.note(&laid, &[])["problem"]
        .as_str()
        .unwrap()
        .contains("inference budget"));
}

/// models.ini lines are llama-server arguments: a plan cannot add a listener, a key or a file.
#[cfg(all(feature = "native-section-writes", feature = "native-safe-defaults"))]
#[test]
fn a_hostile_plan_writes_none_of_its_options() {
    let models = tempfile::tempdir().unwrap();
    std::fs::write(models.path().join("synthetic-Q4_K_M.gguf"), b"synthetic").unwrap();
    let ini = models.path().join("models.ini");
    let writes = SectionWrites::new(&ini, (1024, 2048));
    writes.set_safe_models(models.path());
    let asked = setup::Asked {
        setup: record("synthetic-Q4_K_M.gguf", "all-gpus"),
        plan: Ok(json!({"fits": true, "preset": {
            "host": "0.0.0.0", "port": "1", "api-key": "k", "lora": "/x",
            "chat-template-file": "/x", "log-file": "/x", "a = b": "c", "[x]": "y", "#c": "d",
            "temp": "0.6", "split-mode": "layer", "n-gpu-layers": "7",
        }})),
    };
    let (outcome, laid) = writes.native_defaults_asked("synthetic-Q4_K_M", &asked);
    let Outcome::Json(200, body) = outcome else {
        panic!("{outcome:?}")
    };
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        body["placement"]["notApplied"].as_array().unwrap().len(),
        9,
        "{body}"
    );
    assert_eq!(laid.len(), 3, "{laid:?}");
    let text = std::fs::read_to_string(&ini).unwrap();
    for bad in [
        "host",
        "port",
        "api-key",
        "lora",
        "chat-template-file",
        "log-file",
        "a = b",
        "[x]",
        "#c",
    ] {
        assert!(!text.contains(bad), "{bad}\n{text}");
    }
    for line in ["temp = 0.6", "split-mode = layer", "ngl = 7"] {
        assert!(text.contains(line), "{line}\n{text}");
    }
}

/// With no server budget the measured machine is the limit, not "unlimited".
#[tokio::test]
async fn a_plan_without_a_budget_is_still_held_to_the_machine() {
    let mut routes = hub();
    routes.insert(
        format!("/api/models/{QUANT}"),
        info(REV_Q, &[("synthetic-HUGE.gguf", 200 * GB)], json!({})),
    );
    let (origin, _) = serve(routes).await;
    let data = tempfile::tempdir().unwrap();
    let cards = Cards::with_origin(data.path(), &origin).unwrap();
    for mode in ["single-gpu", "all-gpus"] {
        let plan = planned(&cards, &request("synthetic-HUGE.gguf", mode, None))
            .await
            .unwrap();
        assert_eq!(plan["fits"], false, "{plan}");
    }
}

#[test]
fn the_card_cache_drops_its_oldest_commits_past_the_cap() {
    let root = tempfile::tempdir().unwrap();
    let age = |rev: &str, seconds: u64| {
        let dir = root.path().join("qa-org/synthetic").join(rev);
        std::fs::create_dir_all(&dir).unwrap();
        let file = std::fs::File::create(dir.join("README.md")).unwrap();
        file.set_len(1000).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
            .unwrap();
        dir
    };
    let (old, mid, new) = (age("old", 10), age("mid", 20), age("new", 30));
    card::prune(root.path(), 3000);
    assert!(old.exists() && mid.exists() && new.exists());
    card::prune(root.path(), 2500);
    assert!(!old.exists() && mid.exists() && new.exists());
    card::prune(root.path(), 0);
    assert!(!root.path().join("qa-org").exists());
    assert!(root.path().exists());
}

type Calls = Arc<Mutex<Vec<(String, String, Value)>>>;

/// The model service as `noevia-model add` asks it.
async fn service(existing: bool, fits_under: u64) -> (add::Service, Calls) {
    let calls = Calls::default();
    let log = calls.clone();
    let app = Router::new().fallback(move |method: Method, uri: Uri, body: String| {
        let log = log.clone();
        async move {
            let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let path = uri.path().to_owned();
            log.lock()
                .unwrap()
                .push((method.to_string(), path.clone(), body.clone()));
            let build = |file: &str, quant: &str, gb: u64| {
                json!({"files":[{"path":file}],"quant":quant,"bytes":gb * GB,"shardBase":file,"shards":null})
            };
            let answer = match path.as_str() {
                "/api/v1/search/repo" => json!({"groups":[
                    build("m-Q4_K_M.gguf", "Q4_K_M", 9),
                    build("m-Q8_0.gguf", "Q8_0", 28),
                    {"files":[{"path":"mmproj-m.gguf"}],"projector":true,"bytes":GB},
                ]}),
                "/api/v1/plan" => {
                    let fits = body["file"] == "m-Q4_K_M.gguf" && 9 < fits_under
                        || body["file"] == "m-Q8_0.gguf" && 28 < fits_under;
                    json!({"file":body["file"],"mode":body["mode"],"fits":fits})
                }
                "/api/v1/sections/m-Q4_K_M" => json!({"exists":existing}),
                "/api/v1/downloads" if method == Method::POST => {
                    json!({"queued":["m-Q4_K_M.gguf"]})
                }
                "/api/v1/downloads" => json!({"jobs":[
                    {"repo":QUANT,"filename":"m-Q4_K_M/m-Q4_K_M.gguf","status":"done"}]}),
                "/api/v1/sections/m-Q4_K_M/safe-defaults" => {
                    json!({"placement":{"applied":true}})
                }
                _ => return StatusCode::NOT_FOUND.into_response(),
            };
            answer.to_string().into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut service = add::Service::new(&base, "synthetic-token").unwrap();
    service.poll = std::time::Duration::from_millis(5);
    (service, calls)
}

async fn run_add(line: &str, existing: bool, fits_under: u64) -> (i32, Vec<Value>, Vec<String>) {
    let (service, calls) = service(existing, fits_under).await;
    // A single file is asked for by path; the shard field is only for split builds.
    let singles = calls.clone();
    let args: Vec<String> = line.split(' ').map(str::to_owned).collect();
    let mut said = Vec::new();
    let code = add::add(&service, &add::parse(&args).unwrap(), |v| said.push(v))
        .await
        .unwrap();
    for (method, path, body) in singles.lock().unwrap().iter() {
        if method == "POST" && path == "/api/v1/downloads" {
            assert_eq!(body["path"], "m-Q4_K_M.gguf");
            assert!(body.get("shardBase").is_none(), "{body}");
        }
    }
    let writes = calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(method, path, _)| method != "GET" && path != "/api/v1/plan")
        .map(|(_, path, _)| path.clone())
        .collect();
    (code, said, writes)
}

#[tokio::test]
async fn noevia_model_add_plans_by_default_applies_only_when_told_and_never_promotes() {
    let add_line = format!("add {QUANT} --mode single-gpu");
    // The largest build that fits is taken; the dry run writes nothing.
    let (code, said, writes) = run_add(&add_line, false, 20).await;
    assert_eq!(code, 0);
    assert!(writes.is_empty(), "{writes:?}");
    assert_eq!(said[0]["file"], "m-Q8_0.gguf");
    assert_eq!(said[1]["file"], "m-Q4_K_M.gguf");
    assert_eq!(said.last().unwrap()["applied"], false);

    let apply = format!("{add_line} --apply");
    let (code, said, writes) = run_add(&apply, false, 20).await;
    assert_eq!(code, 0);
    assert_eq!(
        writes,
        [
            "/api/v1/downloads",
            "/api/v1/sections/m-Q4_K_M/safe-defaults"
        ]
    );
    let last = said.last().unwrap();
    assert_eq!(
        (&last["applied"], &last["promoted"]),
        (&json!(true), &json!(false))
    );

    // Run again: the settings are there, so nothing is written.
    let (code, _, writes) = run_add(&apply, true, 20).await;
    assert_eq!((code, writes.len()), (0, 0));

    // Nothing fits: exit 2, nothing written.
    let (code, _, writes) = run_add(&apply, false, 5).await;
    assert_eq!((code, writes.len()), (2, 0));
}
