#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
//! sbstndalton/noevia#2372 (core #1198): the front logs one class-only line when it forwards an
//! explicit Retry on the Files and File routes.
mod support;
use bytes::Bytes;
use http_body_util::Full;
use server_diary::{Request, Route};
use std::sync::{Arc, Mutex};
use support::*;

async fn lines_for(route: Route, method: &str, target: &str, retry: bool) -> (Vec<String>, String) {
    let stub = Stub::start(|_, _| Out::json(200, "{}")).await;
    let world = World::new(&[]);
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&seen);
    let d =
        diary(&stub, TENANT_KEY).with_log(move |line| sink.lock().unwrap().push(line.to_owned()));
    d.serve_proxy(
        route,
        world.ctx(ADMIN, true),
        Request {
            method: method.into(),
            target: target.into(),
            content_length: None,
        },
        Full::new(Bytes::from_static(b"{}")),
        retry,
    )
    .await;
    let lines = seen.lock().unwrap().clone();
    (lines, stub.addr.to_string())
}

#[tokio::test]
async fn an_explicit_retry_on_files_and_file_is_logged_with_class_only() {
    for (route, method, target, shown) in [
        (
            Route::Files,
            "GET",
            "/api/diary/files?path=private/notes.md",
            "/api/diary/files",
        ),
        (Route::File, "POST", "/api/diary/file", "/api/diary/file"),
    ] {
        let (lines, base) = lines_for(route, method, target, true).await;
        assert_eq!(
            lines,
            vec![format!(
                "[diary] forwarding X-Cowork-Storage-Retry: 1 ({method} {shown}, user {ADMIN})"
            )]
        );
        let line = &lines[0];
        for banned in [
            "private",
            "notes.md",
            SECRET,
            BEARER,
            TENANT_KEY,
            "cloud.example",
            base.as_str(),
        ] {
            assert!(!line.contains(banned), "the line must not carry {banned}");
        }
    }
}

#[tokio::test]
async fn no_line_without_an_explicit_retry_or_on_other_routes() {
    let (lines, _) = lines_for(Route::Files, "GET", "/api/diary/files", false).await;
    assert!(lines.is_empty());
    let (lines, _) = lines_for(
        Route::WorkspaceTrash,
        "GET",
        "/api/diary/workspace-trash",
        true,
    )
    .await;
    assert!(lines.is_empty());
}
