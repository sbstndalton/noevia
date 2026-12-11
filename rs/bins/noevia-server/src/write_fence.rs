//! noevia-rs#566: core's write fence at this front's own effect boundary. A write core delegates here (a
//! Drive tool, the coworker page save, an MCP tool call this front runs) carries `writeFence`, core's lease
//! for the call's fence (tool-write-fence.cjs: a late card approval's turn, its expiry and revocation, the
//! call's cancellation, a chat-wide grant's dispatch window). Core checked it as it sent the call; this
//! front then awaits its own credentials and connections, and may retry, so it asks core again
//! (`POST /internal/chat/tools/fence {id}` -> `{open}`) right before every effect it performs, each retry
//! included, and performs it only on `open: true`. A write refused that way answers 409 `{fenced: true}`
//! ([`FENCED_STATUS`]), which core reads as the fence's refusal: not run.
//!
//! noevia#3114: fail closed. core takes a lease for every send to this front (tool-write-fence.cjs `send`, a
//! send outside any approval fence included), so a write-class request on an internal route without `writeFence`
//! (a Drive write tool, the coworker page save, an MCP call core marked `write`) is not one core sent: it is
//! refused with [`FENCED_STATUS`] `{fenced: true, error: "missing writeFence"}` ([`missing_answer`]), never run
//! unfenced. Reads may still come without one ([`open`] of `None`), and this front's own executor
//! (tool_runner.rs) composes its fence itself.
//!
//! noevia#3059: this front lists `rust-write-fence-v1` in `--features` ([`crate::FEATURES`]); the web supervisor
//! confirms it to core (`NOEVIA_FRONT_WRITE_FENCE=1`), and core delegates a write only to a front so confirmed
//! (tool-write-fence.cjs `delegate`), because an older front would ignore the lease and run the write.

use js_json::JValue;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// core's `FENCE_PATH` (tool-write-fence.cjs).
pub const FENCE_PATH: &str = "/internal/chat/tools/fence";
/// The status of a write refused at a closed fence (core `FENCED_STATUS`).
pub const FENCED_STATUS: u16 = 409;
/// What a Drive or MCP route answers instead of a reply once a send was refused at a closed fence.
pub const FENCED: &str = "fenced";
/// noevia#3114: the error of a write-class internal request that came without `writeFence`.
pub const MISSING: &str = "missing writeFence";
/// A fence check that does not answer within this is a closed fence.
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

type Check = dyn Fn() -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync;

/// One call's fence, checked right before each of its effects ([`Self::open`]).
#[derive(Clone)]
pub struct WriteFence {
    check: Arc<Check>,
    refused: Arc<AtomicBool>,
}

impl std::fmt::Debug for WriteFence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WriteFence")
            .field("refused", &self.refused())
            .finish_non_exhaustive()
    }
}

impl WriteFence {
    pub fn new(
        check: impl Fn() -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            check: Arc::new(check),
            refused: Arc::new(AtomicBool::new(false)),
        }
    }

    /// The body's `writeFence` lease: `Ok(None)` when it has none, `Err` for one that is not 32 hex digits.
    pub fn lease(body: &JValue) -> Result<Option<String>, &'static str> {
        match body.get("writeFence") {
            JValue::Null | JValue::Undefined => Ok(None),
            JValue::Str(id) if is_lease(id) => Ok(Some(id.clone())),
            _ => Err("invalid writeFence"),
        }
    }

    /// noevia#3114: the lease of a write-class request: `Err(`[`MISSING`]`)` when the body has none, `Err` for a
    /// malformed one. A write-class internal request never runs unfenced.
    pub fn required_lease(body: &JValue) -> Result<String, &'static str> {
        Self::lease(body)?.ok_or(MISSING)
    }

    /// Lease `id`, asked of core's fence bridge. A front without core (no `app`) has every check closed.
    pub fn of_core(app: Option<Arc<crate::App>>, id: String) -> Self {
        Self::new(move || {
            let (app, id) = (app.clone(), id.clone());
            Box::pin(async move {
                let Some(app) = app else { return false };
                // `id` is 32 hex digits ([`WriteFence::lease`]): nothing in it to escape.
                let body = format!(r#"{{"id":"{id}"}}"#);
                match app
                    .config
                    .research
                    .node_call_text(FENCE_PATH, body, CHECK_TIMEOUT)
                    .await
                {
                    Some((200, bytes)) => js_json::parse(&String::from_utf8_lossy(&bytes))
                        .is_ok_and(|v| v.get("open").as_bool() == Some(true)),
                    _ => false,
                }
            })
        })
    }

    /// The body's fence, if it carries a lease: `Err` for a malformed one.
    pub fn from_body(
        app: Option<Arc<crate::App>>,
        body: &JValue,
    ) -> Result<Option<Self>, &'static str> {
        Ok(Self::lease(body)?.map(|id| Self::of_core(app, id)))
    }

    /// Whether the effect about to be performed may be: asked anew each time, nothing awaited after it but the
    /// effect itself. A closed answer is remembered ([`Self::refused`]).
    pub async fn open(&self) -> bool {
        let open = (self.check)().await;
        if !open {
            self.refused.store(true, Ordering::SeqCst);
        }
        open
    }

    /// Whether a check answered closed: the route then answers [`FENCED_STATUS`].
    pub fn refused(&self) -> bool {
        self.refused.load(Ordering::SeqCst)
    }
}

/// core's lease ids: 32 lowercase hex digits.
pub fn is_lease(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// noevia#3114: the answer to a write-class internal request without `writeFence`: [`FENCED_STATUS`] with this
/// body, which core reads as not run (`refusedByFront`).
pub fn missing_answer() -> JValue {
    JValue::obj([
        ("fenced", JValue::Bool(true)),
        ("error", JValue::Str(MISSING.into())),
    ])
}

/// [`WriteFence::open`] for an optional fence (none: nothing to check). Only for reads and this front's own
/// executor: a write-class internal request has a fence ([`WriteFence::required_lease`], noevia#3114).
pub async fn open(fence: Option<&WriteFence>) -> bool {
    match fence {
        Some(f) => f.open().await,
        None => true,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_lease_is_32_lowercase_hex_digits() {
        let body = |v: &str| js_json::parse(v).unwrap();
        assert_eq!(WriteFence::lease(&body("{}")), Ok(None));
        assert_eq!(WriteFence::lease(&body(r#"{"writeFence":null}"#)), Ok(None));
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            WriteFence::lease(&body(&format!(r#"{{"writeFence":"{id}"}}"#))),
            Ok(Some(id.to_string()))
        );
        for bad in [
            r#""ABCDEF0123456789ABCDEF0123456789""#,
            r#""abc""#,
            "1",
            "true",
        ] {
            assert!(WriteFence::lease(&body(&format!(r#"{{"writeFence":{bad}}}"#))).is_err());
        }
    }

    #[test]
    fn a_write_class_request_without_a_lease_is_refused() {
        let body = |v: &str| js_json::parse(v).unwrap();
        assert_eq!(WriteFence::required_lease(&body("{}")), Err(MISSING));
        assert_eq!(
            WriteFence::required_lease(&body(r#"{"writeFence":null}"#)),
            Err(MISSING)
        );
        assert_eq!(
            WriteFence::required_lease(&body(r#"{"writeFence":"abc"}"#)),
            Err("invalid writeFence")
        );
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            WriteFence::required_lease(&body(&format!(r#"{{"writeFence":"{id}"}}"#))),
            Ok(id.to_string())
        );
        let answer = missing_answer();
        assert_eq!(answer.get("fenced").as_bool(), Some(true));
        assert_eq!(answer.get("error").as_str(), Some(MISSING));
    }

    #[tokio::test]
    async fn a_closed_check_is_remembered() {
        let fence = WriteFence::new(|| Box::pin(async { false }));
        assert!(!fence.refused());
        assert!(!open(Some(&fence)).await);
        assert!(fence.refused());
        assert!(open(None).await);
    }

    #[tokio::test]
    async fn without_core_every_check_is_closed() {
        let fence = WriteFence::of_core(None, "0".repeat(32));
        assert!(!fence.open().await);
    }
}
