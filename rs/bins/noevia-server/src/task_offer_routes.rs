//! `POST /api/chat/task-offer` — Part 8 read-only, gated task offer signal.
//!
//! Hard invariants:
//! 1. Default **OFF**: gated behind `NOEVIA_TASK_OFFER` (strict bool: unset/""/`"0"` = off, `"1"` = on,
//!    anything else refuses startup) **and** `app.config.try_new.has(&authn.user.id)`. When either
//!    gate is off, the endpoint returns `404 Not Found`.
//! 2. Strictly **offers-only**: reads zero task stores, creates zero tasks, launches nothing, and
//!    never logs raw message text.
//! 3. **Diary provenance exclusion**: decided by WHERE the request came from (`isDiary`, `spaceId`,
//!    `x-noevia-space`, `referer`, and `chatId` resolution in the user's chat store / persisted
//!    Diary mark), NEVER by message content regex.

use crate::{identity, reply, App};
use autorouter::decider::{
    extract_features, rung2_score, rung3_static_fallback, rung4_default_category,
};
use autorouter::task_offer::{
    evaluate_task_offer, offer_outcome, summarize_offer_title, TaskOfferInput, TaskOfferOverride,
};
use autorouter::types::{Category, RouteRequest};
use axum::{
    body::Body,
    http::{HeaderMap, Method, Request, Response, StatusCode},
    response::IntoResponse,
};
use js_json::JValue;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

/// Strict environment flag enabling `POST /api/chat/task-offer` (`"1"` = on, absent/`"0"` = off).
pub const SWITCH: &str = "NOEVIA_TASK_OFFER";
pub const PATH: &str = "/api/chat/task-offer";
pub const BODY_LIMIT: usize = 32 * 1024;
pub const RATE_LIMIT: usize = 30;
pub const RATE_WINDOW_MS: u64 = 60_000;

const RATE_LIMITED: &str = r#"{"offer":null,"reason":"rate-limited"}"#;
const DIARY_EXCLUDED: &str = r#"{"suggestTask":false,"shouldPlan":false,"reasonCode":"diary_excluded","readOnlyPlanCeiling":true,"offer":null}"#;

#[derive(Debug, Deserialize)]
struct TaskOfferRequest {
    message: Option<Value>,
    #[serde(rename = "spaceId")]
    space_id: Option<String>,
    #[serde(rename = "chatId")]
    chat_id: Option<String>,
    #[serde(rename = "isDiary", default)]
    is_diary: bool,
    #[serde(rename = "override")]
    override_mode: Option<String>,
}

fn is_diary_marker(s: &str) -> bool {
    policy_leaves::diary_scope::is_diary_or_journal_marker(s)
}

fn referer_is_diary(headers: &HeaderMap) -> bool {
    headers
        .get(axum::http::header::REFERER)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|raw| {
            let lower = raw.to_ascii_lowercase();
            lower.contains("#/diary") || lower.contains("/diary")
        })
}

fn header_space_is_diary(headers: &HeaderMap) -> bool {
    headers
        .get("x-noevia-space")
        .and_then(|v| v.to_str().ok())
        .is_some_and(is_diary_marker)
}

fn jvalue_is_diary_marker(val: &JValue) -> bool {
    val.as_str().is_some_and(is_diary_marker)
}

fn chat_entry_is_diary(chat: &JValue) -> bool {
    jvalue_is_diary_marker(chat.get("spaceId"))
        || jvalue_is_diary_marker(chat.get("space"))
        || jvalue_is_diary_marker(chat.get("projectId"))
        || chat.get("diaryJournal").truthy()
        || chat.get("isDiary") == &JValue::Bool(true)
        || chat.get("diaryTainted") == &JValue::Bool(true)
}

fn project_is_diary(project: &JValue) -> bool {
    jvalue_is_diary_marker(project.get("id"))
        || jvalue_is_diary_marker(project.get("spaceId"))
        || jvalue_is_diary_marker(project.get("space"))
        || jvalue_is_diary_marker(project.get("name"))
        || jvalue_is_diary_marker(project.get("kind"))
        || project.get("isDiary") == &JValue::Bool(true)
        || project.get("diaryJournal").truthy()
}

fn chat_id_is_diary_in_store(app: &App, user_id: &str, chat_id: &str) -> bool {
    if policy_leaves::diary_scope::is_diary_chat_id(chat_id) || is_diary_marker(chat_id) {
        return true;
    }
    let Some(data_dir) = app.config.data_dir.as_deref() else {
        return false;
    };
    let Ok(user_dir) = server_projects::store::user_dir(data_dir, user_id) else {
        return false;
    };
    if crate::tool_runner::diary_marked(&user_dir, chat_id) {
        return true;
    }

    let free_is_diary =
        server_projects::store::read_json(&user_dir.join(server_projects::chats::FREE_CHATS_FILE))
            .ok()
            .flatten()
            .and_then(|v| match v {
                JValue::Arr(list) => Some(list),
                _ => None,
            })
            .is_some_and(|free_chats| {
                free_chats
                    .iter()
                    .find(|c| c.get("id").as_str() == Some(chat_id))
                    .is_some_and(chat_entry_is_diary)
            });
    if free_is_diary {
        return true;
    }

    if let Ok(projects) = server_projects::store::read(&user_dir) {
        let in_diary_project = projects.iter().any(|project| {
            let JValue::Arr(chats) = project.get("chats") else {
                return false;
            };
            chats
                .iter()
                .find(|c| c.get("id").as_str() == Some(chat_id))
                .is_some_and(|chat| project_is_diary(project) || chat_entry_is_diary(chat))
        });
        if in_diary_project {
            return true;
        }
    }
    false
}

fn classify_category(req: &RouteRequest) -> Category {
    if let Some((cat, _score)) = rung2_score(req) {
        return cat;
    }
    if let Some(cat) = rung3_static_fallback(req) {
        return cat;
    }
    rung4_default_category(None)
}

/// Handle `POST /api/chat/task-offer` (and exact-path gate/404/405 for other methods).
pub async fn serve(app: &Arc<App>, req: Request<Body>, path: String) -> Response<Body> {
    let (parts, body) = req.into_parts();
    let creds = identity::creds_of(&parts);
    let layer = Arc::clone(&app.identity);
    let now = identity::now_ms();
    let authn =
        match tokio::task::spawn_blocking(move || layer.gate_blocking(&creds, &path, now)).await {
            Ok(Ok(id)) => id,
            Ok(Err(rejection)) => return rejection.into_response(),
            Err(_) => return identity::Rejection::Unavailable.into_response(),
        };

    // Strict opt-in: env switch AND per-account try_new membership.
    if !app.config.task_offer || !app.config.try_new.has(&authn.user.id) {
        return reply::error(StatusCode::NOT_FOUND, "not found", true);
    }

    if parts.method != Method::POST {
        return reply::error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed", true);
    }

    let user = authn.user.id.clone();
    let limited = app
        .llm_rate
        .lock()
        .map(|mut r| {
            r.limited(
                &format!("task-offer:{user}"),
                RATE_LIMIT,
                RATE_WINDOW_MS,
                identity::now_ms(),
            )
        })
        .unwrap_or(false);
    if limited {
        return reply::json_text(
            StatusCode::TOO_MANY_REQUESTS,
            RATE_LIMITED.to_owned(),
            true,
        );
    }

    let bytes = match tokio::time::timeout(
        Duration::from_secs(10),
        crate::account_routes::read_body(body, BODY_LIMIT),
    )
    .await
    {
        Ok(Ok(b)) if b.over => {
            return reply::error(StatusCode::PAYLOAD_TOO_LARGE, "body too large", true)
        }
        Ok(Ok(b)) => b.bytes,
        _ => return reply::error(StatusCode::BAD_REQUEST, "Invalid request", true),
    };

    let parsed: TaskOfferRequest = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => return reply::error(StatusCode::BAD_REQUEST, "Invalid request", true),
    };

    let Some(message) = parsed.message.and_then(|v| match v {
        Value::String(s) => Some(s),
        _ => None,
    }) else {
        return reply::error(StatusCode::BAD_REQUEST, "message required", true);
    };

    let override_mode = match parsed.override_mode.as_deref() {
        None => TaskOfferOverride::Auto,
        Some(raw) => match TaskOfferOverride::from_wire(raw) {
            Some(ov) => ov,
            None => return reply::error(StatusCode::BAD_REQUEST, "invalid override", true),
        },
    };

    // Diary provenance checks (where the request comes from, never content regexes).
    let space_is_diary = parsed.space_id.as_deref().is_some_and(is_diary_marker);
    let request_is_diary = parsed.is_diary
        || space_is_diary
        || header_space_is_diary(&parts.headers)
        || referer_is_diary(&parts.headers);
    if request_is_diary {
        return reply::json_text(StatusCode::OK, DIARY_EXCLUDED.to_owned(), true);
    }

    if let Some(chat_id) = parsed
        .chat_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let app_clone = Arc::clone(app);
        let user_clone = user.clone();
        let chat_clone = chat_id.to_owned();
        let chat_is_diary = tokio::task::spawn_blocking(move || {
            chat_id_is_diary_in_store(&app_clone, &user_clone, &chat_clone)
        })
        .await
        .unwrap_or(true);
        if chat_is_diary {
            return reply::json_text(StatusCode::OK, DIARY_EXCLUDED.to_owned(), true);
        }
    }

    // Pure, deterministic, in-memory evaluation (< 1 ms, zero side effects).
    let features = extract_features(&message);
    // Keep category scoring strictly provenance-based: do not let a casual mention of the word
    // "diary" inside a non-Diary project force Category::DiaryPrivate here.
    let mut route_features = features.clone();
    route_features.has_diary_mention = false;
    let route_req = RouteRequest {
        features: route_features,
        ..RouteRequest::default()
    };
    let category = classify_category(&route_req);
    let signal = evaluate_task_offer(&TaskOfferInput {
        message: &message,
        is_diary: false,
        category,
        features: &features,
        override_mode,
    });

    let body = if signal.suggest_task {
        json!({
            "suggestTask": true,
            "shouldPlan": signal.should_plan,
            "reasonCode": signal.reason_code,
            "readOnlyPlanCeiling": signal.read_only_plan_ceiling,
            "offer": {
                "title": summarize_offer_title(&message),
                "helpers": signal.helper.as_str(),
                "outcome": offer_outcome(signal.helper, signal.should_plan),
                "actions": ["start", "plan_first", "just_talking"]
            }
        })
    } else {
        json!({
            "suggestTask": false,
            "shouldPlan": signal.should_plan,
            "reasonCode": signal.reason_code,
            "readOnlyPlanCeiling": signal.read_only_plan_ceiling,
            "offer": Value::Null
        })
    };

    reply::json_text(StatusCode::OK, body.to_string(), true)
}
