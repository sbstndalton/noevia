//! Real HTTP through the native front to a scripted model management service: the engine machine on
//! `GET /api/models/hardware` and the scripted placement on `POST /api/models/plan`. Synthetic data.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod maint_support;
use maint_support::*;
use serde_json::{json, Value};
use std::sync::Arc;

const HARDWARE: &str = "/api/models/hardware";
const PLAN: &str = "/api/models/plan";

fn value(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn env(loader: u16) -> Vec<(String, String)> {
    [
        ("MODEL_MANAGER_KIND", "llamacpp".to_string()),
        ("MODEL_MANAGER_BASE_URL", "http://127.0.0.1:9/v1".into()),
        ("LLAMACPP_PRESET_PATH", "/synthetic/models.ini".into()),
        ("MODEL_LOADER_URL", format!("http://127.0.0.1:{loader}/")),
        ("MODEL_LOADER_TOKEN", "qa-loader-token".into()),
        ("INFERENCE_MEMORY_BUDGET_GIB", "24".into()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

#[tokio::test]
async fn an_administrator_reads_the_engine_machine_with_the_budget() {
    let d = tempfile::tempdir().unwrap();
    let _db = seed_database(d.path());
    let (port, seen) = engine(Arc::new(|r: &Req| match r.target.as_str() {
        "/api/v1/hardware" => Answer::Reply(
            200,
            json!({"supported": true, "devices": [{"index": 0, "vramTotalMib": 16384}]})
                .to_string(),
        ),
        _ => Answer::Reply(404, "{}".into()),
    }))
    .await;
    let (addr, stop) = start(d.path(), &env(port)).await;
    let (s, h, b) = call(addr, "GET", HARDWARE, Some(ADMIN), b"").await;
    assert_eq!(s, 200, "{b}");
    assert!(h.contains("cache-control: no-store"));
    let v = value(&b);
    assert_eq!(v["supported"], true);
    assert_eq!(v["devices"][0]["vramTotalMib"], 16384);
    assert!(v["budgetGib"].as_f64().is_some_and(|g| g > 0.0), "{b}");
    assert_eq!(
        seen.lock().unwrap()[0].headers["x-model-loader-token"],
        "qa-loader-token"
    );
    // A member is told only that discovery is not available, and the service is not asked.
    let asked = seen.lock().unwrap().len();
    let (s, _, b) = call(addr, "GET", HARDWARE, Some(MEMBER), b"").await;
    assert_eq!((s, b.as_str()), (200, r#"{"supported":false}"#));
    let (s, _, _) = call(addr, "GET", HARDWARE, None, b"").await;
    assert_eq!(s, 401);
    assert_eq!(seen.lock().unwrap().len(), asked);
    let _ = stop.send(());
}

#[tokio::test]
async fn an_unreadable_machine_stays_a_capability_answer() {
    let d = tempfile::tempdir().unwrap();
    let _db = seed_database(d.path());
    let (port, _) = engine(Arc::new(|_: &Req| Answer::Reply(500, "boom".into()))).await;
    let (addr, stop) = start(d.path(), &env(port)).await;
    let (s, _, b) = call(addr, "GET", HARDWARE, Some(ADMIN), b"").await;
    assert_eq!((s, b.as_str()), (200, r#"{"supported":false}"#));
    let _ = stop.send(());
}

#[tokio::test]
async fn a_plan_is_the_services_with_this_fronts_budget() {
    let d = tempfile::tempdir().unwrap();
    let _db = seed_database(d.path());
    let (port, seen) = engine(Arc::new(|r: &Req| {
        if value(&r.body)["file"] == "missing.gguf" {
            Answer::Reply(
                404,
                json!({"detail": "That file is not in the repository."}).to_string(),
            )
        } else {
            Answer::Reply(200, json!({"fits": true, "mode": "all-gpus"}).to_string())
        }
    }))
    .await;
    let (addr, stop) = start(d.path(), &env(port)).await;
    let body = br#"{"repo":"qa-org/synthetic-9b-GGUF","file":"m-Q4_K_M.gguf","mode":"all-gpus","budgetGib":9999}"#;
    let (s, h, b) = call(addr, "POST", PLAN, Some(ADMIN), body).await;
    assert_eq!(s, 200, "{b}");
    assert!(h.contains("cache-control: no-store"));
    assert_eq!(value(&b)["fits"], true);
    {
        let seen = seen.lock().unwrap();
        assert_eq!(
            (seen[0].method.as_str(), seen[0].target.as_str()),
            ("POST", "/api/v1/plan")
        );
        let sent = value(&seen[0].body);
        assert_eq!(sent["mode"], "all-gpus");
        assert!(sent["budgetGib"].as_f64().is_some_and(|g| g < 9999.0));
    }
    let (s, _, b) = call(
        addr,
        "POST",
        PLAN,
        Some(ADMIN),
        br#"{"file":"missing.gguf"}"#,
    )
    .await;
    assert_eq!(
        (s, value(&b)["error"].clone()),
        (404, "That file is not in the repository.".into())
    );
    let asked = seen.lock().unwrap().len();
    let (s, _, _) = call(addr, "POST", PLAN, Some(MEMBER), body).await;
    assert_eq!(s, 403);
    let (s, _, _) = call(addr, "POST", PLAN, None, body).await;
    assert_eq!(s, 401);
    let (s, _, _) = call(addr, "POST", PLAN, Some(ADMIN), b"[]").await;
    assert_eq!(s, 400);
    let (s, _, _) = call(addr, "POST", PLAN, Some(ADMIN), &vec![b' '; 20_000]).await;
    assert_eq!(s, 413);
    assert_eq!(seen.lock().unwrap().len(), asked);
    let _ = stop.send(());
}

#[tokio::test]
async fn a_plan_without_the_service_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let _db = seed_database(d.path());
    let (addr, stop) = start(d.path(), &[]).await;
    let (s, _, b) = call(addr, "POST", PLAN, Some(ADMIN), b"{}").await;
    assert_eq!(
        (s, b.as_str()),
        (
            404,
            r#"{"error":"Model management service is not configured"}"#
        )
    );
    let _ = stop.send(());
}
