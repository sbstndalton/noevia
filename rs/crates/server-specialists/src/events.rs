//! A coworker's conversation as AG-UI events (sbstndalton/noevia#2446, slice 5, the replay form).
//!
//! [`translate`] is a pure function from the stored messages of the coworker's chat (the
//! transcript, `history-<chat>.json`, as the web client saves it) to [`ag_ui_core::event::Event`]s,
//! in order. [`Store::conversation`] reads those messages. Nothing here writes, and no lock is
//! held while the events are built or sent: the account's specialists lock is taken (and released)
//! only to find the coworker, the transcript is read with no lock at all (every write of it is a
//! rename).
//!
//! # Mapping
//!
//! The thread is the coworker's id. A message's id is its stored `id` (or `message-<position>`
//! for an entry saved without one, the position counted in the history as read, at most the cap). A tool call has no
//! stored id, so its id is `<message id>-call-<n>` for the n-th call of that message.
//!
//! | Stored | Events |
//! |---|---|
//! | user message | `TEXT_MESSAGE_START` (role user), `TEXT_MESSAGE_CONTENT`, `TEXT_MESSAGE_END`, inside the run of the reply that follows (every stream starts with `RUN_STARTED`); a user message with no reply yet gets its own run, finished with `{awaitingReply: true}` |
//! | assistant message | `RUN_STARTED` (run id = the message id) … one terminal event |
//! | its `reasoning` | `THINKING_START`, `THINKING_TEXT_MESSAGE_START`/`CONTENT`/`END`, `THINKING_END` |
//! | each of its `toolCalls` | `TOOL_CALL_START`, `TOOL_CALL_ARGS`, `TOOL_CALL_END`, then one of the three below |
//! | a call that ran | `TOOL_CALL_RESULT` (message id `<message id>-result-<n>`) |
//! | a `space_page_save` result `{pageId, spaceId, title, link}` | after its result, `CUSTOM` named [`PAGE_SAVED`] |
//! | a call declined, never run, or still waiting for approval | `INTERRUPT` (reason `declined`, `not_run`, `approval_pending`) instead of a result |
//! | its text | `TEXT_MESSAGE_START`/`CONTENT`/`END` |
//! | finished reply | `RUN_FINISHED`; `result` carries `{stopped: true}` or `{paused: {reason, applied, declined?}}` when the reply was stopped or paused |
//! | interrupted reply (cut off, kept partway) | `RUN_ERROR`, code `interrupted` |
//! | failed reply | `RUN_ERROR`, code `failed` |
//!
//! Variants kept by Regenerate or Edit (`answers`, `branches`) are not replayed: the conversation
//! is the one on screen. Timestamps are left out, so a replay is the same bytes every time.

use crate::{Error, Store};
use ag_ui_core::event::{
    BaseEvent, CustomEvent, InterruptEvent, RunErrorEvent, RunFinishedEvent, RunStartedEvent,
    TextMessageContentEvent, TextMessageEndEvent, TextMessageStartEvent, ThinkingEndEvent,
    ThinkingStartEvent, ThinkingTextMessageContentEvent, ThinkingTextMessageEndEvent,
    ThinkingTextMessageStartEvent, ToolCallArgsEvent, ToolCallEndEvent, ToolCallResultEvent,
    ToolCallStartEvent,
};
pub use ag_ui_core::event::{Event, InterruptReason};
use ag_ui_core::types::{MessageId, Role, RunId, ThreadId, ToolCallId};
use js_json::JValue;
use serde_json::{json, Value};

/// The tool whose result carries a saved page.
pub const PAGE_SAVE_TOOL: &str = "space_page_save";
/// The custom event announcing a saved page: `{pageId, spaceId, title, link}`.
pub const PAGE_SAVED: &str = "noevia.space_page_saved";

/// `after` names no message of the conversation.
#[derive(Debug, PartialEq, Eq)]
pub struct UnknownAfter;

fn base() -> BaseEvent {
    BaseEvent {
        timestamp: None,
        raw_event: None,
    }
}

fn text_of(v: &JValue) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}

/// The stored id of the message at `position`, or the stand-in for one saved without an id.
fn message_id(m: &JValue, position: usize) -> String {
    match m.get("id").as_str() {
        Some(id) if !id.is_empty() => id.to_owned(),
        _ => format!("message-{position}"),
    }
}

fn text_message(out: &mut Vec<Event>, id: &str, role: Role, text: &str) {
    out.push(Event::TextMessageStart(TextMessageStartEvent {
        base: base(),
        message_id: MessageId::new(id),
        role,
    }));
    out.push(Event::TextMessageContent(TextMessageContentEvent {
        base: base(),
        message_id: MessageId::new(id),
        delta: text.to_owned(),
    }));
    out.push(Event::TextMessageEnd(TextMessageEndEvent {
        base: base(),
        message_id: MessageId::new(id),
    }));
}

fn thinking(out: &mut Vec<Event>, text: &str) {
    out.push(Event::ThinkingStart(ThinkingStartEvent {
        base: base(),
        title: None,
    }));
    out.push(Event::ThinkingTextMessageStart(
        ThinkingTextMessageStartEvent { base: base() },
    ));
    out.push(Event::ThinkingTextMessageContent(
        ThinkingTextMessageContentEvent {
            base: base(),
            delta: text.to_owned(),
        },
    ));
    out.push(Event::ThinkingTextMessageEnd(ThinkingTextMessageEndEvent {
        base: base(),
    }));
    out.push(Event::ThinkingEnd(ThinkingEndEvent { base: base() }));
}

/// How a stored call ended, from its `status`, `notRun` and `result`.
enum Outcome<'a> {
    Result(&'a str),
    Interrupt(InterruptReason),
}

fn outcome(call: &JValue) -> Outcome<'_> {
    let status = call.get("status").as_str().unwrap_or("");
    if status == "denied" {
        return Outcome::Interrupt(InterruptReason::Declined);
    }
    if call.get("notRun").as_bool() == Some(true) {
        return Outcome::Interrupt(InterruptReason::NotRun);
    }
    match status {
        "pending" => Outcome::Interrupt(InterruptReason::ApprovalPending),
        "running" | "stopped" => Outcome::Interrupt(InterruptReason::NotRun),
        _ => match call.get("result").as_str() {
            Some(result) => Outcome::Result(result),
            None if status == "done" => Outcome::Result(""),
            None => Outcome::Interrupt(InterruptReason::NotRun),
        },
    }
}

fn interrupt_message(reason: InterruptReason) -> &'static str {
    match reason {
        InterruptReason::ApprovalPending => "This call is waiting for approval.",
        InterruptReason::Declined => "This call was declined.",
        InterruptReason::NotRun => "This call did not run.",
    }
}

/// `{pageId, spaceId, title, link}` from a `space_page_save` result, when it is one.
fn saved_page(result: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(result).ok()?;
    let field = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    Some(json!({
        "pageId": field("pageId")?,
        "spaceId": field("spaceId")?,
        "title": v.get("title").and_then(Value::as_str)?,
        "link": field("link")?,
    }))
}

fn push_tool_result(
    out: &mut Vec<Event>,
    message_id: String,
    tool_call_id: ToolCallId,
    name: &str,
    content: &str,
) {
    out.push(Event::ToolCallResult(ToolCallResultEvent {
        base: base(),
        message_id: MessageId::new(message_id),
        tool_call_id,
        content: content.to_owned(),
        role: Role::Tool,
    }));
    if name == PAGE_SAVE_TOOL {
        if let Some(value) = saved_page(content) {
            out.push(Event::Custom(CustomEvent {
                base: base(),
                name: PAGE_SAVED.to_owned(),
                value,
            }));
        }
    }
}

fn push_interrupt(
    out: &mut Vec<Event>,
    interrupt_id: String,
    tool_call_id: ToolCallId,
    tool_call_name: String,
    reason: InterruptReason,
) {
    out.push(Event::Interrupt(InterruptEvent {
        base: base(),
        interrupt_id,
        tool_call_id,
        tool_call_name,
        reason,
        message: Some(interrupt_message(reason).to_owned()),
    }));
}

fn paused_value(reason: &str, applied: u64, declined: Option<Vec<&str>>) -> Value {
    let mut p = serde_json::Map::new();
    p.insert("reason".into(), json!(reason));
    p.insert("applied".into(), json!(applied));
    if let Some(names) = declined {
        p.insert("declined".into(), json!(names));
    }
    Value::Object(p)
}

fn paused_from_jvalue(paused: &JValue) -> Value {
    let reason = paused.get("reason").as_str().unwrap_or("");
    let applied = paused.get("applied").as_num().unwrap_or(0.0).max(0.0) as u64;
    let declined = if let JValue::Arr(names) = paused.get("declined") {
        Some(names.iter().filter_map(JValue::as_str).collect())
    } else {
        None
    };
    paused_value(reason, applied, declined)
}

fn tool_calls(out: &mut Vec<Event>, message: &str, calls: &[JValue]) {
    for (n, call) in calls.iter().enumerate() {
        let id = ToolCallId::new(format!("{message}-call-{n}"));
        let name = call.get("name").as_str().unwrap_or("").to_owned();
        out.push(Event::ToolCallStart(ToolCallStartEvent {
            base: base(),
            tool_call_id: id.clone(),
            tool_call_name: name.clone(),
            parent_message_id: Some(MessageId::new(message)),
        }));
        if let Some(args) = text_of(call.get("args")) {
            out.push(Event::ToolCallArgs(ToolCallArgsEvent {
                base: base(),
                tool_call_id: id.clone(),
                delta: args.to_owned(),
            }));
        }
        out.push(Event::ToolCallEnd(ToolCallEndEvent {
            base: base(),
            tool_call_id: id.clone(),
        }));
        match outcome(call) {
            Outcome::Result(result) => {
                push_tool_result(out, format!("{message}-result-{n}"), id, &name, result)
            }
            Outcome::Interrupt(reason) => {
                push_interrupt(out, format!("{message}-interrupt-{n}"), id, name, reason)
            }
        }
    }
}

/// What a finished reply says about how it ended, for `RUN_FINISHED`'s `result`.
fn finish_result(m: &JValue) -> Option<Value> {
    let mut out = serde_json::Map::new();
    if m.get("stopped").as_bool() == Some(true) {
        out.insert("stopped".into(), json!(true));
    }
    let paused = m.get("paused");
    if paused.is_object() {
        out.insert("paused".into(), paused_from_jvalue(paused));
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

fn run_started(out: &mut Vec<Event>, thread: &str, id: &str) {
    out.push(Event::RunStarted(RunStartedEvent {
        base: base(),
        thread_id: ThreadId::new(thread),
        run_id: RunId::new(id),
    }));
}

fn assistant(out: &mut Vec<Event>, thread: &str, id: &str, m: &JValue) {
    if let Some(reasoning) = text_of(m.get("reasoning")) {
        thinking(out, reasoning);
    }
    if let JValue::Arr(calls) = m.get("toolCalls") {
        tool_calls(out, id, calls);
    }
    let failed = m.get("error").as_bool() == Some(true);
    let failure = text_of(m.get("failure"));
    let content = text_of(m.get("content"));
    // An older failed reply keeps its failure sentence in `content`, so that is not message text.
    if let Some(text) = content.filter(|_| !failed || failure.is_some()) {
        text_message(out, id, Role::Assistant, text);
    }
    if failed {
        out.push(Event::RunError(RunErrorEvent {
            base: base(),
            message: failure
                .or(content)
                .unwrap_or("The reply failed.")
                .to_owned(),
            code: Some("failed".to_owned()),
        }));
    } else if m.get("interrupted").as_bool() == Some(true) {
        out.push(Event::RunError(RunErrorEvent {
            base: base(),
            message: "The reply was cut off before it finished.".to_owned(),
            code: Some("interrupted".to_owned()),
        }));
    } else {
        out.push(Event::RunFinished(RunFinishedEvent {
            base: base(),
            thread_id: ThreadId::new(thread),
            run_id: RunId::new(id),
            result: finish_result(m),
        }));
    }
}

/// The events of `history` (the coworker's stored messages, oldest first), after the message
/// whose id is `after` when given (that message is not replayed). [`UnknownAfter`] when no message
/// has that id, so a cursor from a history that has since changed is never taken for "from the
/// start".
pub fn translate(
    thread_id: &str,
    history: &[JValue],
    after: Option<&str>,
) -> Result<Vec<Event>, UnknownAfter> {
    let from = match after {
        None => 0,
        Some(cursor) => {
            history
                .iter()
                .enumerate()
                .position(|(i, m)| message_id(m, i) == cursor)
                .ok_or(UnknownAfter)?
                + 1
        }
    };
    let mut out = Vec::new();
    // User turns wait here for the run of the reply that follows, so every run starts the stream
    // or follows a finished one, as the protocol requires.
    let mut pending: Vec<(String, &str)> = Vec::new();
    for (i, m) in history.iter().enumerate().skip(from) {
        let id = message_id(m, i);
        match m.get("role").as_str() {
            Some("user") => {
                if let Some(text) = text_of(m.get("content")) {
                    pending.push((id, text));
                }
            }
            Some("assistant") => {
                run_started(&mut out, thread_id, &id);
                for (uid, text) in pending.drain(..) {
                    text_message(&mut out, &uid, Role::User, text);
                }
                assistant(&mut out, thread_id, &id, m);
            }
            _ => {}
        }
    }
    if let Some((last, _)) = pending.last() {
        let last = last.clone();
        run_started(&mut out, thread_id, &last);
        for (uid, text) in pending.drain(..) {
            text_message(&mut out, &uid, Role::User, text);
        }
        out.push(Event::RunFinished(RunFinishedEvent {
            base: base(),
            thread_id: ThreadId::new(thread_id),
            run_id: RunId::new(last),
            result: Some(json!({"awaitingReply": true})),
        }));
    }
    Ok(out)
}

/// One event as a Server-Sent Events frame: `data: <json>` and a blank line.
pub fn frame(event: &Event) -> Option<String> {
    serde_json::to_string(event)
        .ok()
        .map(|json| format!("data: {json}\n\n"))
}

/// One event as a Server-Sent Events frame with an `id:` line: `id: <id>\ndata: <json>` and a
/// blank line.
pub fn frame_with_id(id: &str, event: &Event) -> Option<String> {
    serde_json::to_string(event)
        .ok()
        .map(|json| format!("id: {id}\ndata: {json}\n\n"))
}

/// Stateful live translator from native chat NDJSON events (`crates/chat-turn`) to AG-UI
/// [`Event`]s, sharing the exact mapping semantics of [`translate`].
#[derive(Debug)]
struct OpenTool {
    index: usize,
    call_id: ToolCallId,
    name: String,
    args_ended: bool,
}

#[derive(Debug)]
pub struct LiveTranslator {
    thread_id: String,
    run_id: String,
    thinking_open: bool,
    text_open: bool,
    text_index: usize,
    current_message_id: String,
    next_tool_index: usize,
    open_tools: Vec<OpenTool>,
    applied_count: u64,
    paused: Option<Value>,
    terminal: bool,
}

impl LiveTranslator {
    pub fn new(thread_id: impl Into<String>, run_id: impl Into<String>) -> Self {
        let run_id = run_id.into();
        Self {
            thread_id: thread_id.into(),
            current_message_id: run_id.clone(),
            run_id,
            thinking_open: false,
            text_open: false,
            text_index: 0,
            next_tool_index: 0,
            open_tools: Vec::new(),
            applied_count: 0,
            paused: None,
            terminal: false,
        }
    }

    /// Initial `RUN_STARTED` event for the run.
    pub fn start_event(&self) -> Event {
        Event::RunStarted(RunStartedEvent {
            base: base(),
            thread_id: ThreadId::new(&self.thread_id),
            run_id: RunId::new(&self.run_id),
        })
    }

    pub fn is_terminal(&self) -> bool {
        self.terminal
    }

    fn close_thinking(&mut self, out: &mut Vec<Event>) {
        if self.thinking_open {
            out.push(Event::ThinkingTextMessageEnd(ThinkingTextMessageEndEvent {
                base: base(),
            }));
            out.push(Event::ThinkingEnd(ThinkingEndEvent { base: base() }));
            self.thinking_open = false;
        }
    }

    fn close_text(&mut self, out: &mut Vec<Event>) {
        if self.text_open {
            out.push(Event::TextMessageEnd(TextMessageEndEvent {
                base: base(),
                message_id: MessageId::new(&self.current_message_id),
            }));
            self.text_open = false;
        }
    }

    fn upsert_open_tool(
        &mut self,
        index: usize,
        call_id: ToolCallId,
        name: String,
        args_ended: bool,
    ) {
        if let Some(existing) = self.open_tools.iter_mut().find(|t| t.index == index) {
            existing.call_id = call_id;
            if !name.is_empty() {
                existing.name = name;
            }
            existing.args_ended = args_ended;
        } else {
            self.open_tools.push(OpenTool {
                index,
                call_id,
                name,
                args_ended,
            });
        }
    }

    fn close_open_tools(&mut self, out: &mut Vec<Event>) {
        for tool in self.open_tools.drain(..) {
            if !tool.args_ended {
                out.push(Event::ToolCallEnd(ToolCallEndEvent {
                    base: base(),
                    tool_call_id: tool.call_id.clone(),
                }));
            }
            push_interrupt(
                out,
                format!("{}-interrupt-{}", self.run_id, tool.index),
                tool.call_id,
                tool.name,
                InterruptReason::NotRun,
            );
        }
    }

    fn push_thinking(&mut self, out: &mut Vec<Event>, text: &str) {
        self.close_text(out);
        if !self.thinking_open {
            out.push(Event::ThinkingStart(ThinkingStartEvent {
                base: base(),
                title: None,
            }));
            out.push(Event::ThinkingTextMessageStart(
                ThinkingTextMessageStartEvent { base: base() },
            ));
            self.thinking_open = true;
        }
        out.push(Event::ThinkingTextMessageContent(
            ThinkingTextMessageContentEvent {
                base: base(),
                delta: text.to_owned(),
            },
        ));
    }

    /// Translate one NDJSON event from `chat_native` into zero or more AG-UI [`Event`]s.
    pub fn push(&mut self, ev: &JValue) -> Vec<Event> {
        let mut out = Vec::new();
        if self.terminal {
            return out;
        }
        match ev.get("type").as_str() {
            Some("reasoning" | "preamble") => {
                if let Some(text) = text_of(ev.get("text")) {
                    self.push_thinking(&mut out, text);
                }
            }
            Some("delta") => {
                if let Some(text) = text_of(ev.get("text")) {
                    self.close_thinking(&mut out);
                    if !self.text_open {
                        self.current_message_id = if self.text_index == 0 {
                            self.run_id.clone()
                        } else {
                            format!("{}-{}", self.run_id, self.text_index)
                        };
                        self.text_index += 1;
                        out.push(Event::TextMessageStart(TextMessageStartEvent {
                            base: base(),
                            message_id: MessageId::new(&self.current_message_id),
                            role: Role::Assistant,
                        }));
                        self.text_open = true;
                    }
                    out.push(Event::TextMessageContent(TextMessageContentEvent {
                        base: base(),
                        message_id: MessageId::new(&self.current_message_id),
                        delta: text.to_owned(),
                    }));
                }
            }
            Some("tool") => {
                self.close_thinking(&mut out);
                self.close_text(&mut out);
                let index = ev
                    .get("index")
                    .as_num()
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .map_or(self.next_tool_index, |n| n as usize);
                self.next_tool_index = self.next_tool_index.max(index.saturating_add(1));
                let call_id = ToolCallId::new(format!("{}-call-{index}", self.run_id));
                let name = ev.get("name").as_str().unwrap_or("").to_owned();
                self.upsert_open_tool(index, call_id.clone(), name.clone(), true);
                out.push(Event::ToolCallStart(ToolCallStartEvent {
                    base: base(),
                    tool_call_id: call_id.clone(),
                    tool_call_name: name,
                    parent_message_id: Some(MessageId::new(&self.run_id)),
                }));
                let args_str = match ev.get("args") {
                    JValue::Str(s) => Some(s.clone()),
                    other if !other.is_nullish() => js_json::stringify(other),
                    _ => None,
                };
                if let Some(delta) = args_str.filter(|s| !s.is_empty()) {
                    out.push(Event::ToolCallArgs(ToolCallArgsEvent {
                        base: base(),
                        tool_call_id: call_id.clone(),
                        delta,
                    }));
                }
                out.push(Event::ToolCallEnd(ToolCallEndEvent {
                    base: base(),
                    tool_call_id: call_id,
                }));
            }
            Some("tool_pending") => {
                self.close_thinking(&mut out);
                self.close_text(&mut out);
                let index = ev
                    .get("index")
                    .as_num()
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .map_or(0, |n| n as usize);
                let call_id = ToolCallId::new(format!("{}-call-{index}", self.run_id));
                let name = ev.get("name").as_str().unwrap_or("").to_owned();
                self.upsert_open_tool(index, call_id.clone(), name.clone(), true);
                push_interrupt(
                    &mut out,
                    format!("{}-interrupt-{index}", self.run_id),
                    call_id,
                    name,
                    InterruptReason::ApprovalPending,
                );
            }
            Some("tool_result") => {
                self.close_thinking(&mut out);
                self.close_text(&mut out);
                let index = ev
                    .get("index")
                    .as_num()
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .map_or(0, |n| n as usize);
                self.open_tools.retain(|t| t.index != index);
                let call_id = ToolCallId::new(format!("{}-call-{index}", self.run_id));
                let name = ev.get("name").as_str().unwrap_or("").to_owned();
                let not_run = ev.get("notRun").as_bool() == Some(true);
                let declined = ev.get("declined").as_bool() == Some(true);
                if declined || not_run {
                    let reason = if declined {
                        InterruptReason::Declined
                    } else {
                        InterruptReason::NotRun
                    };
                    push_interrupt(
                        &mut out,
                        format!("{}-interrupt-{index}", self.run_id),
                        call_id,
                        name,
                        reason,
                    );
                } else {
                    let content = ev.get("text").as_str().unwrap_or("");
                    if !content.starts_with("ERROR") {
                        self.applied_count = self.applied_count.saturating_add(1);
                    }
                    push_tool_result(
                        &mut out,
                        format!("{}-result-{index}", self.run_id),
                        call_id,
                        &name,
                        content,
                    );
                }
            }
            Some("paused") => {
                self.paused = Some(paused_from_jvalue(ev));
            }
            Some("error") => {
                self.close_thinking(&mut out);
                self.close_text(&mut out);
                self.close_open_tools(&mut out);
                self.terminal = true;
                let message = ev
                    .get("text")
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("The reply failed.")
                    .to_owned();
                let code = ev
                    .get("code")
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("failed")
                    .to_owned();
                out.push(Event::RunError(RunErrorEvent {
                    base: base(),
                    message,
                    code: Some(code),
                }));
            }
            Some("done") => {
                self.close_thinking(&mut out);
                self.close_text(&mut out);
                self.terminal = true;
                let result = self.paused.take().map(|p| json!({ "paused": p }));
                out.push(Event::RunFinished(RunFinishedEvent {
                    base: base(),
                    thread_id: ThreadId::new(&self.thread_id),
                    run_id: RunId::new(&self.run_id),
                    result,
                }));
            }
            _ => {}
        }
        out
    }

    /// Close any open spans and open tool calls, then emit terminal `RUN_FINISHED` with `result.paused`.
    pub fn interrupt(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        if self.terminal {
            return out;
        }
        self.close_thinking(&mut out);
        self.close_text(&mut out);
        self.close_open_tools(&mut out);
        self.terminal = true;
        let paused = paused_value("stopped", self.applied_count, None);
        out.push(Event::RunFinished(RunFinishedEvent {
            base: base(),
            thread_id: ThreadId::new(&self.thread_id),
            run_id: RunId::new(&self.run_id),
            result: Some(json!({ "paused": paused })),
        }));
        out
    }

    /// Close any open spans and emit terminal `RUN_ERROR` with code `"cancelled"`.
    pub fn cancel(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        if self.terminal {
            return out;
        }
        self.close_thinking(&mut out);
        self.close_text(&mut out);
        self.close_open_tools(&mut out);
        self.terminal = true;
        out.push(Event::RunError(RunErrorEvent {
            base: base(),
            message: "Run cancelled".to_owned(),
            code: Some("cancelled".to_owned()),
        }));
        out
    }

    /// Close any open spans and emit terminal `RUN_ERROR` if the stream ended without a terminal event.
    pub fn finish_eof(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        if self.terminal {
            return out;
        }
        self.close_thinking(&mut out);
        self.close_text(&mut out);
        self.close_open_tools(&mut out);
        self.terminal = true;
        out.push(Event::RunError(RunErrorEvent {
            base: base(),
            message: "The reply ended unexpectedly.".to_owned(),
            code: Some("failed".to_owned()),
        }));
        out
    }
}

impl Store {
    /// The stored messages of coworker `id`'s conversation, at most the history cap (the newest
    /// when there are more). [`Error::NotFound`] for an unknown id, which includes another
    /// account's: the store is the signed-in account's own directory. A coworker without a backing
    /// conversation, or whose chat has no transcript yet, has no messages.
    pub fn conversation(&self, id: &str) -> Result<Vec<JValue>, Error> {
        let (_, specialist) = self.get_specialist(id)?;
        let (Some(backing), Some(chat)) = (self.backing(), specialist.chat_id.as_deref()) else {
            return Ok(Vec::new());
        };
        let current = server_projects::transcript::read(&backing.data_dir, &backing.user_id, chat)
            .map_err(|e| Error::Io(std::io::Error::other(format!("transcript: {e:?}"))))?;
        let JValue::Arr(mut messages) = current.history else {
            return Ok(Vec::new());
        };
        let cap = server_projects::transcript::HISTORY_CAP;
        if messages.len() > cap {
            messages.drain(..messages.len() - cap);
        }
        Ok(messages)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod live_tests {
    use super::*;
    use js_json::wtf16;

    #[test]
    fn live_translator_maps_thinking_tools_page_save_and_done() {
        let mut tr = LiveTranslator::new("spec-1", "run-1");
        let mut all = vec![tr.start_event()];
        let page_json = serde_json::json!({
            "type": "tool_result",
            "index": 0,
            "name": "space_page_save",
            "text": serde_json::json!({
                "pageId": "p1",
                "spaceId": "s1",
                "title": "T",
                "link": "/spaces/s1/p1"
            }).to_string()
        })
        .to_string();
        let lines = [
            r#"{"type":"reasoning","text":"Plan "}"#,
            r#"{"type":"tool","index":0,"name":"space_page_save","args":{"title":"T","content":"C"}}"#,
            page_json.as_str(),
            r#"{"type":"delta","text":"Saved."}"#,
            r#"{"type":"done","model":"m"}"#,
        ];
        for line in lines {
            let v = wtf16::parse(line).unwrap();
            all.extend(tr.push(&v));
        }
        assert!(tr.is_terminal());
        let kinds: Vec<String> = all
            .iter()
            .map(|e| {
                serde_json::to_value(e).unwrap()["type"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(
            kinds,
            vec![
                "RUN_STARTED",
                "THINKING_START",
                "THINKING_TEXT_MESSAGE_START",
                "THINKING_TEXT_MESSAGE_CONTENT",
                "THINKING_TEXT_MESSAGE_END",
                "THINKING_END",
                "TOOL_CALL_START",
                "TOOL_CALL_ARGS",
                "TOOL_CALL_END",
                "TOOL_CALL_RESULT",
                "CUSTOM",
                "TEXT_MESSAGE_START",
                "TEXT_MESSAGE_CONTENT",
                "TEXT_MESSAGE_END",
                "RUN_FINISHED",
            ]
        );
    }

    #[test]
    fn live_translator_cancel_closes_open_text_and_emits_cancelled() {
        let mut tr = LiveTranslator::new("spec-1", "run-1");
        let v = wtf16::parse(r#"{"type":"delta","text":"Partial"}"#).unwrap();
        let evs = tr.push(&v);
        assert_eq!(evs.len(), 2);
        let cancel = tr.cancel();
        assert!(tr.is_terminal());
        let last = serde_json::to_value(cancel.last().unwrap()).unwrap();
        assert_eq!(last["type"], "RUN_ERROR");
        assert_eq!(last["code"], "cancelled");
        assert_eq!(
            serde_json::to_value(&cancel[0]).unwrap()["type"],
            "TEXT_MESSAGE_END"
        );
        assert!(tr.cancel().is_empty());
    }

    #[test]
    fn live_translator_interrupt_closes_open_spans_and_emits_paused() {
        let mut tr = LiveTranslator::new("spec-1", "run-1");
        let tool_res =
            wtf16::parse(r#"{"type":"tool_result","index":0,"name":"read","text":"ok"}"#).unwrap();
        let _ = tr.push(&tool_res);
        let delta = wtf16::parse(r#"{"type":"delta","text":"Partial"}"#).unwrap();
        let _ = tr.push(&delta);
        let paused = tr.interrupt();
        assert!(tr.is_terminal());
        assert_eq!(
            serde_json::to_value(&paused[0]).unwrap()["type"],
            "TEXT_MESSAGE_END"
        );
        let last = serde_json::to_value(paused.last().unwrap()).unwrap();
        assert_eq!(last["type"], "RUN_FINISHED");
        assert_eq!(last["result"]["paused"]["reason"], "stopped");
        assert_eq!(last["result"]["paused"]["applied"], 1);
        assert!(tr.interrupt().is_empty());
    }

    #[test]
    fn live_translator_large_tool_index_does_not_overflow() {
        let mut tr = LiveTranslator::new("spec-1", "run-1");
        let max_idx = usize::MAX as f64;
        let ev = wtf16::parse(&format!(
            r#"{{"type":"tool","index":{max_idx},"name":"read"}}"#
        ))
        .unwrap();
        let out = tr.push(&ev);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn live_translator_interrupt_closes_open_and_pending_tools_before_run_finished() {
        // Call awaiting approval -> INTERRUPT(not_run) before RUN_FINISHED.
        let mut tr = LiveTranslator::new("spec-1", "run-1");
        let tool =
            wtf16::parse(r#"{"type":"tool","index":0,"name":"space_page_save","args":{"a":1}}"#)
                .unwrap();
        let pending = wtf16::parse(
            r#"{"type":"tool_pending","id":"q-1","index":0,"name":"space_page_save"}"#,
        )
        .unwrap();
        assert!(!tr.push(&tool).is_empty());
        assert!(!tr.push(&pending).is_empty());
        let out = tr.interrupt();
        let types: Vec<String> = out
            .iter()
            .map(|e| {
                serde_json::to_value(e).unwrap()["type"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(types, vec!["INTERRUPT", "RUN_FINISHED"]);
        let int_v = serde_json::to_value(&out[0]).unwrap();
        assert_eq!(int_v["reason"], "not_run");
        assert_eq!(int_v["toolCallId"], "run-1-call-0");

        // Call mid-args -> TOOL_CALL_END + INTERRUPT(not_run) before RUN_FINISHED.
        let mut tr2 = LiveTranslator::new("spec-1", "run-2");
        tr2.open_tools.push(OpenTool {
            index: 0,
            call_id: ToolCallId::new("run-2-call-0"),
            name: "read".to_owned(),
            args_ended: false,
        });
        let out2 = tr2.interrupt();
        let types2: Vec<String> = out2
            .iter()
            .map(|e| {
                serde_json::to_value(e).unwrap()["type"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(types2, vec!["TOOL_CALL_END", "INTERRUPT", "RUN_FINISHED"]);
        let int_v2 = serde_json::to_value(&out2[1]).unwrap();
        assert_eq!(int_v2["reason"], "not_run");
        assert_eq!(int_v2["toolCallId"], "run-2-call-0");
    }
}
