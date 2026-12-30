//! HTTP handler for `POST /api/draw/blocks` (Part 7 server side).
//!
//! Order of checks:
//! 1. Feature switch [`draw_blocks::SWITCH`]: when OFF, return `404` for every method.
//! 2. Browser session gate (`identity::gate_blocking`): `401` signed out, `403` invalid CSRF token,
//!    `403` `browser_session_required`.
//! 3. `try_new` allow-list (`app.config.try_new.has(&user)`): when not enrolled, return `404`.
//! 4. Method check: anything except `POST` returns `405`.
//! 5. Per-user rate limit (`12/min`): `429 {"ok":false,"reason":"rate-limited","drawing":null}`.
//! 6. Body read capped at `16 KiB` and JSON field validation.
//! 7. Diary provenance refusal BEFORE any cache lookup or model call.
//! 8. Per-user cache hit -> return immediately (`cached: true`).
//! 9. Local inference call with strict timeout + validation -> cache on success only -> return.

use crate::draw_blocks::{self, DrawMode, FailReason, Provenance};
use crate::{identity, reply, App};
use axum::{
    body::Body,
    http::{Method, Request, Response, StatusCode},
    response::IntoResponse,
};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const RATE_LIMITED_BODY: &str = r#"{"ok":false,"reason":"rate-limited","drawing":null}"#;

fn fail_open(reason: FailReason) -> Response<Body> {
    let body = json!({
        "ok": false,
        "reason": reason.as_str(),
        "drawing": Value::Null
    });
    reply::json_text(StatusCode::OK, body.to_string(), true)
}

fn success_body(mode: DrawMode, cached: bool, model: &str, drawing: &Value) -> Response<Body> {
    let body = json!({
        "ok": true,
        "mode": mode.as_str(),
        "cached": cached,
        "model": model,
        "drawing": drawing
    });
    reply::json_text(StatusCode::OK, body.to_string(), true)
}

#[derive(Debug)]
struct ParsedRequest {
    words: String,
    mode: DrawMode,
    space_id: Option<String>,
    project_id: Option<String>,
    chat_id: Option<String>,
    is_diary: bool,
    diary_journal: bool,
}

fn parse_request_body(bytes: &[u8]) -> Result<ParsedRequest, &'static str> {
    let val: Value = serde_json::from_slice(bytes).map_err(|_| "Invalid request")?;
    let obj = val.as_object().ok_or("Invalid request")?;
    let words = obj
        .get("words")
        .and_then(Value::as_str)
        .ok_or("words required")?
        .to_owned();
    let mode = match obj.get("mode") {
        None | Some(Value::Null) => DrawMode::Tiny,
        Some(Value::String(s)) if s == "tiny" => DrawMode::Tiny,
        Some(Value::String(s)) if s == "novie" => DrawMode::Novie,
        _ => return Err("invalid mode"),
    };
    let space_id = match obj.get("spaceId") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        _ => return Err("invalid spaceId"),
    };
    let project_id = match obj.get("projectId") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        _ => return Err("invalid projectId"),
    };
    let chat_id = match obj.get("chatId") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        _ => return Err("invalid chatId"),
    };
    let is_diary = match obj.get("isDiary") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        _ => return Err("invalid isDiary"),
    };
    let diary_journal = match obj.get("diaryJournal") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        _ => return Err("invalid diaryJournal"),
    };
    Ok(ParsedRequest {
        words,
        mode,
        space_id,
        project_id,
        chat_id,
        is_diary,
        diary_journal,
    })
}

fn inference_base_url(app: &App) -> Option<String> {
    app.config
        .maint
        .gate
        .as_ref()
        .map(|g| g.base().to_owned())
        .or_else(|| app.config.maint.router.as_ref().map(|r| r.base().to_owned()))
}

fn request_timeout() -> Duration {
    draw_blocks::DEFAULT_TIMEOUT
}

fn header_str<'a>(parts: &'a axum::http::request::Parts, name: &str) -> Option<&'a str> {
    parts.headers.get(name).and_then(|v| v.to_str().ok())
}

/// Serves `POST /api/draw/blocks` (and 404/401/403/405 for disabled, unauthorized, or wrong methods).
pub async fn serve(app: &Arc<App>, req: Request<Body>, path: String) -> Response<Body> {
    if !app.config.draw_blocks {
        return reply::error(StatusCode::NOT_FOUND, "not found", true);
    }

    let (parts, body) = req.into_parts();
    let creds = identity::creds_of(&parts);
    let layer = Arc::clone(&app.identity);
    let now = identity::now_ms();
    let gate_path = path.clone();
    let authn =
        match tokio::task::spawn_blocking(move || layer.gate_blocking(&creds, &gate_path, now))
            .await
        {
            Ok(Ok(id)) => id,
            Ok(Err(rejection)) => return rejection.into_response(),
            Err(_) => return identity::Rejection::Unavailable.into_response(),
        };

    let user = authn.user.id.clone();
    if !app.config.try_new.has(&user) {
        return reply::error(StatusCode::NOT_FOUND, "not found", true);
    }

    if parts.method != Method::POST {
        return reply::error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed", true);
    }

    let limited = app
        .llm_rate
        .lock()
        .map(|mut r| {
            r.limited(
                &format!("draw-blocks:{user}"),
                draw_blocks::RATE_LIMIT,
                draw_blocks::RATE_WINDOW_MS,
                identity::now_ms(),
            )
        })
        .unwrap_or(false);
    if limited {
        return reply::json_text(
            StatusCode::TOO_MANY_REQUESTS,
            RATE_LIMITED_BODY.to_owned(),
            true,
        );
    }

    let bytes = match tokio::time::timeout(
        Duration::from_secs(10),
        crate::account_routes::read_body(body, draw_blocks::MAX_BODY_BYTES),
    )
    .await
    {
        Ok(Ok(b)) if !b.over => b.bytes,
        _ => return reply::error(StatusCode::BAD_REQUEST, "Invalid request", true),
    };

    let parsed = match parse_request_body(&bytes) {
        Ok(req) => req,
        Err(msg) => return reply::error(StatusCode::BAD_REQUEST, msg, true),
    };

    // Diary provenance refusal happens BEFORE empty check, cache lookup, or model call.
    let header_space = header_str(&parts, "x-noevia-space").map(str::to_owned);
    let referer = header_str(&parts, "referer").map(str::to_owned);
    let data_dir = app.config.data_dir.clone();
    let diary_hit = {
        let user_c = user.clone();
        let space_c = parsed.space_id.clone();
        let project_c = parsed.project_id.clone();
        let chat_c = parsed.chat_id.clone();
        let h_space_c = header_space.clone();
        let ref_c = referer.clone();
        let dir_c = data_dir.clone();
        let is_diary = parsed.is_diary;
        let diary_journal = parsed.diary_journal;
        tokio::task::spawn_blocking(move || {
            let prov = Provenance {
                is_diary,
                diary_journal,
                space_id: space_c.as_deref(),
                project_id: project_c.as_deref(),
                header_space: h_space_c.as_deref(),
                referer: ref_c.as_deref(),
                chat_id: chat_c.as_deref(),
                data_dir: dir_c.as_deref(),
                user_id: &user_c,
            };
            draw_blocks::is_diary_provenance(&prov)
        })
        .await
        .unwrap_or(true)
    };
    if diary_hit {
        return fail_open(FailReason::Diary);
    }

    let trimmed_words = parsed.words.trim();
    if trimmed_words.is_empty() {
        return fail_open(FailReason::Empty);
    }

    // Cache lookup (blocking I/O on spawn_blocking).
    if let Some(dir) = data_dir.clone() {
        let user_c = user.clone();
        let words_c = trimmed_words.to_owned();
        let mode = parsed.mode;
        if let Ok(Some(hit)) = tokio::task::spawn_blocking(move || {
            draw_blocks::cache_get(&dir, &user_c, mode, &words_c)
        })
        .await
        {
            return success_body(parsed.mode, true, &hit.model, &hit.drawing);
        }
    }

    let Some(base_url) = inference_base_url(app) else {
        return fail_open(FailReason::NoModel);
    };

    match draw_blocks::generate_drawing(
        &base_url,
        &app.config.model_library,
        parsed.mode,
        trimmed_words,
        request_timeout(),
    )
    .await
    {
        Ok(gen) => {
            if let Some(dir) = data_dir {
                let user_c = user.clone();
                let words_c = trimmed_words.to_owned();
                let mode = parsed.mode;
                let model_c = gen.model.clone();
                let drawing_c = gen.drawing.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    draw_blocks::cache_put(&dir, &user_c, mode, &words_c, &model_c, &drawing_c);
                })
                .await;
            }
            success_body(parsed.mode, false, &gen.model, &gen.drawing)
        }
        Err(reason) => fail_open(reason),
    }
}
