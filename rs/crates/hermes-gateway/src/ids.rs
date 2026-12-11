//! Which ids a Hermes response hands to the client, so they can be recorded as the account's own
//! before the client sees them. Shapes as the pinned Hermes returns them (v1.0.0, `2e0157dd`;
//! captured by the private hermes-p1 tools' `check-workspace-policy.sh`).
//!
//! Only fixed, structural places are read. Model output sits inside JSON strings, whose newlines are
//! escaped, so it cannot add an event or a field of its own.

use crate::approvals::{self, Prompt};
use crate::ledger::Kind;
use crate::routes::{Route, RunOp, SessionOp};
use serde_json::Value;

/// A single SSE line longer than this is not read for ids (the ids also arrive in earlier events).
pub const MAX_SSE_LINE: usize = 4 * 1024 * 1024;

type Ids = Vec<(Kind, String)>;

/// Whether a successful response on this route can carry ids in its body.
pub fn body_names_ids(route: &Route) -> bool {
    matches!(
        route,
        Route::ListSessions
            | Route::CreateSession
            | Route::CreateResponse
            | Route::CreateRun
            | Route::Session {
                op: SessionOp::Fork | SessionOp::Chat | SessionOp::ChatStream,
                ..
            }
            | Route::Run { op: RunOp::Get, .. }
    )
}

fn push(out: &mut Ids, kind: Kind, value: Option<&Value>) {
    if let Some(id) = value.and_then(Value::as_str) {
        out.push((kind, id.to_string()));
    }
}

/// Ids in one JSON document (a whole response body, or one SSE `data:` payload).
pub fn from_json(route: &Route, doc: &Value) -> Ids {
    let mut out = Ids::new();
    match route {
        Route::ListSessions => {
            for row in doc
                .get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                push(&mut out, Kind::Session, row.get("id"));
            }
        }
        Route::CreateSession
        | Route::Session {
            op: SessionOp::Fork,
            ..
        } => push(
            &mut out,
            Kind::Session,
            doc.get("session").and_then(|s| s.get("id")),
        ),
        Route::Session {
            op: SessionOp::Chat | SessionOp::ChatStream,
            ..
        } => {
            push(&mut out, Kind::Session, doc.get("session_id"));
            push(&mut out, Kind::Run, doc.get("run_id"));
        }
        Route::CreateResponse => {
            if doc.get("object").and_then(Value::as_str) == Some("response") {
                push(&mut out, Kind::Response, doc.get("id"));
            }
            if doc
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.starts_with("response."))
            {
                push(
                    &mut out,
                    Kind::Response,
                    doc.get("response").and_then(|r| r.get("id")),
                );
            }
        }
        Route::CreateRun => push(&mut out, Kind::Run, doc.get("run_id")),
        Route::Run { op: RunOp::Get, .. } => {
            push(&mut out, Kind::Session, doc.get("session_id"));
        }
        _ => {}
    }
    out
}

/// What one chunk of an event stream handed over.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub ids: Ids,
    pub prompts: Vec<Prompt>,
}

/// Reads an event stream as it passes, line by line.
pub struct SseScanner {
    route: Route,
    line: Vec<u8>,
    /// The current line is too long and is being skipped.
    skipping: bool,
}

impl SseScanner {
    pub fn new(route: Route) -> SseScanner {
        SseScanner {
            route,
            line: Vec::new(),
            skipping: false,
        }
    }

    /// Ids and approval prompts from every line this chunk completes. Call before the chunk is
    /// passed on.
    pub fn feed(&mut self, chunk: &[u8]) -> Found {
        let mut out = Found::default();
        for piece in chunk.split_inclusive(|b| *b == b'\n') {
            let complete = piece.last() == Some(&b'\n');
            if !self.skipping {
                if self.line.len() + piece.len() > MAX_SSE_LINE {
                    self.skipping = true;
                    self.line = Vec::new();
                } else {
                    self.line.extend_from_slice(piece);
                }
            }
            if complete {
                if !self.skipping {
                    self.read_line(&mut out);
                }
                self.line.clear();
                self.skipping = false;
            }
        }
        out
    }

    fn read_line(&self, out: &mut Found) {
        let Some(data) = self.line.strip_prefix(b"data:") else {
            return;
        };
        // Leading space and the trailing CR/LF are JSON whitespace.
        if let Ok(doc) = serde_json::from_slice::<Value>(data) {
            out.ids.extend(from_json(&self.route, &doc));
            out.prompts.extend(approvals::from_json(&self.route, &doc));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn chat_stream() -> Route {
        Route::Session {
            id: "s".into(),
            op: SessionOp::ChatStream,
        }
    }

    #[test]
    fn create_list_run_and_response_shapes() {
        assert_eq!(
            from_json(&Route::CreateSession, &json!({"session":{"id":"api_1"}})),
            vec![(Kind::Session, "api_1".into())]
        );
        assert_eq!(
            from_json(
                &Route::ListSessions,
                &json!({"data":[{"id":"a"},{"id":"b"},{}]})
            ),
            vec![(Kind::Session, "a".into()), (Kind::Session, "b".into())]
        );
        assert_eq!(
            from_json(&Route::CreateRun, &json!({"run_id":"run_1"})),
            vec![(Kind::Run, "run_1".into())]
        );
        assert_eq!(
            from_json(
                &Route::CreateResponse,
                &json!({"object":"response","id":"resp_1"})
            ),
            vec![(Kind::Response, "resp_1".into())]
        );
        assert!(from_json(&Route::Models, &json!({"data":[{"id":"m"}]})).is_empty());
    }

    #[test]
    fn a_stream_split_anywhere_yields_the_ids_once_the_line_is_complete() {
        let text = b"event: run.started\ndata: {\"session_id\":\"s1\",\"run_id\":\"run_1\"}\n\n";
        for cut in 0..text.len() {
            let mut scan = SseScanner::new(chat_stream());
            let (a, b) = text.split_at(cut);
            let mut got = scan.feed(a).ids;
            got.extend(scan.feed(b).ids);
            assert_eq!(
                got,
                vec![(Kind::Session, "s1".into()), (Kind::Run, "run_1".into())],
                "cut {cut}"
            );
        }
    }

    #[test]
    fn text_inside_a_message_is_not_an_event() {
        let mut scan = SseScanner::new(chat_stream());
        let frame = json!({"delta":"x\ndata: {\"run_id\":\"forged\"}\n"}).to_string();
        assert!(scan
            .feed(format!("data: {frame}\n\n").as_bytes())
            .ids
            .is_empty());
    }

    #[test]
    fn an_oversized_line_is_skipped_and_reading_resumes() {
        let mut scan = SseScanner::new(chat_stream());
        assert!(scan.feed(&vec![b'x'; MAX_SSE_LINE + 1]).ids.is_empty());
        let got = scan.feed(b"tail\ndata: {\"run_id\":\"run_2\"}\n").ids;
        assert_eq!(got, vec![(Kind::Run, "run_2".into())]);
    }
}
