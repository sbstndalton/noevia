//! The record of who wrote a file (server_projects::origins), for what core writes itself. Two ways are left, each only while
//! its switch is off: a tool call core sends (`NOEVIA_RUST_MCP_CALLS`), and a project file core saves
//! (`NOEVIA_RUST_PROJECT_WRITE`). Core asks `POST /v1/origins/note` before the first byte and writes nothing without a
//! `{"kept":true}`. Internal, as project_store.rs's other operations.
//!
//! - A call: `{user, server, auth, name, arguments, write}`.
//! - A file: `{user, project, file, text}`.
use crate::project_store::{authorised, Store};
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Response, StatusCode};
use axum::routing::post;
use axum::Router;
use js_json::{wtf16, JValue};

pub const PATH: &str = "/v1/origins/note";
/// As much as a text write may carry (text_write_op.rs).
const BODY_CAP: usize = 25 * 1024 * 1024 * 6 + 2 * 1024 * 1024;

pub fn route(router: Router, store: Store) -> Router {
    router.route(
        PATH,
        post(move |headers: HeaderMap, raw: Bytes| {
            let store = store.clone();
            async move { serve(&store, &headers, &raw).await }
        })
        .layer(axum::extract::DefaultBodyLimit::max(BODY_CAP)),
    )
}

async fn serve(store: &Store, headers: &HeaderMap, raw: &Bytes) -> Response<Body> {
    if !authorised(store, headers) {
        return answer(StatusCode::UNAUTHORIZED, false);
    }
    let Ok(body) = wtf16::parse(&String::from_utf8_lossy(raw)) else {
        return answer(StatusCode::BAD_REQUEST, false);
    };
    let text = |k: &str| body.get(k).as_str().map(str::to_owned);
    let Some(user) = text("user") else {
        return answer(StatusCode::BAD_REQUEST, false);
    };
    let kept = if let (Some(server), Some(auth), Some(name)) =
        (text("server"), text("auth"), text("name"))
    {
        let note = crate::mcp_call::Note {
            server,
            auth,
            name,
            arguments: body.get("arguments").clone(),
            // Only a plain no is one.
            write: body.get("write") != &JValue::Bool(false),
        };
        note.keep(Some(store.data_dir.clone()), &user).await
    } else if let (Some(project), Some(file), Some(content)) =
        (text("project"), text("file"), text("text"))
    {
        let Ok(dir) = server_projects::store::user_dir(&store.data_dir, &user) else {
            return answer(StatusCode::BAD_REQUEST, false);
        };
        crate::egress::spawn_blocking_in_context(move || {
            server_projects::origins::tool(&dir, &project, &file, Some(&content)).is_ok()
        })
        .await
        .unwrap_or(false)
    } else {
        return answer(StatusCode::BAD_REQUEST, false);
    };
    let status = if kept {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    answer(status, kept)
}

fn answer(status: StatusCode, kept: bool) -> Response<Body> {
    let mut res = Response::new(Body::from(format!("{{\"kept\":{kept}}}")));
    *res.status_mut() = status;
    res.headers_mut().insert(
        "content-type",
        axum::http::HeaderValue::from_static("application/json"),
    );
    res
}
