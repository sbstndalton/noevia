//! `PUT /api/providers/{id}/models/{modelId}` (plan 2026-12-02 §7.5, behind `aiProviders`): one
//! model's per-row choices, `{hidden?: boolean, favourite?: boolean}`, answered with the model's
//! state after the change, `{id, hidden, favourite}`.
//!
//! - The session gate first (401, CSRF), as Node answered this path shape; then `aiProviders` off
//!   is `404 not found`.
//! - Then the row as the caller's merged view shows it: 404 without
//!   one; the default (engine) row and its `lemonade` alias are 400 (that row lives in the
//!   deployment, not in a provider file, so there is nowhere to keep its choices); a sign-in-managed
//!   row is 400; a shared row needs an administrator (403); a private row is its owner's (another
//!   account's private rows are not in the view: 404).
//! - The model id is the last path segment, `decodeURIComponent`-decoded, so an id holding `/`
//!   travels as `%2F` (a raw `/` makes another path, which is not this route); `:` may be raw or
//!   `%3A`. It must be 1-200 UTF-16 units without control characters, as the status listing keeps.
//! - The choices live on the row itself, `modelPrefs: {<model id>: {hidden?: true, favourite?:
//!   true}}`, written in one locked read-modify-write of the row's file (`shared-providers.json` or
//!   the account's `providers.json`), so a concurrent provider edit is never lost. A model with
//!   neither choice left is dropped from the map, and the map when it is empty.
//! - `GET /api/providers/status` puts both flags on each model of the row (provider_status.rs).

use crate::provider_routes::{self, edit_refusal, has_string_id, view};
use crate::provider_test_routes::{read_body, BodyError};
use crate::{identity, reply, App};
use axum::body::Body;
use axum::http::{Method, Request, Response, StatusCode};
use axum::response::IntoResponse;
use js_json::{wtf16, JValue};
use server_projects::provider_rows;
use server_projects::store::{self, StoreError};
use std::path::PathBuf;
use std::sync::Arc;

pub const ROUTE: &str = "/api/providers/{id}/models/{modelId}";
const PREFIX: &str = "/api/providers/";
/// A row keeps choices for at most this many models.
const MAX_MODELS: usize = 1000;
const MODEL_ID_MAX: usize = 200;

fn answer(status: u16, body: &JValue) -> Response<Body> {
    reply::json_text(
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        wtf16::stringify(body).unwrap_or_default(),
        true,
    )
}

fn error(status: u16, message: &str) -> Response<Body> {
    answer(
        status,
        &JValue::obj([("error", JValue::Str(message.into()))]),
    )
}

/// `(provider segment, model segment)` of `/api/providers/<one>/models/<one>`, still encoded.
fn segments(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix(PREFIX)?;
    let (provider, rest) = rest.split_once('/')?;
    let model = rest.strip_prefix("models/")?;
    (!provider.is_empty() && !model.is_empty() && !model.contains('/')).then_some((provider, model))
}

/// Whether `path` is this route's (checked before the provider registry's own routes).
pub fn owns(path: &str) -> bool {
    segments(path).is_some()
}

/// A model id as the status listing keeps one.
fn valid_model_id(id: &str) -> bool {
    !id.is_empty()
        && wtf16::len(id) <= MODEL_ID_MAX
        && !id.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f)
}

/// The two choices a body asks for: `None` keeps the stored one.
#[derive(Clone, Copy)]
struct Change {
    hidden: Option<bool>,
    favourite: Option<bool>,
}

fn parse_change(body: &JValue) -> Result<Change, &'static str> {
    let flag = |key: &str| match body.get(key) {
        JValue::Undefined => Ok(None),
        JValue::Bool(b) => Ok(Some(*b)),
        _ => Err(()),
    };
    let hidden = flag("hidden").map_err(|()| "hidden must be a boolean")?;
    let favourite = flag("favourite").map_err(|()| "favourite must be a boolean")?;
    Ok(Change { hidden, favourite })
}

enum Outcome {
    Done { hidden: bool, favourite: bool },
    Refused(u16, &'static str),
}

/// The change as one step inside the file's lock: `(outcome, whether the file changes)`.
fn apply(
    rows: &mut [JValue],
    id: &str,
    model: &str,
    change: Change,
    who_admin: bool,
    from_shared_file: bool,
) -> (Outcome, bool) {
    // The first row with this id the view shows (a private file's shared-flagged rows are not in it).
    let Some(row) = rows
        .iter_mut()
        .find(|r| has_string_id(r, id) && (from_shared_file || !r.get("shared").truthy()))
    else {
        return (Outcome::Refused(404, "no such provider"), false);
    };
    if let Some((status, message)) = edit_refusal(row, who_admin, from_shared_file) {
        return (Outcome::Refused(status, message), false);
    }
    let JValue::Obj(items) = row else {
        return (Outcome::Refused(404, "no such provider"), false);
    };
    let mut prefs = match items.iter().find(|(k, _)| k == "modelPrefs") {
        Some((_, JValue::Obj(p))) => p.clone(),
        _ => Vec::new(),
    };
    let current = prefs
        .iter()
        .find(|(k, _)| k == model)
        .map(|(_, v)| v.clone())
        .unwrap_or(JValue::Undefined);
    let was = |key: &str| matches!(current.get(key), JValue::Bool(true));
    let hidden = change.hidden.unwrap_or_else(|| was("hidden"));
    let favourite = change.favourite.unwrap_or_else(|| was("favourite"));
    let before = (was("hidden"), was("favourite"));
    if before == (hidden, favourite) {
        return (Outcome::Done { hidden, favourite }, false);
    }
    let known = prefs.iter().any(|(k, _)| k == model);
    if !known && prefs.len() >= MAX_MODELS {
        return (
            Outcome::Refused(400, "too many models with choices on this provider"),
            false,
        );
    }
    let mut entry: Vec<(String, JValue)> = Vec::new();
    if hidden {
        entry.push(("hidden".into(), JValue::Bool(true)));
    }
    if favourite {
        entry.push(("favourite".into(), JValue::Bool(true)));
    }
    if entry.is_empty() {
        prefs.retain(|(k, _)| k != model);
    } else if known {
        for (k, v) in &mut prefs {
            if k == model {
                *v = JValue::Obj(entry.clone());
            }
        }
    } else {
        prefs.push((model.to_owned(), JValue::Obj(entry)));
    }
    if prefs.is_empty() {
        items.retain(|(k, _)| k != "modelPrefs");
    } else {
        wtf16::set(items, "modelPrefs", JValue::Obj(prefs));
    }
    (Outcome::Done { hidden, favourite }, true)
}

fn store_failed(e: &StoreError) -> Response<Body> {
    match e {
        StoreError::Busy => error(503, "The project store is busy. Try again shortly."),
        StoreError::Gone => error(
            503,
            "Your account is still being set up; try again in a moment.",
        ),
        StoreError::Corrupt | StoreError::Unsupported => {
            error(500, "providers.json is damaged; nothing was changed.")
        }
        _ => error(500, "Internal error"),
    }
}

pub async fn serve(app: &Arc<App>, req: Request<Body>, path: String) -> Response<Body> {
    let Some((provider_seg, model_seg)) = segments(&path) else {
        return error(404, "not found");
    };
    let (provider_seg, model_seg) = (provider_seg.to_owned(), model_seg.to_owned());
    let Some(data_dir) = app.config.data_dir.clone() else {
        return identity::Rejection::Unavailable.into_response();
    };
    let method = req.method().clone();
    let (parts, body) = req.into_parts();
    let creds = identity::creds_of(&parts);
    let layer = Arc::clone(&app.identity);
    let now = identity::now_ms();
    let gate_path = path.clone();
    let id = match tokio::task::spawn_blocking(move || layer.gate_blocking(&creds, &gate_path, now))
        .await
    {
        Ok(Ok(id)) => id,
        Ok(Err(rejection)) => return rejection.into_response(),
        Err(_) => return identity::Rejection::Unavailable.into_response(),
    };
    // After the session gate, as Node answered this path shape (residual grid): 401 and the CSRF
    // refusal first, then 404 while the flag is off.
    if !app.config.ai_providers {
        return error(404, "not found");
    }
    if method != Method::PUT {
        let mut res = error(405, "Method not allowed");
        res.headers_mut().insert(
            axum::http::header::ALLOW,
            axum::http::HeaderValue::from_static("PUT"),
        );
        return res;
    }
    let user = id.user.id.clone();
    let admin = id.user.role == server_auth::Role::Admin;
    let Some(provider) = crate::provider_models_routes::decode_component(&provider_seg) else {
        return error(400, "no such provider");
    };
    let Some(model) = crate::provider_models_routes::decode_component(&model_seg) else {
        return error(400, "invalid model id");
    };
    if !valid_model_id(&model) {
        return error(400, "invalid model id");
    }
    let dep = provider_routes::deployment();
    if provider == dep.id || provider == "lemonade" {
        return error(400, "the default provider cannot be edited");
    }
    // The refusals that come before the body is read, from the caller's view.
    let (d, u, p) = (data_dir.clone(), user.clone(), provider.clone());
    let found = tokio::task::spawn_blocking(move || {
        let keys = crate::provider_deployment::load_keys(&d);
        view(&d, &u, keys.as_ref(), &provider_routes::deployment())
            .into_iter()
            .find(|r| has_string_id(&r.raw, &p))
            .map(|r| (provider_routes::is_shared(&r), r))
    })
    .await;
    let Ok(found) = found else {
        return error(500, "Internal error");
    };
    let Some((shared, row)) = found else {
        return error(404, "no such provider");
    };
    // The file the row lives in: a row the view shows as shared is in `shared-providers.json`
    // (the view drops a private file's shared-flagged rows).
    let from_shared_file = shared;
    if let Some((status, message)) = edit_refusal(&row.raw, admin, from_shared_file) {
        return error(status, message);
    }
    let bytes = match read_body(body).await {
        Ok(b) => b,
        Err(BodyError::TooLarge) => return error(413, "Request exceeds size limit"),
        Err(BodyError::Failed) => return error(400, "invalid JSON"),
    };
    let parsed = match wtf16::parse(&String::from_utf8_lossy(&bytes)) {
        Ok(v @ JValue::Obj(_)) => v,
        Ok(_) => return error(400, "request body must be a JSON object"),
        Err(_) => return error(400, "invalid JSON"),
    };
    let change = match parse_change(&parsed) {
        Ok(c) => c,
        Err(e) => return error(400, e),
    };
    let model_for_write = model.clone();
    let work = tokio::task::spawn_blocking(move || {
        let data_dir: PathBuf = data_dir;
        let step = |rows: &mut Vec<JValue>| {
            apply(
                rows,
                &provider,
                &model_for_write,
                change,
                admin,
                from_shared_file,
            )
        };
        let switch = server_store::RustProjects::owned();
        if from_shared_file {
            provider_rows::update_shared(&data_dir, switch, step)
        } else {
            match store::user_dir(&data_dir, &user) {
                Ok(dir) => provider_rows::update_user(&dir, switch, step),
                Err(e) => Err(e),
            }
        }
    });
    // Awaited as a spawned task: a client that leaves mid-request cannot strand the write.
    match tokio::spawn(work).await {
        Ok(Ok(Ok(Outcome::Done { hidden, favourite }))) => answer(
            200,
            &JValue::obj([
                ("id", JValue::Str(model)),
                ("hidden", JValue::Bool(hidden)),
                ("favourite", JValue::Bool(favourite)),
            ]),
        ),
        Ok(Ok(Ok(Outcome::Refused(status, message)))) => error(status, message),
        Ok(Ok(Err(e))) => store_failed(&e),
        _ => error(500, "Internal error"),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn the_model_segment_is_one_encoded_segment() {
        assert_eq!(
            segments("/api/providers/p1/models/org%2Fm%3Aq4"),
            Some(("p1", "org%2Fm%3Aq4"))
        );
        assert_eq!(
            segments("/api/providers/p1/models/a:b"),
            Some(("p1", "a:b"))
        );
        assert_eq!(segments("/api/providers/p1/models/a/b"), None);
        assert_eq!(segments("/api/providers/p1/models/"), None);
        assert_eq!(segments("/api/providers/p1/models"), None);
        assert_eq!(segments("/api/providers/slots/status"), None);
        assert!(!owns("/api/providers/p1"));
    }

    #[test]
    fn choices_merge_and_an_empty_map_is_dropped() {
        let mut rows =
            vec![js_json::parse(r#"{"id":"p","label":"L","baseUrl":"http://x.test"}"#).unwrap()];
        let set = |hidden, favourite| Change { hidden, favourite };
        let (out, changed) = apply(&mut rows, "p", "a/b", set(Some(true), None), false, false);
        assert!(changed);
        assert!(matches!(
            out,
            Outcome::Done {
                hidden: true,
                favourite: false
            }
        ));
        let (out, _) = apply(&mut rows, "p", "a/b", set(None, Some(true)), false, false);
        assert!(matches!(
            out,
            Outcome::Done {
                hidden: true,
                favourite: true
            }
        ));
        assert_eq!(
            rows[0].get("modelPrefs").get("a/b").get("favourite"),
            &JValue::Bool(true)
        );
        let (_, changed) = apply(&mut rows, "p", "a/b", set(None, Some(true)), false, false);
        assert!(!changed, "no change writes nothing");
        apply(
            &mut rows,
            "p",
            "a/b",
            set(Some(false), Some(false)),
            false,
            false,
        );
        assert_eq!(rows[0].get("modelPrefs"), &JValue::Undefined);
    }

    #[test]
    fn a_shared_row_needs_an_administrator_inside_the_lock_too() {
        let mut rows = vec![js_json::parse(r#"{"id":"s","label":"L","shared":true}"#).unwrap()];
        let change = Change {
            hidden: Some(true),
            favourite: None,
        };
        let (out, changed) = apply(&mut rows, "s", "m", change, false, true);
        assert!(matches!(out, Outcome::Refused(403, _)));
        assert!(!changed);
        let (out, _) = apply(&mut rows, "s", "m", change, true, true);
        assert!(matches!(out, Outcome::Done { hidden: true, .. }));
    }
}
