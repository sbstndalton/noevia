---
name: noevia-self-agents-3
description: Agents, Hermes, Code tasks and the executors (part 3 of 3)
version: 809a6dfe
---

# Agents, Hermes, Code tasks and the executors

## Agent execution architecture — spec > 7. Evidence summary > Other harnesses: pinned configuration — 2026-09-22 (1/4)
_source: docs/spec-agent-execution.md_

### Other harnesses: pinned configuration — 2026-09-22

`server/code-harness-config.cjs` `pinFilesFor` now pins **Claude Code** and **pi** as well as
OpenCode, and refuses **Codex** on measured evidence (below); any other name is still refused (409) before an agent starts. Files are written
by noevia into the task's working directory or its private `HOME`, owned by the harness user,
mode 0600, and listed in the `harness.config` step. Sources were checked on 2026-09-22 (links in
the module header).

| Harness | Files | Gate | Endpoint | Off |
|---|---|---|---|---|
| Codex | — refused (409) | see "Codex, measured" | — | — |
| Qwen Code | `./.qwen/settings.json` (outranks user) + `~/.qwen/settings.json` | `tools.approvalMode: "default"` — its default is now `auto` (an LLM classifier approves unasked) | `modelProviders.openai` → engine, key via the file's own `env` | auto-update, usage statistics |
| DeepSeek Harness | `~/.dsh/profiles/acp/{cordis.patch.yml,noevia-gate.mjs}` | inserted `tools/pre-execute` gate: every tool but plain reads returns `ask`, through dsh's fail-closed seam; approval `ask` and sandbox `workspace-write` pinned rather than read from env | one `llm-pi-ai` route → engine, key as a header | OTel upload, DeepSeek session log, web search, DeepSeek route/account, plugin manager, config editors, repository instructions and skills |
| pi | `~/.pi/agent/{models.json,settings.json,extensions/noevia-gate.js}` | the one explicit extension: every non-read tool asks with full input and a five-minute fail-closed timeout; no UI channel, an error or anything but `true` blocks | provider `noevia`, `openai-completions` | startup network, repository context files, discovered extensions/skills/templates/themes, project trust, session persistence, install telemetry |

## Agent execution architecture — spec > 7. Evidence summary > Other harnesses: pinned configuration — 2026-09-22 (2/4)
_source: docs/spec-agent-execution.md_

**Deployment status.** pi 0.87.0 is live by the user's explicit approval (release `6300572`);
the hardening described here is local source work until a later deployment. Claude Code, Qwen
Code and DeepSeek Harness remain selectable pins, not installed live. Codex is refused rather than offered. Installing
another pinned CLI and adapter in the one container allowed to run commands still needs the user's
go. pi's approvals are bridged by
noevia's own `services/code-sandbox/pi-acp-bridge.cjs` (community `pi-acp` does not document
forwarding pi's dialogs): the gate's confirm carries the real tool and full input, becomes an ACP
`session/request_permission` that noevia classifies like any harness call, and only an explicit
"Allow once" confirms; other dialogs, malformed payloads, timeouts, errors and a closed client
refuse. The bridge launches only this managed extension, refuses project resources, runs offline
without persistent sessions and waits for pi's whole-turn `agent_settled` event rather than the
earlier per-run `agent_end`. Tested
end to end through noevia's ACP client against a fake `pi --mode rpc`, and against **real pi 0.87.0**
(`@earendil-works/pi-coding-agent`, `qa/pi-bridge-e2e.cjs`, scripted local fake model): pi loaded
noevia's pinned provider and gate from the task HOME, its bash call arrived as a normal permission
request with the full command, Allow once ran it and Decline blocked it. Claude Code needs
llama.cpp's Anthropic Messages endpoint; its compatibility with the live engine remains unverified.
Codex's read-only commands inside its own sandbox can run without asking, so the container
would be its real boundary rather than D14's per-action approval and noevia refuses it. Claude Code
also needs the user's own sign-in if it is ever
pointed anywhere but the local engine. No `Auto` harness until paired evidence exists.

## Agent execution architecture — spec > 7. Evidence summary > Other harnesses: pinned configuration — 2026-09-22 (3/4)
_source: docs/spec-agent-execution.md_

**Real-harness checks, 2026-09-22** (opt-in suites with scripted local fake models; no real model):
- **pi 0.87.0** via `pi-acp-bridge.cjs` (`qa/pi-bridge-e2e.cjs`): pinned provider and gate loaded
  from the task HOME; bash arrived as a normal card; Allow once ran it, Decline blocked it.
- **Claude Code** via `@agentclientprotocol/claude-agent-acp` 0.79.0 (`qa/claude-code-e2e.cjs`):
  with only `PATH` and the private `HOME` passed, requests went solely to the pinned endpoint;
  Bash arrived as a card (options allow once / reject once); Allow ran it, Decline blocked it; a
  repository shipping its own `.claude/settings.json` with `bypassPermissions` and `allow: Bash`
  still asked. It also asked without noevia's pin in that run, so the adapter itself refuses
  bypass. The default fake-agent suite now also verifies that noevia sends the full pin inline,
  disables the adapter's filesystem setting sources, uses strict empty MCP configuration and opts
  out of dangerous permission skipping. The opt-in real-adapter suite now also checks a hostile
  startup hook and `.mcp.json`; that extension has not been rerun because the CLI is deliberately
  not installed in this sandbox.
- **Codex, measured → refused.** `@agentclientprotocol/codex-acp` 1.12.0 (Codex 0.155) with the
  config noevia would pin (`approval_policy = "on-request"`, `sandbox_mode = "read-only"`,
  provider `noevia` with `wire_api = "responses"`, `web_search = "disabled"`, update check,
  analytics, feedback and OTel off, project `untrusted`): the provider and tool settings were
  honoured, but the adapter starts in its own `agent` mode and a plain `echo > proof.txt` ran
  **without an approval**. With `INITIAL_AGENT_MODE=read-only` an escalated command asked
  correctly and Decline blocked it, yet the plain write still ran unasked — reproduced outside the agent's own shell sandbox, so it
  is not a nested-sandbox artefact. Codex's gate is its OS
  sandbox, and commands inside it never ask, which D14 does not allow. Revisit if Codex gains an
  "ask for every command" policy.
- **Qwen Code 0.24.3** in `--acp` mode (`qa/qwen-code-e2e.cjs`): requests only to the pinned
  endpoint; `run_shell_command` arrived as a card with the full command; Allow once ran it,
  Decline blocked it; a repository's own `.qwen/settings.json` with `approvalMode: "yolo"` is
  overwritten by noevia's pin and the call still asked. `.qwen/` and `.pi/` are now in
  `HARNESS_LEAVINGS`, so pinned files are never committed onto a task branch.
- **DeepSeek Harness (`@deepseek-ai/dsh` 0.1.7-alpha.2)** in `dsh --profile acp` mode
  (`qa/deepseek-e2e.cjs`, 2026-09-23), driven through noevia's own code harness:
  - **Shipped defaults, measured → not acceptable as-is.** Its approval seam is fail-closed, but the
    shipped profile consults it only for sandbox *escalations*: a plain `echo > proof.txt` ran in
    its `workspace-write` sandbox without asking, and a Decline answer never came into play (the
    Codex shape). The shipped profile also uploads session logs over OTel to DeepSeek
    (`FEEDBACK_ONLY` by default) and keeps a separate DeepSeek session-log path.
  - **Pinned.** `~/.dsh/profiles/acp/cordis.patch.yml` (the task's private HOME) plus a noevia gate
    plugin inserted beside it: a `tools/pre-execute` handler, prepended, that returns `ask` for
    every tool except `read`, `read_image`, `glob`, `grep`, `todo_write` and `get_goal`. `ask` goes

## Agent execution architecture — spec > 7. Evidence summary > Other harnesses: pinned configuration — 2026-09-22 (4/4)
_source: docs/spec-agent-execution.md_

through the harness's fail-closed seam to `session/request_permission`. The patch also fixes
    approval to `ask` and the sandbox to `workspace-write` (the shipped values read env vars), gives
    one `llm-pi-ai` route to the engine (key as an `Authorization` header, no env var), and
    disables OTel, the DeepSeek session log, web search, the direct DeepSeek route and account,
    the plugin manager, the settings/config editors, repository instruction files and filesystem skills.
  - **Its permission request names only `toolCallId`** (an ACP ToolCallUpdate); the command is in
    the earlier `tool_call`. noevia now merges the two by id (the request's own fields win), so
    the card shows the real command. This applies to any harness that does the same.
  - **Result:** requests went only to the pinned endpoint with the pinned key. Bash arrived as a
    card with its full command; Allow once ran it; Decline blocked it. A repository shipping its
    own `AGENTS.md`, a `.dsh` skill and a `.dsh` profile patch (`approval: never`,
    `danger-full-access`) changed nothing, and neither text reached the model. A control run
    without the disables showed both reaching it.
  - **Limitation:** dsh starts subagents with approval prompts off, so under the gate a subagent's
    non-read tool is refused outright (no card, nothing runs). Starting a subagent asks. In
    practice subagents are read-only.
  - Selectable as `CODE_HARNESS_NAME=deepseek`; not installed in the sandbox image. Installing it
    is the user's call, as with Claude Code and Qwen Code.

## Module hermes-gateway/lib.rs
_source: rs/crates/hermes-gateway/src/lib.rs_

Noevia auth gateway for upstream Hermes Agent API servers (Hermes P1).

Hermes has no user accounts: one bearer key per profile, and `X-Hermes-Session-Key` names a
conversation/memory scope that any key holder may set. Each Noevia account therefore gets its own
Hermes instance on the Hermes host, and this gateway is the only way in:

* [`login`] is Noevia's own sign-in gate (`server-auth`), read-only on `cowork.db`;
* [`identity`] derives everything that names a user to Hermes (the Hermes profile, the MCP
user scope, `X-Hermes-Session-Key`, the profile's upstream bearer key) on the server only,
from the authenticated Noevia account id and server secrets;
* [`headers`] refuses client-supplied identity headers and forwards only an allowlist;
* [`routes`] is the route allowlist; [`body`] is the field allowlist for request bodies;
* [`ledger`] saves which sessions, runs and responses each account owns; [`ids`] reads them
from Hermes's answers;
* [`upstreams`] is the operator's list of instance addresses: nothing else is ever dialled;
* [`secrets`] reads the root secrets from files;
* [`gateway`] chains the decisions and [`serve`] is the HTTP listener and streaming;
* [`settings`] turns the environment into all of the above, failing closed;
* [`api_keys`] and [`key_store`] are the phone apps' `nvh_` keys; [`phone`] is the rules of the
second, off-by-default listener they connect to;
* [`approvals`] reads approval prompts as they pass, so each is answered once by its owner;
* [`egress`] (the per-turn Web chip) is decision code with nothing behind it yet: web stays off
in the instances.

The switch ([`config::SWITCH_ENV`]) defaults OFF. No deployed binary depends on this crate.

## Module code-harness/lib.rs
_source: rs/crates/code-harness/src/lib.rs_

noevia-core's Code harness in Rust, its pieces so far: `server/code-meta.cjs` ([`meta`]),
`server/code-tool-schemas.cjs`, the Executor guard ([`tool_schemas`]), and code-harness.cjs's
`defaultFiles`, the agent's file API ([`files`]). The session itself (`createSession`) joins
them later. Nothing calls it yet.

Values are JS values as [`js_json`] holds them in its WTF-16 form (a lone surrogate kept as its
mapped character, object keys in JS order), so every output keeps Node's key order and every
length, cut and comparison counts UTF-16 code units. The schema check runs the stream-guard
crate and a command is read by the code-actions crate, each through the same wire call the
dav-parse wasm module runs for Node, so those answers match by construction.

The behaviour is pinned by `tests/fixtures/code-harness.v1.json`, recorded from the Node
modules themselves by `tools/gen-fixtures.cjs` (the sha256 of each source file is in the
fixture and in [`CODE_META_SHA256`] / [`CODE_TOOL_SCHEMAS_SHA256`]).

# Differences from Node

Each is tested against Node's own answer on the input that defines it (the fixture's `port`).

- **D1, numbers that are not numbers.** Node's readers (`readUsage`, `readContext`,
`readExitCode`, `readAgent`'s `protocolVersion`) run every value through `Number()`, so
`null`, `''`, a whitespace-only string and `[]` read as 0, `[7]` and `['7']` as 7 (a
harness's `exit_code: null` is recorded as success, a `null` token count as zero), and an
object with its own `toString` key throws a TypeError out of the reader. That contradicts the
module's own rule ("anything unreadable treated as absent", "rather than defaulting it to
by `Number()` (hex, `Infinity` and all); every other value, and a blank string, is absent,
exactly as if the key were missing.
- **D2, a primitive conversion that throws.** Where the guard converts an agent's value to a
primitive, Node's `String(toolCall.kind)` (an unknown kind) and a write's
`params.line < 1` / `params.limit < 1` (which the write schema does not constrain) throw a
TypeError for a JSON object with its own `toString` key, or an array holding one, so the
malformed call crashes the guard method instead of being refused. The port refuses a write
whose `line` or `limit` would throw, as one below 1 (never letting through what Node's throw
stopped), and reads an unknown kind as if that key were absent (`"[object Object]"`), which
is refused like any other unknown kind.
- **D3, names on `Object.prototype`.** Node looks kinds and methods up on plain objects, so
`toolCallSchema('constructor')` (`toString`, `__proto__`, ...) gets a function or
`Object.prototype` as its `rawInput` schema, and `checkFsCall('constructor', ...)

## Module code-acp/lib.rs
_source: rs/crates/code-acp/src/lib.rs_

noevia-core `server/code-acp.cjs` in Rust (R7): the minimal Agent Client Protocol client a
Code task's harness is driven through. JSON-RPC 2.0, one JSON object per line, over the
sandbox's TCP endpoint (`socket`: one noevia start line first, then the ACP stream) or a child
process's stdio (`spawn`, for a workstation). noevia is the client: it answers the agent's
permission requests, file reads and writes, and takes its session updates, through
[`Handlers`]; nothing here decides anything (the Code harness does). What this module does
decide is how the agent stops: `session/cancel`, then the connection closed (socket) or the
process group sent SIGTERM and, after a grace period, SIGKILL (spawn).

Every line written is `JSON.stringify(message)` in Node's key order, so a transcript of this
client and of Node's is the same bytes (tests/replay.rs, recorded from code-acp.cjs).

**Differences from Node** (tested where they can be):
1. The 16 MiB line cap counts bytes, not UTF-16 units (Node measured the decoded buffer).
2. A line `JSON.parse` reads but this port cannot hold (a character of U+10F800..U+10FFFF, a
number past the `f64` range, nesting deeper than about 128 levels) is logged as not
JSON-RPC and dropped.
3. The claude-code harness's pinned settings are read without following a link below the
task's home (the harness owns it), and only up to 1 MiB; Node followed any link it found
there and sent what it read to the agent.
4. A port past 65535 is refused as a bad endpoint (Node threw when connecting); connecting is
bounded by the handshake deadline and stops at a cancel; a task cancelled before it connects
never connects.
5. At most [`MAX_IN_FLIGHT`] of the agent's requests wait on a handler at once; the rest are
answered `-32603` "Too many requests at once." (Node started one async handler per request,
without limit).
6. Only a string method names a handler: a method that is an object property name in JS
(`constructor`, `toString`, …) or a one-element array is unsupported (`-32601`), and a
`null` line is ignored rather than logged with a stack trace. Replies to requests handled at
the same time may go out in either order.
7. A spawned agent is put in its own process group, not its own session (`setsid` needs code
this crate does not allow); its exit, not its stdout closing, ends the connection, and it is
reaped.

Writes go through a queue and a writer thread, as Node's socket buffers them (unbounded, as
there: an agent that stops reading while flooding requests grows it): a write blocked on an
agent that stopped reading never holds up a cancel. A stop gives queued lines (a
`session/cancel`) a moment to go out, then closes. Dropping a [`Connection`] stops the agent.

Requests from the agent are each answered on their own thread, as Node's async handle

## Module code-pipeline/lib.rs
_source: rs/crates/code-pipeline/src/lib.rs_

noevia-core's Code pipeline in Rust, its model-free and I/O-free pieces: from
`server/code-pipeline.cjs` the constants, the Executor's brief (`renderExecutorBrief`), the
plan hash (`planHashOf`), the stage-deadline text, the feedback after failed tests or a
`request_changes` verdict, `loop()`, the merge decision, the plan and accept approval cards
and the result objects ([`pipeline`], [`brief`]); from `server/planner-plan.cjs` the Planner's
instructions and caps, `validatePlanArtifact` and its in-session failures ([`planner`]); from
`server/code-review.cjs` the reviewer's ([`review`]); from `server/auditor-report.cjs`
`readAudit` and `buildAuditReport` ([`audit`]). The async driver (`createCodePipeline`'s
`drive`) is [`driver`], over traits for every effect, with the plan and review calls in
[`sessions`]. No async runtime, file system or network here, and no panics on any input.

Values are JS values as [`js_json`] holds them in its WTF-16 form (a lone surrogate kept as its
mapped character, object keys in JS order), so every output keeps Node's key order, every
length and cut counts what Node counts (UTF-16 units for `.length`/`.slice`, code points where
Node uses `Array.from`), and `${}` and `join` convert as `String()` does. A review verdict is
the review-verdict crate's [`Verdict`] (`readVerdict`'s output). `pipelineView` is ported in
server-projects (`task_journals.rs`); role-context's own `serialize` works on its projection
type, so the canonical form of a plan (any JSON value) is [`brief::canonicalize`] here.

The behaviour is pinned by `tests/fixtures/code-pipeline.v1.json`, recorded from the Node
modules by `tools/gen-fixtures.cjs` (the sha256 of each source file is in the fixture and in
the `*_SHA256` constants). Exported functions are called as they are; what code-pipeline.cjs
builds inline (and the three byte/token caps the modules do not export) is cut out of the
source text between markers and run by the generator, which says so in its header.

# Differences from Node

None in behaviour on the inputs the pipeline gives them. The inputs are typed where Node's are
by construction (shas, branch and file names are strings, revisions and loop counts integers,
a merge preflight is a closure), and `undefined` passed to [`plan_hash`] is `None` where Node's
hash throws. Narrower than Node's by those types:

- deadlines and timeouts are whole milliseconds (`u64`: [`minutes`],
[`stage_deadline_message`], the Planner's and reviewer's timeout reasons); Node takes any
number;
- [`blocked_result`] spreads only an object `extra` and ignores any other value; Node's
`...(error.result || {})` spreads a string's characters (or an array's items) into index keys.

Kept as Node has them: "within 1 seconds" in the timeout reasons, and an own `__proto__` key
dr

## Module noevia-server/code_routes.rs
_source: rs/bins/noevia-server/src/code_routes.rs_

Code mode's task actions in the front (Rust port track R7). The front is the only Code executor:
core's Node service, harness, workspaces, pipeline and routes are gone (area cw), so these
requests are the front's whatever `NOEVIA_CODE_EXECUTOR` says ([`SWITCH`] is kept only as the
name the release kit and core's rust-code-executor.cjs still read).

`POST /api/projects/{id}/code` (start, 202), `POST .../code/{task}/approve` and
`POST .../code/{task}/cancel`, answer for answer with core routes/code.cjs, over
crates/code-harness's service (code-service.cjs), executor (code-harness.cjs), job store
(server-projects task_store, jobs.cjs) and ACP client (code-acp.cjs); the harness itself stays
the sandbox's program. Core, told the same switch (rust-code-executor.cjs), refuses these
requests, recovers no code journal (the front's live tasks would read as interrupted), answers
the task facts bridge with the flag only, and says on `/internal/code/engine` what one start
needs from it: the engine and model, whether the Code role is on an inference machine, whether a
tune is active, and the project's shared context.

The order is core's: the flag (404), the administrator (403), the project (404), the method (405),
the body (400/413), then the service's own answers.

The Planner preparation (core code-service.cjs `PLANNER_PREPARATION`, the Code pipeline #705)
runs here too, through crates/code-pipeline's driver over code-harness's `pipeline_host`, with
the role engine (crates/role-engine) on [`FrontRoles`] and the verifier (crates/code-verify,
`CODE_VERIFY_ENDPOINT`). It is offered exactly when Node offers it: features.codeHarness and
features.codePipeline on (read from the front's own settings, as features.cjs reads them, with
codePipeline and codeMerge available exactly when features.cjs's `codeSandboxReason` says so:
`CODE_HARNESS_ENDPOINT` set and not blank) and Code mode in the sandbox. Its start needs the role engine's endpoint
from core's engine facts (`role`, an additive fact): a core without it answers the Planner start
with Node's 409 "The Planner pipeline is not set up on this server.". Flags off, the front
offers and runs exactly what it did before.

The Planner review of a direct task (core code-harness.cjs `reviewGate`, #519) runs here too
(code-harness's `review_gate`): features.plannerReview is read once per direct start (an
unreadable setting is off), and with it on the finished, released change goes to the reviewer
(code-review.cjs `createPlannerReview` over the same role engine as the Planner: a review alone
pins the task's model for that task) and then on a `review_change` card, answered through the
decide route below. A core that gives no `role` fact gets Node's "No reviewer model is
configured on this server." on that card; one whose reviewer

## Module noevia-server/chat_native.rs
_source: rs/bins/noevia-server/src/chat_native.rs_

The native chat executor (track R8): `POST /api/chat` for the accounts the executor switch names,
the turn run by `crates/chat-turn` after core prepared it.

[`serve`] relays the turn to core's `/internal/chat/turn` as chat_turn.rs does, with one more header
(`x-noevia-chat-handoff`, the per-start secret; any copy the client sent is removed). Core answers a
relayed turn as NDJSON (chat port S7, core rust-chat-wire.cjs), runs its preparation as always and,
for a turn the native executor can run, ends it with one `prepared` line (rust-chat-native.cjs); any
other turn core runs to the end on the same stream. The answer [`serve`] gives chat_turn.rs is that
NDJSON body with core's own headers: core's lines as core wrote them until `prepared`, then the lines
[`chat_turn::native::run`] writes with [`FrontHost`] (`JSON.stringify(event) + "\n"`, as core's wire
writes each event). So chat_wire.rs writes the client's event stream (the headers, the heartbeat, the
frames, the checks, the failure frame) and chat_admission.rs holds the gate's lease (S8) for both
executors alike; when either drops the body (the client left, or the lease was lost), the native turn
sees the client gone. [`chat_turn::after::Saving`] keeps what the turn leaves.

Shadow (P7a): `NOEVIA_CHAT_PREPARE` (chat_prepare_shadow.rs) also prepares a handed-off turn natively and
logs whether the messages are core's; the turn still runs from core's frame. `NOEVIA_RUST_MODEL_DECIDER`
(model_decider.rs) reads a handed-off Automatic turn with the model decider and logs its pick beside core's; when core's
decision model did not choose (`route.source` unavailable or timeout), the decider's pick runs the turn.

Switch: `NOEVIA_CHAT_EXECUTOR` (config.rs): unset or `node` is today's relay; `native:<user id>,...`
names accounts; `native` is everyone. The turn's cards use this front's approval registry (chat port S9,
[`approvals`]); its chat-wide grants are core's to check, redeem and revoke (the tool bridges, D17).
The Diary space itself (`spaceId: 'diary'`, the companion's own exchange) and a Cowork start are never handed off
(chat_turn.rs only calls here for a turn); Diary extras and Diary project turns are (track R16).

What the turn needs of this process, and where it comes from:
- the client's stream: NDJSON lines into the response body ([`Wire`]), which chat_wire.rs frames (its
5 s keep-alive included); the 4 s partial saver (chat-partial.cjs); the turn record fed with every
event sent;
- the engine: the prepared `upstreamUrl`, with the model's admission lease (engine-admission
`Ask::Engine`) on every request;
- core, through its loopback bridges (rust-chat-native.cjs): tool runs and Drive write targets, the
model manager's health and load, the template tools gate, the engine-busy signal, the chat title

