//! #844 PR-B: what the executor runs for a turn that answers through an external provider or a cloud route
//! (chat.cjs `egressToolRefusal`, `holdForCloud`, the private-tools note and the off-box title rule), around
//! [`chat_egress`]. The front builds an [`Egress`] at the cut from the frame's `egress` facts, the runtime tool
//! catalogue ([`chat_egress::TurnEgress::build`], #887 R1), the row's projection and the account's storage
//! projection (no credentials), and hands it to [`crate::native::run_gated`].
//!
//! In Node's order ([`crate::gate`]): the tool-exchange checks, a write after a declined one, the oversized call,
//! then this gate (audited `tool.denied` with reason [`chat_egress::AUDIT_REASON`], codes only), then the account's
//! policy. The pre-run (prefetch) asks the same gate first, unaudited as in chat.cjs, and runs nothing it refuses; a
//! pre-run result the hold flags is not handed on. After every tool result of a round (refused ones too, as
//! chat.cjs calls `holdForCloud` for each), the cloud hold: the first flagged result ends the exchange after the
//! round, with no further upstream request and no final-answer pass, and the reply ends `paused`
//! (`sensitive-tool-result`).

use chat_egress::{Provider, Storage, TurnEgress, Value, Verdict};

/// The `paused` text of a held tool result (chat.cjs `:2873`).
pub const HELD_TEXT: &str =
    "A tool result looks sensitive and was not sent to the cloud model. Switch this chat to local or resend.";

/// One external or cloud-route turn's egress, as the front built it at the cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Egress {
    pub turn: TurnEgress,
    /// provider-egress.cjs `providerProjection` of the turn's row (a cloud route's: forced external).
    pub provider: Provider,
    /// The account's storage connection's projection (`kind`, `corpusRoot`, `baseUrl`; no credentials); `None`
    /// when it could not be read, which closes storage to the turn (E2).
    pub storage: Option<Storage>,
}

impl Egress {
    /// chat.cjs `egressToolRefusal(userId, name, rawArgs)`: the refusal text, or `None` to go on.
    pub fn refusal(&self, name: &str, raw_args: &str) -> Option<(String, &'static str)> {
        let args = Value::Str(raw_args.encode_utf16().collect());
        match chat_egress::check_call(
            &self.turn,
            Some(&self.provider),
            name,
            &args,
            self.storage.as_ref(),
        ) {
            Verdict::Allow => None,
            Verdict::Refuse { text, audit } => Some((text, audit)),
        }
    }
}
