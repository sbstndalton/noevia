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
    http::{header, StatusCode, Uri},
    response::IntoResponse,
    Router,
};
use noevia_model_manager::{
    card::{CardError, Cards, MAX_INFO_BYTES},
    engine_facts::{EngineFacts, GpuFact},
    host::{HostPoint, HostResponse},
    placement::{self, Machine, Request},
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
