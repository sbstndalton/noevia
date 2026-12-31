//! HTTP handler for `POST /api/draw/blocks` (Part 7 server side).
//!
//! Order of checks:
//! 1. Feature switch [`draw_blocks::SWITCH`]: when OFF, return `404` for every method.
//! 2. Browser session gate (`identity::gate_blocking`): `401` signed out, `403` invalid CSRF token,
//!    `403` `browser_session_required`.
//! 3. `try_new` allow-list (`app.config.try_new.has(&user)`): when not enrolled, return `404`.
//! 4. Method check: anything except `POST` returns `405`.
//! 5. Per-user rate limit (`12/min`): `429 {"ok":false,"reason":"rate-limited","drawing":null}`.
//! 6. Body read capped at `16 KiB` (`413` when oversized) and strict JSON validation (unknown
//!    fields rejected; non-empty `spaceId` is MANDATORY because browsers strip `#/diary` from
//!    `Referer` headers).
//! 7. Diary provenance refusal BEFORE empty check, cache lookup, or model call (and again right
//!    before cache write).
//! 8. Cache hit / `tokio::sync::watch` in-flight coalescing / single-slot non-evicting generation
//!    (`?autoload=false`, gate `Lane::Background` headers) sharing one total deadline.

use crate::draw_blocks::{self, DrawMode, FailReason, InflightClaim, Provenance};
use crate::{identity, reply, App};
use axum::{
    body::Body,
    http::{Method, Request, Response, StatusCode},
    response::IntoResponse,
};
use reqwest::header::{HeaderName, HeaderValue};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const RATE_LIMITED_BODY: &str = r#"{"ok":false,"reason":"rate-limited","drawing":null}"#;
const ALLOWED_BODY_KEYS: &[&str] = &[
    "words",
    "mode",
    "spaceId",
    "projectId",
    "chatId",
    "isDiary",
    "diaryJournal",
];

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
    space_id: String,
    project_id: Option<String>,
    chat_id: Option<String>,
    is_diary: bool,
    diary_journal: bool,
}

fn parse_request_body(bytes: &[u8]) -> Result<ParsedRequest, &'static str> {
    let val: Value = serde_json::from_slice(bytes).map_err(|_| "Invalid request")?;
    let obj = val.as_object().ok_or("Invalid request")?;
    if !obj.keys().all(|k| ALLOWED_BODY_KEYS.contains(&k.as_str())) {
        return Err("unexpected field");
    }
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
    let space_id = obj
        .get("spaceId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("spaceId required")?
        .to_owned();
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

fn collect_headers(parts: &axum::http::request::Parts) -> (Vec<String>, bool, Vec<String>) {
    let mut header_spaces = Vec::new();
    let mut invalid_space_utf8 = false;
    for val in parts.headers.get_all("x-noevia-space") {
        match std::str::from_utf8(val.as_bytes()) {
            Ok(s) => header_spaces.push(s.to_owned()),
            Err(_) => invalid_space_utf8 = true,
        }
    }
    let referers = parts
        .headers
        .get_all("referer")
        .iter()
        .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
        .collect();
    (header_spaces, invalid_space_utf8, referers)
}

fn background_lane_headers(app: &App) -> Vec<(HeaderName, HeaderValue)> {
    let ticket = format!("draw-{}", identity::now_ms());
    if let Some(gate) = app.config.maint.gate.as_ref() {
        return gate
            .background_lane_headers(&ticket)
            .into_iter()
            .map(|(k, v)| (HeaderName::from_static(k), v))
            .collect();
    }
    vec![(
        HeaderName::from_static("x-noevia-class"),
        HeaderValue::from_static("background"),
    )]
}

async fn check_diary_blocking(
    user: &str,
    parsed: &ParsedRequest,
    header_spaces: &[String],
    header_space_invalid_utf8: bool,
    referers: &[String],
    data_dir: &Option<std::path::PathBuf>,
) -> bool {
    let user_c = user.to_owned();
    let space_c = parsed.space_id.clone();
    let project_c = parsed.project_id.clone();
    let chat_c = parsed.chat_id.clone();
    let h_spaces_c = header_spaces.to_vec();
    let refs_c = referers.to_vec();
    let dir_c = data_dir.clone();
    let is_diary = parsed.is_diary;
    let diary_journal = parsed.diary_journal;
    tokio::task::spawn_blocking(move || {
        let prov = Provenance {
            is_diary,
            diary_journal,
            space_id: Some(space_c.as_str()),
            project_id: project_c.as_deref(),
            header_spaces: &h_spaces_c,
            header_space_invalid_utf8,
            referers: &refs_c,
            chat_id: chat_c.as_deref(),
            data_dir: dir_c.as_deref(),
            user_id: &user_c,
        };
        draw_blocks::is_diary_provenance(&prov)
    })
    .await
    .unwrap_or(true)
}

/// Serves `POST /api/draw/blocks` (and 404/401/403/405 for disabled, unauthorized, or wrong methods).
pub async fn serve(app: &Arc<App>, req: Request<Body>, path: String) -> Response<Body> {
    serve_with_timeout(app, req, path, None).await
}

/// Serves `POST /api/draw/blocks` with an optional total deadline override (used by integration tests).
pub async fn serve_with_timeout(
    app: &Arc<App>,
    req: Request<Body>,
    path: String,
    timeout_override: Option<Duration>,
) -> Response<Body> {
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
        Ok(Ok(b)) if b.over => {
            return reply::error(StatusCode::PAYLOAD_TOO_LARGE, "request too large", true);
        }
        Ok(Ok(b)) => b.bytes,
        _ => return reply::error(StatusCode::BAD_REQUEST, "Invalid request", true),
    };

    let parsed = match parse_request_body(&bytes) {
        Ok(req) => req,
        Err(msg) => return reply::error(StatusCode::BAD_REQUEST, msg, true),
    };

    let (header_spaces, invalid_space_utf8, referers) = collect_headers(&parts);
    let data_dir = app.config.data_dir.clone();
    if check_diary_blocking(
        &user,
        &parsed,
        &header_spaces,
        invalid_space_utf8,
        &referers,
        &data_dir,
    )
    .await
    {
        return fail_open(FailReason::Diary);
    }

    let trimmed_words = parsed.words.trim();
    if trimmed_words.is_empty() {
        return fail_open(FailReason::Empty);
    }

    // Fast-path cache hit.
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

    let Some(router) = app.config.maint.router.as_ref() else {
        return fail_open(FailReason::NoModel);
    };

    // Single deadline shared across coalescing wait, semaphore wait, discovery, and generation.
    let total_timeout = timeout_override.unwrap_or_else(|| parsed.mode.default_timeout());
    let deadline = tokio::time::Instant::now() + total_timeout;
    let remaining = || deadline.saturating_duration_since(tokio::time::Instant::now());
    let key_hex = draw_blocks::cache_key_hex(parsed.mode, trimmed_words);

    let mut leader_guard = match draw_blocks::claim_inflight(&user, &key_hex) {
        InflightClaim::Follower(mut rx) => {
            let wait_res = tokio::time::timeout(remaining(), async {
                loop {
                    if let Some(outcome) = rx.borrow().clone() {
                        return outcome;
                    }
                    if rx.changed().await.is_err() {
                        return Err(FailReason::Error);
                    }
                }
            })
            .await;
            return match wait_res {
                Ok(Ok(gen)) => success_body(parsed.mode, true, &gen.model, &gen.drawing),
                Ok(Err(reason)) => fail_open(reason),
                Err(_) => fail_open(FailReason::Timeout),
            };
        }
        InflightClaim::Leader(guard) => guard,
    };

    let Ok(_permit) =
        tokio::time::timeout(remaining(), draw_blocks::concurrency_semaphore().acquire())
            .await
            .map_err(|_| FailReason::Timeout)
            .and_then(|r| r.map_err(|_| FailReason::Error))
    else {
        leader_guard.finish(Err(FailReason::Timeout));
        return fail_open(FailReason::Timeout);
    };

    // Re-check cache once holding the slot.
    if let Some(dir) = data_dir.clone() {
        let user_c = user.clone();
        let words_c = trimmed_words.to_owned();
        let mode = parsed.mode;
        if let Ok(Some(hit)) = tokio::task::spawn_blocking(move || {
            draw_blocks::cache_get(&dir, &user_c, mode, &words_c)
        })
        .await
        {
            let gen = draw_blocks::GeneratedDrawing {
                model: hit.model.clone(),
                drawing: hit.drawing.clone(),
            };
            leader_guard.finish(Ok(gen));
            return success_body(parsed.mode, true, &hit.model, &hit.drawing);
        }
    }

    // Hold the interactive guard ONLY while holding the drawing permit so waiting, duplicate,
    // or refused requests never bump `inflight` or disturb a running drawing.
    let _interactive_guard = app.agents.as_ref().map(|svc| svc.interactive_guard());
    let preferred = app.config.maint.last_loaded();
    let lane_headers = background_lane_headers(app);
    let engine = draw_blocks::DrawEngine {
        router,
        library: &app.config.model_library,
        preferred_novie_model: preferred.as_deref(),
        lane_headers: &lane_headers,
        agents: app.agents.as_ref(),
    };
    let outcome =
        draw_blocks::generate_drawing(&engine, parsed.mode, trimmed_words, deadline).await;

    match outcome {
        Ok(gen) => {
            if check_diary_blocking(
                &user,
                &parsed,
                &header_spaces,
                invalid_space_utf8,
                &referers,
                &data_dir,
            )
            .await
            {
                leader_guard.finish(Err(FailReason::Diary));
                return fail_open(FailReason::Diary);
            }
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
            leader_guard.finish(Ok(gen.clone()));
            success_body(parsed.mode, false, &gen.model, &gen.drawing)
        }
        Err(reason) => {
            leader_guard.finish(Err(reason));
            fail_open(reason)
        }
    }
}
