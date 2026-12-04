//! noevia-rs#963 (privacy): the composer's Web chip for a chat turn this front relays to core.
//!
//! The native preparation enforces the chip itself (chat-prepare `offer.rs`, noevia-rs#924): chip OFF offers
//! no web egress box. A turn it does not prepare (any `Outcome::Defer`, e.g. an account with a routing mode,
//! and every turn of an account the native executor does not run) is relayed to core's
//! `/internal/chat/turn`, and core reads no chip: its Automatic toolbox step adds the web search box for a
//! message that asks to search, and its tool gate prefetches `tavily_search`. Core has no request field that
//! removes a box (`turnToolboxes` only adds), so the front holds the line where every such call comes back:
//! core runs each MCP tool call through this front (`NOEVIA_RUST_MCP_CALLS`, mcp_call.rs `execute`), and so
//! does the native executor for a turn core hands back.
//!
//! [`mark`] notes the turn, before it is relayed, with the web egress boxes its body rules out
//! (chat-prepare [`web_egress_off`]: chip OFF, or missing and not picked by an older client's
//! `turnToolboxes`, minus a box the message `@` mentions); the [`Mark`] lives as long as the relay and the
//! answer's body. While a turn of an account is marked, [`refused`] answers a call of that account to a
//! tool of a ruled-out box with the refusal text, and nothing is sent. Calls carry the account, not the turn
//! (core's `/v1/mcp/call` body names no turn), so a second turn of the same account running at the same
//! time (another tab with the chip ON) is refused web egress too until the marked turn ends: fail closed.
//! Turns with the chip ON are never marked, so they behave as before.
use axum::body::{Body, Bytes};
use axum::http::Response;
use chat_prepare::offer::web_egress_off;
use js_json::{wtf16, JValue};
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::task::{Context, Poll};

/// A marked turn: its account, and the web egress boxes it rules out.
type Turn = (String, Vec<&'static str>);
/// The marked turns, by id.
static TURNS: LazyLock<Mutex<HashMap<u64, Turn>>> = LazyLock::new(Mutex::default);
static NEXT: AtomicU64 = AtomicU64::new(0);

/// A relayed turn's note; the account's calls to the boxes it rules out are refused until it is dropped.
#[derive(Debug)]
pub struct Mark(u64);

impl Drop for Mark {
    fn drop(&mut self) {
        turns().remove(&self.0);
    }
}

fn turns() -> std::sync::MutexGuard<'static, HashMap<u64, Turn>> {
    TURNS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The curated boxes (mcp_toolbox_manifest.json, the list core's `buildToolboxManifest` starts from).
static BOXES: LazyLock<Vec<JValue>> =
    LazyLock::new(
        || match js_json::parse(include_str!("mcp_toolbox_manifest.json")) {
            Ok(JValue::Arr(boxes)) => boxes,
            _ => Vec::new(),
        },
    );

/// Whether curated box `id` offers tool `name`.
fn offers(id: &str, name: &str) -> bool {
    BOXES
        .iter()
        .filter(|b| b.get("id").as_str() == Some(id))
        .any(|b| match b.get("tools") {
            JValue::Arr(tools) => tools.iter().any(|t| t.as_str() == Some(name)),
            _ => false,
        })
}

/// Notes a chat turn of `user` with request body `body` before it goes to core. `None` when the body rules
/// out no web egress box (the chip is ON, or every box is `@` mentioned). A body that is not a JSON object
/// is never a turn core runs (its edge refuses it), so it is not marked.
pub fn mark(user: &str, body: &[u8]) -> Option<Mark> {
    let text = std::str::from_utf8(body).ok()?;
    let body = wtf16::parse(text).ok().filter(JValue::is_object)?;
    let message = body.get("message").as_str().unwrap_or("");
    let off = web_egress_off(
        body.get("webChip").as_bool(),
        body.get("turnToolboxes"),
        message,
        &offers,
    );
    if off.is_empty() {
        return None;
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    turns().insert(id, (user.to_owned(), off));
    Some(Mark(id))
}

/// The answer to a call of `user` to tool `name` while a marked turn of `user` rules out a box offering
/// it: the text the model gets, with nothing sent. `None` lets the call run.
pub fn refused(user: &str, name: &str) -> Option<String> {
    let blocked = turns()
        .values()
        .any(|(u, off)| u == user && off.iter().any(|id| offers(id, name)));
    blocked.then(|| {
        format!(
            "ERROR: {name} was not run: Web search is off for this message (the Web chip), so nothing was sent to the web."
        )
    })
}

/// Core's answer `res` with `mark` held until its body is done with (read to its end or dropped): core
/// may still call tools until its last event.
pub fn hold(res: Response<Body>, mark: Option<Mark>) -> Response<Body> {
    match mark {
        Some(mark) => res.map(|body| Body::new(Marked { body, _mark: mark })),
        None => res,
    }
}

struct Marked {
    body: Body,
    _mark: Mark,
}

impl http_body::Body for Marked {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, Self::Error>>> {
        Pin::new(&mut self.body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.body.size_hint()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const USER: &str = "qa-963-unit-user";

    fn body(fields: &str) -> Vec<u8> {
        format!(r#"{{"message":"QA search the web for news",{fields}}}"#).into_bytes()
    }

    #[test]
    fn chip_off_refuses_every_web_tool_of_that_account_until_the_turn_ends() {
        let user = format!("{USER}-off");
        let m = mark(&user, &body(r#""webChip":false"#)).expect("marked");
        for name in [
            "tavily_search",
            "tavily_extract",
            "tavily_research",
            "tavily_crawl",
            "tavily_map",
        ] {
            assert!(refused(&user, name).is_some(), "{name}");
        }
        // Another account, and a tool of no web box, are not this turn's.
        assert_eq!(refused("qa-963-unit-other", "tavily_search"), None);
        assert_eq!(refused(&user, "project_search"), None);
        drop(m);
        assert_eq!(refused(&user, "tavily_search"), None, "the turn ended");
    }

    #[test]
    fn chip_on_is_never_marked() {
        assert!(mark(USER, &body(r#""webChip":true"#)).is_none());
        // An older client with no `webChip` says ON by picking the web search box.
        assert!(mark(USER, &body(r#""turnToolboxes":["web-search"]"#)).is_none());
    }

    #[test]
    fn a_missing_chip_without_the_pick_is_off() {
        let user = format!("{USER}-missing");
        let _m = mark(&user, &body(r#""turnToolboxes":[]"#)).expect("marked");
        assert!(refused(&user, "tavily_search").is_some());
    }

    #[test]
    fn an_at_mention_keeps_only_its_own_box() {
        let user = format!("{USER}-mention");
        let m = mark(
            &user,
            br#"{"message":"QA use @tavily_crawl on the site","webChip":false}"#,
        )
        .expect("web search is still off");
        assert_eq!(refused(&user, "tavily_crawl"), None);
        assert_eq!(refused(&user, "tavily_map"), None);
        assert!(refused(&user, "tavily_search").is_some());
        drop(m);
        assert!(mark(
            &user,
            br#"{"message":"@web-search and @web-crawl","webChip":false}"#
        )
        .is_none());
    }

    #[tokio::test]
    async fn the_mark_lives_as_long_as_the_answer_body() {
        use http_body_util::BodyExt;
        let user = format!("{USER}-held");
        let m = mark(&user, &body(r#""webChip":false"#));
        let res = hold(Response::new(Body::from("{}\n")), m);
        assert!(refused(&user, "tavily_search").is_some(), "held");
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&bytes[..], b"{}\n");
        assert_eq!(
            refused(&user, "tavily_search"),
            None,
            "dropped with the body"
        );
    }

    #[test]
    fn the_manifest_names_the_web_boxes_tools() {
        assert!(offers("web-search", "tavily_search"));
        assert!(offers("web-crawl", "tavily_crawl"));
        assert!(!offers("web-search", "tavily_crawl"));
    }

    #[test]
    fn a_body_that_is_not_an_object_is_not_marked() {
        assert!(mark(USER, b"[1]").is_none());
        assert!(mark(USER, b"\xff").is_none());
    }
}
