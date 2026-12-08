//! The quota hub read over real HTTP: the front and a scripted hub. No real hub or token.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
#[path = "mcp_support/mod.rs"]
mod support;
use serde_json::json;
use std::time::Duration;
use support::*;

const ROUTE: &str = "/api/admin/quota-hub";
const TOKEN: &str = "synthetic-hub-token-0123456789";

fn answering(r: &Seen) -> (Duration, String) {
    match r.path.as_str() {
        "/v1/quota" => reply(
            "200 OK",
            &json!({"ok": true, "at": "2026-01-01T00:00:00Z", "mode": "enforce",
                "thresholds": {"soft": 0.78, "stop": 0.97},
                "local_slot": {"target": "internal-slot", "idle": true},
                "providers": [{"provider": "synthetic", "pool": "internal-pool", "state": "OK",
                    "reason": "headroom", "used_pct": null}]})
            .to_string(),
        ),
        _ => reply("404 Not Found", r#"{"ok":false}"#),
    }
}

fn broken(_: &Seen) -> (Duration, String) {
    reply(
        "500 Internal Server Error",
        r#"{"ok":false,"error":"engine_error"}"#,
    )
}

async fn front_with(dir: &std::path::Path, url: String) -> Front {
    let token = dir.join("quota-hub-token");
    std::fs::write(&token, format!("{TOKEN}\n")).unwrap();
    let env = [
        ("NOEVIA_QUOTA_HUB_URL", url),
        ("NOEVIA_QUOTA_HUB_TOKEN_FILE", token.display().to_string()),
    ];
    front_env(dir, true, &env).await
}

#[tokio::test]
async fn an_administrator_reads_the_hub_once_and_never_sees_its_token() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let hub = upstream().await;
    hub.set(answering);
    let front = front_with(dir.path(), hub.base()).await;

    let (status, body) = get(front.addr, ROUTE, MEMBER).await;
    assert_eq!(status, 403, "{body}");
    assert!(hub.seen().is_empty(), "a member must not cause a request");

    let (status, body) = get(front.addr, ROUTE, ADMIN).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["available"], true, "{body}");
    assert_eq!(body["providers"][0]["state"], "OK");
    assert!(body["providers"][0]["used_pct"].is_null());
    let text = body.to_string();
    assert!(
        !text.contains(TOKEN) && !text.contains("internal"),
        "{text}"
    );

    // Within 30 seconds the same answer, without asking again.
    let again = get(front.addr, ROUTE, ADMIN).await.1;
    assert_eq!(again, body);
    let seen = hub.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].header("authorization"),
        Some(format!("bearer {TOKEN}"))
    );
}

#[tokio::test]
async fn a_failing_hub_is_unavailable_and_is_not_retried() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let hub = upstream().await;
    hub.set(broken);
    let front = front_with(dir.path(), hub.base()).await;
    for _ in 0..2 {
        let (status, body) = get(front.addr, ROUTE, ADMIN).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["available"], false, "{body}");
        assert_eq!(body["error"], "hub_error");
        assert!(body.get("providers").is_none());
    }
    assert_eq!(hub.seen().len(), 1);
}

#[tokio::test]
async fn without_the_settings_there_is_no_hub() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let front = front_env(dir.path(), true, &[]).await;
    assert_eq!(get(front.addr, ROUTE, ADMIN).await.0, 404);
    assert_eq!(get(front.addr, ROUTE, MEMBER).await.0, 403);
}
