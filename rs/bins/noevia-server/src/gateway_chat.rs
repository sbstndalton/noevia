//! `POST /v1/chat/completions` of the inbound gateway (plan step C): a stateless OpenAI-shaped chat through the
//! inference gate on the AGENT lane (never the user lane), streaming or not.
//!
//! What the caller sends is allow-listed (`ALLOWED`; unknown fields are dropped, `n` other than 1 is refused);
//! `model` is a role id or `auto` (v1: `auto` is the account's `smart` role, else the first role configured, until
//! the router seam lands). Nothing of the caller's is saved to any chat history and no Brain or Diary text is added:
//! the gateway has no chat id, so there is nothing to read. The answer's `model` is always the id the caller sent;
//! `reasoning_content`, llama `timings` and the real model name never reach it. Waiting is not a timeout: a
//! streaming request gets `: keep-alive` comment lines until the first chunk; a request that waits past
//! `NOEVIA_GATEWAY_MAX_WAIT_S` is a 503 `model_busy` with `Retry-After`. Logs are counts only.

use crate::gateway::{error, unavailable};
use crate::App;
use axum::body::Body;
use axum::http::{header, HeaderValue, Response, StatusCode};
use bytes::Bytes;
use js_json::JValue;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The most a request body may hold.
pub const MAX_BODY: usize = 4 * 1024 * 1024;
/// The most a non-streaming answer may hold.
const MAX_REPLY: usize = 32 * 1024 * 1024;
/// What a caller may set; everything else is dropped.
const ALLOWED: &[&str] = &[
    "messages",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "response_format",
    "temperature",
    "top_p",
    "max_tokens",
    "max_completion_tokens",
    "stop",
    "seed",
    "presence_penalty",
    "frequency_penalty",
    "stream",
    "stream_options",
    "logprobs",
    "top_logprobs",
];
/// `auto` picks the first of these the account has configured.
const AUTO_ORDER: [&str; 4] = ["smart", "fast", "code", "creative"];

/// A checked request: what the caller named, whether it streams, the body to send to the gate.
#[derive(Debug)]
pub struct Plan {
    pub requested: String,
    pub stream: bool,
    pub body: Vec<u8>,
}

fn bad(code: &str, message: &str) -> Response<Body> {
    error(
        StatusCode::BAD_REQUEST,
        "invalid_request_error",
        code,
        message,
    )
}

/// The model a role (or `auto`) stands for now, from the account's roles; `None` when it names none.
pub fn resolve(roles: &JValue, id: &str) -> Option<String> {
    let of = |role: &str| {
        roles
            .get(role)
            .as_str()
            .filter(|m| !m.is_empty())
            .map(str::to_owned)
    };
    if id == "auto" {
        return AUTO_ORDER.iter().find_map(|r| of(r));
    }
    // A role id; `vision` takes images, so it is addressed by name like the others.
    ["fast", "smart", "code", "creative", "vision"]
        .contains(&id)
        .then(|| of(id))
        .flatten()
}

/// Checks `raw` and builds what goes to the gate.
pub fn plan(roles: &JValue, raw: &[u8]) -> Result<Plan, Box<Response<Body>>> {
    if raw.len() > MAX_BODY {
        return Err(Box::new(error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "invalid_request_error",
            "request_too_large",
            "The request body is too large.",
        )));
    }
    let Ok(Value::Object(input)) = serde_json::from_slice::<Value>(raw) else {
        return Err(Box::new(bad(
            "invalid_json",
            "The body must be a JSON object.",
        )));
    };
    let Some(requested) = input.get("model").and_then(Value::as_str) else {
        return Err(Box::new(bad("missing_model", "`model` is required.")));
    };
    let has_messages = input
        .get("messages")
        .and_then(Value::as_array)
        .is_some_and(|m| !m.is_empty());
    if !has_messages {
        return Err(Box::new(bad(
            "invalid_messages",
            "`messages` must be a non-empty array.",
        )));
    }
    if input.get("n").is_some_and(|n| n.as_u64() != Some(1)) {
        return Err(Box::new(bad("unsupported_value", "Only n=1 is supported.")));
    }
    let Some(model) = resolve(roles, requested) else {
        return Err(Box::new(error(
            StatusCode::NOT_FOUND,
            "invalid_request_error",
            "model_not_found",
            "No such model.",
        )));
    };
    let mut out = Map::new();
    for key in ALLOWED {
        if let Some(v) = input.get(*key) {
            out.insert((*key).to_owned(), v.clone());
        }
    }
    out.insert("model".into(), Value::String(model));
    let stream = out.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let body = serde_json::to_vec(&Value::Object(out))
        .map_err(|_| Box::new(bad("invalid_json", "The body could not be read.")))?;
    Ok(Plan {
        requested: requested.to_owned(),
        stream,
        body,
    })
}

/// What the caller sees of an answer (or one stream chunk): `model` is the id it sent, no hidden reasoning, no
/// engine timings.
pub fn scrub(v: &mut Value, requested: &str) {
    let Some(obj) = v.as_object_mut() else {
        return;
    };
    if obj.contains_key("model") {
        obj.insert("model".into(), Value::String(requested.to_owned()));
    }
    obj.remove("timings");
    obj.remove("system_fingerprint");
    if let Some(choices) = obj.get_mut("choices").and_then(Value::as_array_mut) {
        for choice in choices {
            for part in ["message", "delta"] {
                if let Some(m) = choice.get_mut(part).and_then(Value::as_object_mut) {
                    m.remove("reasoning_content");
                    m.remove("reasoning");
                }
            }
        }
    }
}

/// One complete SSE line from the engine, as the caller gets it.
pub fn scrub_line(line: &str, requested: &str) -> String {
    let Some(data) = line.strip_prefix("data:") else {
        return line.to_owned();
    };
    let data = data.trim_start();
    if data == "[DONE]" {
        return "data: [DONE]".to_owned();
    }
    match serde_json::from_str::<Value>(data) {
        Ok(mut v) => {
            scrub(&mut v, requested);
            format!("data: {v}")
        }
        Err(_) => line.to_owned(),
    }
}

/// `(prompt, completion)` token counts in an answer or a stream's last chunk.
fn usage_of(v: &Value) -> (Option<u64>, Option<u64>) {
    let u = v.get("usage");
    (
        u.and_then(|u| u.get("prompt_tokens"))
            .and_then(Value::as_u64),
        u.and_then(|u| u.get("completion_tokens"))
            .and_then(Value::as_u64),
    )
}

fn log_counts(stream: bool, status: u16, usage: (Option<u64>, Option<u64>), started: Instant) {
    // Counts only: never a prompt, an answer, a model, a key or an account.
    eprintln!(
        "[gateway] chat stream={stream} status={status} prompt_tokens={} completion_tokens={} ms={}",
        usage.0.map_or_else(|| "-".to_owned(), |n| n.to_string()),
        usage.1.map_or_else(|| "-".to_owned(), |n| n.to_string()),
        started.elapsed().as_millis()
    );
}

/// 503 `model_busy`: a swap or the queue took longer than the caller may wait.
pub fn busy(retry_after: u64) -> Response<Body> {
    let mut res = error(
        StatusCode::SERVICE_UNAVAILABLE,
        "server_error",
        "model_busy",
        "The model is busy; try again shortly.",
    );
    if let Ok(v) = HeaderValue::from_str(&retry_after.to_string()) {
        res.headers_mut().insert(header::RETRY_AFTER, v);
    }
    res
}

/// What an engine refusal becomes for the caller: no engine text, no model name.
fn refused(status: u16) -> Response<Body> {
    match status {
        429 | 503 => busy(30),
        400..=499 => bad("upstream_rejected", "The model rejected the request."),
        _ => error(
            StatusCode::BAD_GATEWAY,
            "server_error",
            "upstream_error",
            "The model did not answer.",
        ),
    }
}

/// Requests each account has in flight (a stream counts until it ends).
#[derive(Default)]
pub struct Live(Mutex<HashMap<String, u32>>);

/// Held for the life of one request; gives the account's slot back when dropped.
pub struct Slot {
    live: Arc<Live>,
    account: String,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut m) = self.live.0.lock() {
            if let Some(n) = m.get_mut(&self.account) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    m.remove(&self.account);
                }
            }
        }
    }
}

/// An account's slot, or `None` at its cap. A poisoned table also says `None`: closed, never open.
fn acquire(live: &Arc<Live>, account: &str, cap: u32) -> Option<Slot> {
    let mut m = live.0.lock().ok()?;
    let n = m.entry(account.to_owned()).or_insert(0);
    if *n >= cap {
        return None;
    }
    *n += 1;
    Some(Slot {
        live: Arc::clone(live),
        account: account.to_owned(),
    })
}

fn too_many_streams() -> Response<Body> {
    error(
        StatusCode::TOO_MANY_REQUESTS,
        "rate_limit_error",
        "rate_limit_exceeded",
        "Too many requests are running for this account; wait for one to end.",
    )
}

fn json_reply(status: StatusCode, body: &Value) -> Response<Body> {
    crate::reply::json(status, body, true)
}

/// The chat call: `info` is the checked token, `roles` its account's roles, `raw` the request body.
pub async fn chat(app: &Arc<App>, account: &str, roles: &JValue, raw: &Bytes) -> Response<Body> {
    let started = Instant::now();
    let plan = match plan(roles, raw) {
        Ok(p) => p,
        Err(refusal) => return *refusal,
    };
    let Some(gate) = app.config.maint.gate.clone() else {
        return unavailable();
    };
    let Some(slot) = acquire(&app.gateway.live, account, app.config.gateway_streams) else {
        return too_many_streams();
    };
    let ticket = crate::inference_queue::new_ticket();
    let max_wait = Duration::from_secs(app.config.gateway_max_wait_s);
    if plan.stream {
        return stream(app, gate, plan, ticket, slot, started);
    }
    let call = gate.chat_completions(plan.body.clone(), &ticket);
    let response = match tokio::time::timeout(max_wait, call).await {
        Err(_) => {
            log_counts(false, 503, (None, None), started);
            return busy(30);
        }
        Ok(Err(_)) => return error_after_log(false, 502, started),
        Ok(Ok(r)) => r,
    };
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        log_counts(false, status, (None, None), started);
        return refused(status);
    }
    let remaining = max_wait.saturating_sub(started.elapsed());
    let bytes = match tokio::time::timeout(remaining, read_all(response)).await {
        Ok(Some(b)) => b,
        Ok(None) => return error_after_log(false, 502, started),
        Err(_) => {
            log_counts(false, 503, (None, None), started);
            return busy(30);
        }
    };
    drop(slot);
    let Ok(mut answer) = serde_json::from_slice::<Value>(&bytes) else {
        return error_after_log(false, 502, started);
    };
    let usage = usage_of(&answer);
    scrub(&mut answer, &plan.requested);
    log_counts(false, 200, usage, started);
    json_reply(StatusCode::OK, &answer)
}

fn error_after_log(stream: bool, status: u16, started: Instant) -> Response<Body> {
    log_counts(stream, status, (None, None), started);
    error(
        StatusCode::BAD_GATEWAY,
        "server_error",
        "upstream_error",
        "The model did not answer.",
    )
}

async fn read_all(mut response: reqwest::Response) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(c)) => {
                if out.len().saturating_add(c.len()) > MAX_REPLY {
                    return None;
                }
                out.extend_from_slice(&c);
            }
            Ok(None) => return Some(out),
            Err(_) => return None,
        }
    }
}

/// A streaming answer: the 200 and a `: keep-alive` comment every keep-alive period go out at once, so the caller
/// does not time out while the request waits for a swap or the queue; then the engine's chunks follow, scrubbed.
fn stream(
    app: &Arc<App>,
    gate: Arc<crate::model_maint::gate::Gate>,
    plan: Plan,
    ticket: String,
    slot: Slot,
    started: Instant,
) -> Response<Body> {
    let keepalive = Duration::from_millis(app.config.gateway_keepalive_ms);
    let max_wait = Duration::from_secs(app.config.gateway_max_wait_s);
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Bytes>(32);
    tokio::spawn(async move {
        let _slot = slot;
        let call = gate.chat_completions(plan.body.clone(), &ticket);
        tokio::pin!(call);
        let deadline = tokio::time::Instant::now() + max_wait;
        let mut tick = tokio::time::interval(keepalive);
        tick.tick().await;
        let response = loop {
            tokio::select! {
                r = &mut call => break r,
                _ = tick.tick() => {
                    if tx.send(Bytes::from_static(b": keep-alive\n\n")).await.is_err() {
                        // The caller left: dropping the call frees its place in the queue.
                        return;
                    }
                }
                _ = tokio::time::sleep_until(deadline) => {
                    log_counts(true, 503, (None, None), started);
                    let _ = tx.send(error_event("model_busy", "The model is busy; try again shortly.")).await;
                    let _ = tx.send(Bytes::from_static(b"data: [DONE]\n\n")).await;
                    return;
                }
            }
        };
        let mut response = match response {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                log_counts(true, r.status().as_u16(), (None, None), started);
                let _ = tx
                    .send(error_event("upstream_error", "The model did not answer."))
                    .await;
                let _ = tx.send(Bytes::from_static(b"data: [DONE]\n\n")).await;
                return;
            }
            Err(_) => {
                log_counts(true, 502, (None, None), started);
                let _ = tx
                    .send(error_event("upstream_error", "The model did not answer."))
                    .await;
                let _ = tx.send(Bytes::from_static(b"data: [DONE]\n\n")).await;
                return;
            }
        };
        let mut pending: Vec<u8> = Vec::new();
        let mut usage = (None, None);
        loop {
            let chunk = tokio::select! {
                c = response.chunk() => c,
                // Quiet while the model thinks: keep the caller's connection alive.
                _ = tick.tick() => {
                    if tx.send(Bytes::from_static(b": keep-alive\n\n")).await.is_err() {
                        return;
                    }
                    continue;
                }
            };
            match chunk {
                Ok(Some(c)) => {
                    pending.extend_from_slice(&c);
                    while let Some(at) = pending.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = pending.drain(..=at).collect();
                        let text = String::from_utf8_lossy(&line);
                        let text = text.trim_end_matches(['\r', '\n']);
                        if let Some(data) = text.strip_prefix("data:") {
                            if let Ok(v) = serde_json::from_str::<Value>(data.trim_start()) {
                                let u = usage_of(&v);
                                if u.0.is_some() || u.1.is_some() {
                                    usage = u;
                                }
                            }
                        }
                        let out = format!("{}\n", scrub_line(text, &plan.requested));
                        if tx.send(Bytes::from(out)).await.is_err() {
                            return;
                        }
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    log_counts(true, 502, usage, started);
                    let _ = tx
                        .send(error_event(
                            "upstream_error",
                            "The model stopped answering.",
                        ))
                        .await;
                    let _ = tx.send(Bytes::from_static(b"data: [DONE]\n\n")).await;
                    return;
                }
            }
        }
        log_counts(true, 200, usage, started);
    });
    let body = Body::from_stream(futures_util::stream::unfold(
        rx_take(&mut rx),
        |mut rx| async move {
            rx.recv()
                .await
                .map(|b| (Ok::<Bytes, std::io::Error>(b), rx))
        },
    ));
    let mut res = Response::new(body);
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    res
}

/// Moves the receiver out (a named step so the closure above owns it).
fn rx_take(rx: &mut tokio::sync::mpsc::Receiver<Bytes>) -> tokio::sync::mpsc::Receiver<Bytes> {
    let (_, empty) = tokio::sync::mpsc::channel(1);
    std::mem::replace(rx, empty)
}

fn error_event(code: &str, message: &str) -> Bytes {
    let v = json!({"error": {"message": message, "type": "server_error", "code": code}});
    Bytes::from(format!("data: {v}\n\n"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn roles() -> JValue {
        JValue::Obj(vec![
            ("fast".into(), JValue::from("qa-fast-real")),
            ("smart".into(), JValue::from("qa-smart-real")),
            ("code".into(), JValue::from("")),
        ])
    }

    fn body(v: Value) -> Vec<u8> {
        serde_json::to_vec(&v).unwrap()
    }

    #[test]
    fn auto_and_roles_resolve_to_the_configured_model_only() {
        let r = roles();
        assert_eq!(resolve(&r, "auto").as_deref(), Some("qa-smart-real"));
        assert_eq!(resolve(&r, "fast").as_deref(), Some("qa-fast-real"));
        assert_eq!(resolve(&r, "code"), None);
        assert_eq!(resolve(&r, "creative"), None);
        // A real model name is not an id (the full list comes later).
        assert_eq!(resolve(&r, "qa-fast-real"), None);
        assert_eq!(resolve(&JValue::Obj(vec![]), "auto"), None);
    }

    #[test]
    fn the_body_is_allow_listed_and_the_model_is_swapped() {
        let p = plan(
            &roles(),
            &body(json!({
                "model": "auto", "messages": [{"role": "user", "content": "hi"}],
                "user": "someone", "x-evil": 1, "temperature": 0.2, "stream": true,
                "tools": [{"type": "function", "function": {"name": "f"}}],
                "chat_template_kwargs": {"enable_thinking": true}, "n": 1
            })),
        )
        .unwrap();
        assert_eq!(p.requested, "auto");
        assert!(p.stream);
        let sent: Value = serde_json::from_slice(&p.body).unwrap();
        assert_eq!(sent["model"], "qa-smart-real");
        assert_eq!(sent["temperature"], 0.2);
        assert!(sent["tools"].is_array());
        for dropped in ["user", "x-evil", "chat_template_kwargs", "n"] {
            assert!(sent.get(dropped).is_none(), "{dropped}");
        }
    }

    #[test]
    fn bad_requests_are_refused_before_the_gate() {
        let m = json!([{"role": "user", "content": "x"}]);
        let status = |v: Value| plan(&roles(), &body(v)).unwrap_err().status().as_u16();
        assert_eq!(status(json!({"messages": m})), 400);
        assert_eq!(status(json!({"model": "auto"})), 400);
        assert_eq!(status(json!({"model": "auto", "messages": []})), 400);
        assert_eq!(status(json!({"model": "auto", "messages": m, "n": 2})), 400);
        assert_eq!(status(json!({"model": "nope", "messages": m})), 404);
        assert_eq!(plan(&roles(), b"[1]").unwrap_err().status().as_u16(), 400);
        assert_eq!(
            plan(&roles(), b"not json").unwrap_err().status().as_u16(),
            400
        );
        let big = vec![b' '; MAX_BODY + 1];
        assert_eq!(plan(&roles(), &big).unwrap_err().status().as_u16(), 413);
    }

    #[test]
    fn an_answer_shows_the_callers_model_and_no_hidden_reasoning_or_timings() {
        let mut v = json!({
            "model": "qa-smart-real", "system_fingerprint": "b1", "timings": {"cache_n": 1},
            "choices": [{"message": {"content": "ok", "reasoning_content": "hmm"}}],
            "usage": {"prompt_tokens": 3, "completion_tokens": 2}
        });
        scrub(&mut v, "auto");
        assert_eq!(v["model"], "auto");
        assert!(v.get("timings").is_none() && v.get("system_fingerprint").is_none());
        assert!(v["choices"][0]["message"]
            .get("reasoning_content")
            .is_none());
        assert_eq!(usage_of(&v), (Some(3), Some(2)));
        let line = scrub_line(
            r#"data: {"model":"qa-smart-real","choices":[{"delta":{"reasoning_content":"x","content":"a"}}]}"#,
            "fast",
        );
        assert!(line.starts_with("data: "));
        assert!(!line.contains("qa-smart-real") && !line.contains("reasoning_content"));
        assert!(line.contains(r#""model":"fast""#) && line.contains(r#""content":"a""#));
        assert_eq!(scrub_line("data: [DONE]", "x"), "data: [DONE]");
        assert_eq!(scrub_line(": keep-alive", "x"), ": keep-alive");
        assert_eq!(scrub_line("data: {broken", "x"), "data: {broken");
    }

    #[test]
    fn an_account_has_a_cap_and_gives_its_slot_back() {
        let live = Arc::new(Live::default());
        let a = acquire(&live, "qa-acct-1", 2).unwrap();
        let b = acquire(&live, "qa-acct-1", 2).unwrap();
        assert!(acquire(&live, "qa-acct-1", 2).is_none());
        assert!(acquire(&live, "qa-acct-2", 2).is_some());
        drop(a);
        let c = acquire(&live, "qa-acct-1", 2).unwrap();
        assert!(acquire(&live, "qa-acct-1", 2).is_none());
        drop((b, c));
        assert!(acquire(&live, "qa-acct-1", 1).is_some());
    }
}
