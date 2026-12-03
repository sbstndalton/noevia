//! One pure per-call tool egress gate and cloud hold for a chat turn (#844 PR-A): what noevia-core
//! `server/chat.cjs` decides for every tool call and every tool result of a turn that answers
//! through an external provider or a cloud route, so the native executor can run those turns.
//! Nothing calls it yet (PR-B wires it into `chat-turn`).
//!
//! # The per-call gate ([`check_call`]), in Node's order
//!
//! chat.cjs `egressToolRefusal(userId, name, rawArgs)` (`:1071-1075`), asked after the
//! tool-exchange checks and the oversized-call refusal and before the account's tool policy
//! (`:2534`), and on the pre-run path before anything runs (`:1934`):
//!
//! | # | When | Verdict | Text |
//! |---|---|---|---|
//! | 1 | ungranted cloud route (`routeTarget.route === 'cloud' && hybridUngranted`) and the tool reads private data (`isPrivateTool`: `read_project_file`, or offered by a box off `CLOUD_SAFE_BOXES`: Diary, Nextcloud, Drive, MCP, project sources…) | refuse | P1 ([`private_data_refusal`]) |
//! | 1b | ungranted cloud route and the name is unknown to the turn's catalogue (not private, not offered by any box) | refuse | P1. **Named difference:** Node lets it through (unknown is not private); Rust refuses (Overseer decision 2, 2026-12-03) |
//! | 2 | the provider is not external (not `external:true`, not `chatgpt-oauth`, not a trial-terms host, and known to be none of these) and no cloud route | allow | |
//! | 3 | `diary_*` on an external provider or cloud route | refuse | E1 (provider-egress) |
//! | 4 | `nc_webdav_*` there, and the Diary folder cannot be worked out (no storage connection, no `corpusRoot`, a non-ASCII or non-inert connection) | refuse | E2 |
//! | 5 | `nc_webdav_*` there: unreadable arguments, a file by id, a search with no folder, no path, a path in the Diary folder, a folder containing it | refuse | E3-E7 |
//! | 6 | anything else | allow | |
//!
//! Rows 2-6 are [`provider_egress::tool_refusal`], the crate core's `dav-parse.wasm` runs for
//! `provider-egress.cjs`, so Node and Rust share one source of truth. A cloud route's row is sent
//! as external (`{ ...routeTarget.row, external: true }`, chat.cjs `:1045`), an unknown answer is
//! external ([`provider_egress::external_strict`]), and the frame's own `external` verdict can only
//! add refusals. The audit on any refusal is `tool.denied` with reason [`AUDIT_REASON`]. The
//! stream-guard schema check `evaluateToolCall` runs first in Node is off in code with no schema
//! registered (#516) and is not ported (its hook point is before row 2). Node's fault text (the
//! wasm faulting) has no Rust counterpart: the crate cannot fault.
//!
//! # The cloud hold ([`TurnEgress::hold`], [`CloudHold`])
//!
//! chat.cjs `holdForCloud` (`:1032-1044`, #779 F2, #1592): on a cloud route only (granted or not;
//! not a plain external row), the first tool result that is a `diary[_-]` tool's or that
//! routing-modes' pre-rules flag (the health rule only for a tool that is not positively public) is
//! held and ends the exchange; nothing after it is checked again. Moved here from chat-prepare
//! ([`pre_rules`]), which re-exports it.
//!
//! # Fail closed
//!
//! An unknown external answer is external; no storage projection closes storage (E2); an unknown
//! tool on an ungranted cloud route is refused (P1); [`cloud_allowed`] is false without a cloud
//! routing verdict.
//!
//! Recorded in `tests/fixtures/node-egress-gate.v1.json`, written by `tests/record_egress_gate.cjs`
//! from chat.cjs's own lines at `tests/oracle-core.ref` with the real `provider-egress.cjs` and
//! `dav-parse.wasm`. One named difference (row 1b), marked in the fixture.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;

pub mod pre_rules;

pub use pre_rules::{pre_rule, tool_result_flag, CloudHold, Held};
pub use prompt_framing::json::Value;
pub use provider_egress::{Provider, Storage};

/// The audit reason of a refused call (`tool.denied`, chat.cjs `:2536`), for P1 and E1-E7 alike.
pub const AUDIT_REASON: &str = "external-provider-diary";

/// tools-mode.cjs `PRIVATE_CORE_TOOLS`: private even though its box (`core`) is cloud-safe.
pub const PRIVATE_CORE_TOOLS: [&str; 1] = ["read_project_file"];

/// The system note an ungranted cloud route gets when private tools were taken off it
/// (`privateStripped`, chat.cjs `:2176`).
pub const PRIVATE_TOOLS_NOTE: &str = "Tools that read the person's own files, Nextcloud or Google Drive are not available in this reply. If the task needs them, say so and suggest switching this chat to a local model. Do not guess at file contents.";

/// The routing verdict of a turn (`routeTarget`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Route {
    /// No route target: routing modes did not choose (the turn's own provider answers).
    #[default]
    None,
    /// `route: 'local'`.
    Local,
    /// `route: 'cloud'`; `hybrid_ungranted`: `hybridUngranted === true` (no allowCloud, remembered
    /// or user-choice grant).
    Cloud { hybrid_ungranted: bool },
}

/// What the executor knows of a turn's egress, from the frame core (or native prepare) builds
/// before the cut.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnEgress {
    /// The frame says the provider is external. [`check_call`] also works it out itself from the
    /// provider row and the route; any of them makes the turn external.
    pub external: bool,
    /// The routing verdict.
    pub route: Route,
    /// `privateStripped`: private toolboxes were taken off this ungranted cloud route.
    pub private_stripped: bool,
    /// Names chat.cjs `isPrivateTool` marks (over `allToolboxes()`).
    pub private_tools: BTreeSet<String>,
    /// Names chat.cjs `isPublicTool` marks (positively public, for the hold's health rule).
    pub public_tools: BTreeSet<String>,
    /// Every name the turn's toolbox catalogue (`allToolboxes()`) offers. A name in none of the
    /// three sets is unknown, and refused on an ungranted cloud route.
    pub known_tools: BTreeSet<String>,
}

/// The gate's answer for one tool call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// Not run: `text` is the tool result the model and the user see; `audit` the `tool.denied`
    /// reason ([`AUDIT_REASON`]).
    Refuse {
        text: String,
        audit: &'static str,
    },
}

impl Verdict {
    pub fn refused(&self) -> bool {
        matches!(self, Verdict::Refuse { .. })
    }
}

impl TurnEgress {
    /// `routeTarget?.route === 'cloud'`.
    pub fn cloud_route(&self) -> bool {
        matches!(self.route, Route::Cloud { .. })
    }

    /// chat.cjs `cloudUngranted()`.
    pub fn cloud_ungranted(&self) -> bool {
        matches!(
            self.route,
            Route::Cloud {
                hybrid_ungranted: true
            }
        )
    }

    /// chat.cjs `isPrivateTool(name)`, with the core reader always private.
    pub fn is_private(&self, name: &str) -> bool {
        PRIVATE_CORE_TOOLS.contains(&name) || self.private_tools.contains(name)
    }

    /// chat.cjs `isPublicTool(name)`; never true for a private name.
    pub fn is_public(&self, name: &str) -> bool {
        !self.is_private(name) && self.public_tools.contains(name)
    }

    /// Offered by the turn's catalogue (or classified by the frame at all).
    pub fn is_known(&self, name: &str) -> bool {
        self.known_tools.contains(name) || self.is_private(name) || self.public_tools.contains(name)
    }

    /// chat.cjs `holdForCloud(name, text)` for this turn: `Some` when this result is held.
    pub fn hold(&self, hold: &mut CloudHold, name: &str, text: &str) -> Option<Held> {
        hold.hold(self.cloud_route(), name, text, self.is_public(name))
    }

    /// The private-tools system note this turn's rounds carry ([`PRIVATE_TOOLS_NOTE`]), if any.
    pub fn system_note(&self) -> Option<&'static str> {
        (self.cloud_ungranted() && self.private_stripped).then_some(PRIVATE_TOOLS_NOTE)
    }
}

/// P1 (chat.cjs `:1072-1073`): a private-data tool on an ungranted cloud route.
pub fn private_data_refusal(name: &str) -> String {
    format!("ERROR: {name} reads private data and is not available while this chat answers through a cloud model. It was not run. Do not retry it; tell the user they can switch this chat to a local model.")
}

/// chat.cjs `egressToolRefusal(userId, name, rawArgs)` (see the crate doc for the order).
///
/// `provider`: the projection provider-egress.cjs `providerProjection` makes of the turn's row (a
/// cloud route's row as is: it is forced external here). `raw_args`: the call's arguments as the
/// host has them (a string is parsed, `''` as `{}`). `storage`: the account's storage connection's
/// projection (`storageProjection(authService.getStorage(userId))`, no credentials), `None` when
/// there is no user or no connection, which closes storage to an external provider.
pub fn check_call(
    egress: &TurnEgress,
    provider: Option<&Provider>,
    name: &str,
    raw_args: &Value,
    storage: Option<&Storage>,
) -> Verdict {
    if egress.cloud_ungranted() && (egress.is_private(name) || !egress.is_known(name)) {
        return refuse(private_data_refusal(name));
    }
    let forced;
    let provider = if egress.external || egress.cloud_route() {
        forced = Provider {
            external: true,
            ..provider.cloned().unwrap_or_default()
        };
        Some(&forced)
    } else {
        provider
    };
    let name: Vec<u16> = name.encode_utf16().collect();
    match provider_egress::tool_refusal(provider, &name, raw_args, storage) {
        Some(text) => refuse(String::from_utf16_lossy(&text)),
        None => Verdict::Allow,
    }
}

fn refuse(text: String) -> Verdict {
    Verdict::Refuse {
        text,
        audit: AUDIT_REASON,
    }
}

/// May a model round of this turn go to a cloud model at all (for the slot router's cloud
/// overflow, autorouter PR2)? Only when routing chose a cloud route for it (granted or not: an
/// ungranted route's private tools are refused by [`check_call`] and its results held). A local
/// route (a private or sensitive turn) or no routing verdict is never cloud (fail closed).
pub fn cloud_allowed(egress: &TurnEgress) -> bool {
    egress.cloud_route()
}
