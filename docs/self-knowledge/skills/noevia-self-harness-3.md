---
name: noevia-self-harness-3
description: How a chat turn runs: the loop, tool rounds, approvals, skills, limits (part 3 of 3)
version: 3632354d
---

# How a chat turn runs: the loop, tool rounds, approvals, skills, limits

## Module chat-turn/lib.rs
_source: rs/crates/chat-turn/src/lib.rs_

The native chat turn (track R8): noevia-core's `chat.cjs` turn from the point core hands a prepared
turn off (rust-chat-native.cjs, the `prepared` frame) to its saved end, replayed against recorded
Node turns (`tests/record_turns.cjs`, `tests/native_turns.rs`). Nothing calls it yet: the front's
executor, behind a per-account switch that is off by default, is the next step.

- [`prepared`]: the hand-off frame, read strictly; [`handoff`]: core's stream split into frames until it;
- [`native`]: the continuation: the model's lease, the runtime limit and the context fit, the rounds
(request with reasoning effort and thinking cap, stream, fallback, tool rounds), the close and the
title; [`host`] is what it asks of the process that runs it;
- [`egress`]: an external or cloud-route turn's per-call egress gate and cloud hold (#844);
- [`gate`]: one tool call through the per-call permission gate; [`skills`]: the instruction skills' checks;
[`taint`]: the provenance policy's store and write check (#769);
- [`after`]: what a turn keeps when it ends (the interrupted reply, the partial);
- [`round`], [`sse`], [`cap`], [`effort`]: a model round's stream, its lines, the thinking cap, the
request's reasoning effort;
- [`record`]: the turn record and the partial file's entry; [`title`]: the generated title;
[`helpers`]: the search-query cleaner, the announced-action check, the final-answer helpers and the
tool route notes; [`reduce`]: a tool result compacted for the model; [`sources`]: the injected
files an answer drew on (#1793);
- [`sink`] and [`event`]: the stream's order rule, and typed events for tests; [`guard`]: the stream
guard for tool-call arguments; [`js`]: JavaScript string and object semantics.

Every behaviour is proven by fixtures recorded from the Node code; each generator has a `--check`
mode that records again at the pinned core (`tests/oracle-core.ref`) and compares bytes (CI runs them
from `.github/workflows/chat-turn.yml`, which comes with the front's wiring). Named differences are
listed in each module's doc.

## Module chat-upstream/lib.rs
_source: rs/crates/chat-upstream/src/lib.rs_

The provider call path of a native chat turn: what noevia-core `chat.cjs` does between the
settled route and the first byte sent to the provider (lines ~1009-1440 and the call sites at
~1911/2116/2277), in Rust, for the turns `rust-chat-native.cjs` still refuses as `provider` and
`provider-key`.

- [`target`]: the upstream address (`upstreamUrl`), the member-own-provider rule and
`ssrf.cjs` `endpointApproved`, which fetch carries the call (direct, an Inference machine, the
sign-in broker), the bearer rule of `providerHeaders`, and the texts Node answers with.
- [`binding`]: the turn-bound call binding (track R8 decision 19's design): what the cut pins
(user, provider, address, row fingerprint, model, chat key, expiry), a MAC'd token for it,
and the per-request re-check against the row as it is now (fail closed on a changed row).
- [`envelope`]: the response headers that may cross a relay (an allowlist) and the upstream
status envelope, so a relay's own refusal is never read as the provider's.
- [`plan`]: one request as the host sends it (method, headers rebuilt from the key as it is now,
redirects refused, the call site's deadline).
- [`relay`]: one relayed request as a pure decision (shape, token, expiry, re-check, pinned
model, request), with typed refusals and the transport-error answer.
- [`refusal`]: the `provider`/`provider-key` checks of `refusal()` and what a front that runs
this path (a future `providers` caps token) may lift: external rows only, never machines,
the sign-in provider or a route target in this slice.

- [`host`]: the native turn's host for a provider-row turn: wraps the front's host, sends each request to
the bound address with the row's key as it is now, re-checks the binding first, never sends the local
lease, refuses redirects, and skips the local model manager as chat.cjs does for a non-default row.
- [`cut`]: what a front calls once at the cut (resolve, then bind) and before each request (the re-check's
facts by the same rules).
- [`limit`]: the runtime limit of a provider-row turn (`hostedLimit`: the row's stated context, else the
hosted default), which a provider-row frame must carry.

Nothing calls this crate yet: production behaviour is unchanged until a front wires it behind
a caps token core also understands.

## Module context-fit/lib.rs
_source: rs/crates/context-fit/src/lib.rs_

core chat-context.cjs's context rules, sampling-presets.cjs and thinking-budget.cjs's numbers
(`tests/differential.rs`, recorded by `tests/fixtures/record.cjs`).

- [`tokens`]: the deliberately conservative estimate, never tokenizer output.
- [`measure`], [`apply_summary`], [`valid_tool_groups`], [`shrink_tool_results`],
[`keep_head_and_tail`]: the pure parts of the fit.
- [`compact_continuation`]: the transient compaction between tool rounds.
- [`prepare`]: the fit of a whole turn with its saved summary. The caller keeps the saved state (the
`context-<hash>.json` file) and supplies the summariser, so this crate does no I/O and no model call.
- [`sampling`] and [`thinking`].

Deep research uses [`tokens`] only; the rest is here for the chat turn, proved against Node now.

## Module mcp-client/lib.rs
_source: rs/crates/mcp-client/src/lib.rs_

The pure parts of noevia-core's `server/mcp.cjs` (the streamable-http MCP client), in Rust.

What is here:

- the protocol constants and timeouts (`PROTOCOL_VERSION`, `CLIENT_INFO`, the `rpc` and
`listTools`/`callTool`/`disconnect` defaults, `MAX_RESPONSE_BYTES`);
- [`positive_env`]: `positiveEnv`, the reader of the list budgets;
- [`built_in_headers`]: `withBuiltInHeaders`, which drops the reserved headers a caller
supplies (so a caller cannot forge the protocol or session headers);
- the request bodies: [`initialize_request`], [`initialized_notification`],
[`list_tools_request`], [`call_tool_request`];
- [`ListBudget`] and [`next_cursor`]: the page and byte budget of `listTools`;
- [`result_to_text`]: `resultToText`, which flattens a tool result for the model.

What is NOT here, and stays on the caller's side until the transport is ported: the HTTP
round trip, the session id, the reply framing (`mcp-frame` already does that), per-user
credentials, the public-only connect for directory servers, error messages that carry server
text, and the decision that a session is never cached (per-user, see `mcp.cjs` lines 233-245).

[`ToolResult::structured_json`] is the caller's `JSON.stringify` of `structuredContent`. It is
taken as text on purpose: `serde_json`'s map sorts keys, and JSON.stringify keeps insertion
order, so this crate must not re-serialise a value it parsed.

Lengths and trimming follow JavaScript: `String.prototype.trim` over the ECMAScript
whitespace set, not `str::trim`.

