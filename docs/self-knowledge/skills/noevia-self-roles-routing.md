---
name: noevia-self-roles-routing
description: Model roles, routing modes, the system-routing model, decisions
version: 64bd6546
---

# Model roles, routing modes, the system-routing model, decisions

## Model guidance
_source: docs/spec-model-guidance.md_

# Model guidance

Status: first implementation local, 2026-09-14. Not deployed.

## Model guidance > Reference and fit for noevia
_source: docs/spec-model-guidance.md_

## Reference and fit for noevia

Reviewed [CanIRun.ai](https://github.com/midudev/canirun.ai), including its
[compatibility engine](https://github.com/midudev/canirun.ai/blob/main/packages/compatibility/src/index.ts)
and [model metadata](https://github.com/midudev/canirun.ai/blob/main/packages/models/src/index.ts).
Its useful product pattern combines hardware, intended use, quantization and
explanations. The README declares MIT. No code, GPU database, model catalogue or
package was imported, and no calls to its hosted API were added.

noevia's inference machine can be remote from the browser. Browser GPU detection
would therefore answer the wrong question for a the deployment host-backed session. Ranking
by estimated speed or parameter count would also not establish tool reliability,
vision support, context fit, or response quality for this deployment.

## Model guidance > Implemented
_source: docs/spec-model-guidance.md_

## Implemented

Models → Guidance reads the existing model-manager catalogue. It filters on
reported vision/reasoning/tool labels; missing labels stay unverified. Ordering
puts models with room in the entered memory budget first, then tight, unknown
and over-budget candidates; currently loaded models break ties. This is a review
order, not a model-quality score or automatic routing decision.

The memory plan stays in the mounted model window. It represents one pool:
single-GPU VRAM, unified memory, or CPU RAM. Capacity minus reported model file
size minus the user's reserve gives planning headroom. Missing/invalid values
produce unknown fit. Less than max(1 GB, 10% of capacity) remaining is labelled
little headroom. The initial 4 GB reserve is explicitly a placeholder for other
workloads, runtime buffers, context cache and vision projectors; it does not
predict those requirements. No generated tokens/second or letter grades.

Download variants show the same assessment. The previous unqualified
“recommended quant” label for the first listed variant was removed. Search and
variant errors are validated before rendering; Switch/Manage expose loading,
empty and retry states. Existing explicit download/load/delete/routing actions
are unchanged.

Read inference hardware makes an explicit GET to the configured model manager's
`/v1/system-info`, through authenticated `/api/models/hardware`. The response
allowlists CPU name, physical memory and available GPU capacities/shared memory.
Paths, environment, provider configuration and other system metadata are omitted.
Shared pools remain separate. Applying a reported capacity is another explicit
click; reading hardware does not replace the user's plan.

[Lemonade's API](https://lemonade-server.ai/docs/api/lemonade/) documents system
information separately from current resource usage. The existing `system-stats`
RAM/VRAM values describe usage, so they are not reused as capacity. A read-only
check of the configured live inference host returned physical memory and an AMD
GPU with separate VRAM/shared fields; no model was loaded or benchmarked. This
verifies the upstream schema, not deployment of the new noevia route.

## Model guidance > Verification
_source: docs/spec-model-guidance.md_

## Verification

404 web tests, typecheck/build in the combined local set. Unit tests cover
unknown/invalid budgets, no combined memory pools, capability labels, bounded
hardware requests and hardware-field allowlisting. Actual synthetic HTTP checks
cover authentication, GET-only semantics, upstream failure/retry and private-field
exclusion. Browser checks cover capability filters, unknown and over-budget fits,
explicit hardware reading/applying, shared plan in Download, load failure/retry,
375/768/1440 light/dark layout and zero model mutations/inference calls.

## Model guidance > Remaining qualification
_source: docs/spec-model-guidance.md_

## Remaining qualification

- Context-cache and projector requirements from verified per-artifact metadata.
- Runtime/backend support for the exact downloaded artifact, not just a family.
- An optional curated catalogue with dated primary model-card/benchmark sources.
- Task-specific synthetic evaluations for chat, coding, tool use and vision.
- Measured performance attached to its hardware, runtime, load configuration and
  context length. Never treat model size or hardware fit as proof of quality.

Guidance does not change production models, auto roles, storage or public ports.
CanIRun remains a product reference and external discovery link, not a runtime
dependency or a compatibility guarantee.

## Direct native llama.cpp integration
_source: docs/spec-direct-llamacpp.md_

# Direct native llama.cpp integration

Implemented on `feat/direct-llamacpp`, 2026-09-14. This supersedes the earlier
recommendation to keep Lemonade as the required management layer. noevia talks
directly to llama.cpp's existing router; it does not schedule model processes,
implement another router, or mount the Docker socket. Lemonade remains an optional
rollback adapter. Production application release is `2570a02`; its active inference backend is now the qualified pinned native router. See the
2026-09-14 runbook and evidence for the completed cutover; the historical boundary
notes below describe pre-cutover validation.

## Direct native llama.cpp integration > Operator configuration
_source: docs/spec-direct-llamacpp.md_

## Operator configuration

Set `MODEL_MANAGER_KIND=llamacpp`, `MODEL_MANAGER_BASE_URL=http://router:8080`
and `INFERENCE_BASE_URL=http://router:8080/v1`. Set the corresponding Diary chat,
auxiliary and embedding endpoints and **native model identities** explicitly.
Existing saved project/role names must match native preset names, or be changed
through their existing selectors. A preset may retain an old model name as its
section name to preserve existing selections; do not silently rewrite tenant data.

The optional `compose.llamacpp.yaml` overlay supplies an internal native router,
shared preset directory, separate writable cache and matching web/Diary endpoint
configuration. It uses the pinned Vulkan image from the existing the deployment host
experiment. Required paths, devices and model IDs deliberately have no guessed
production defaults. This overlay is for generic Compose installs; Unraid retains
the separate Compose Manager flow in `deployment.md`. Do not run it beside the
production inference model on the shared GPU.

The public model tree stays read-only; native downloads use a separate writable
`LLAMA_CACHE`. Do not copy or erase the Lemonade cache. `--models-max 1` prevents
multiple loaded model processes, but is not a memory estimator. Embedding, vision,
classification and chat may evict each other and reload on demand. Qualification
must include that workload, including the Diary sidecar. Keep the existing host
RAM reserve and exact qualified context/KV/projector settings.

## Direct native llama.cpp integration > Lifecycle and runtime context
_source: docs/spec-direct-llamacpp.md_

## Lifecycle and runtime context

Management uses native `/models`, `/models/load`, `/models/unload`, cache downloads
and cache deletion. `/models/load` acknowledges a launch before readiness, so the
adapter waits for `loaded` and propagates asynchronous failure. Cancellation stops
waiting without unloading a shared model. Polling uses `autoload=false`; listing
and telemetry never reload presets or wake a cold model. Auto role configuration
no longer preloads every role on native routing.

Model responses expose only normalized status/source/delete capability, not raw
process arguments, paths or secrets. Context comes from
`props.default_generation_settings.n_ctx`, which b10920's `server-context.cpp`
builds from `meta.slot_n_ctx`. It is already **per slot**. Observations retain slot
count, native build, and a digest of runtime configuration; they are allocation
observations, not maximum-context qualification. Unknown capacity stays a labelled
fallback. No architecture training ceiling is substituted for an allocation.

Native `/metrics?model=…&autoload=false` supplies token counters and actual draft /
accepted-token counters. Missing/disabled metrics stay unknown. Native totals are
scoped to currently loaded processes and reset after unload; they do not replace
noevia's tenant-owned usage ledger. No host CPU/GPU capacity or request count is
fabricated. Hardware planning remains manual because this router has no host
hardware API. MTP artifact detection remains separate from runtime support.

## Direct native llama.cpp integration > Native profiles
_source: docs/spec-direct-llamacpp.md_

## Native profiles

Set `LLAMACPP_PRESET_PATH` to the app-visible **existing** native INI file. Bind its
parent directory into both processes; a single-file bind will not follow atomic
renames. Web mounts the directory read-only and model-loader writes it
(`MODELS_INI_WRITER=model-loader`, #269); only the `web` rollback mode needs directory write
permission for the web process. Only administrators
can read/edit these shared profiles. No endpoint permits arbitrary file paths,
commands, remote URLs, templates or credentials.

The editor changes a bounded set of resource/runtime options, preserves all other
options and sections, understands the corresponding short/environment aliases,
and checks the full file revision. Blank fields inherit router/global defaults.
Presets can be added as overrides for an already installed cache model; new local
artifact/projector registration remains an operator file operation.

Applying is explicit and checks that all models are unloaded and no downloads are
active. A maintenance gate excludes concurrent noevia chat, Diary proxy requests,
background project embeddings and other model mutations. The administrator must
stop other clients and independent Diary background inference first: noevia cannot
lock external clients of the native router. Run one noevia writer for the preset
file. Direct operator edits must also be quiesced during apply.

Writes use fsync + atomic rename and keep immutable mode-0600 recovery copies
named `models.ini.noevia-backup-<revision>` beside the preset. Back these up and
manage retention as operator configuration; they can contain private paths/options.
Only then is native `GET /models?reload=1` called. This GET is a mutation and never
occurs during routine polling. Failure restores the prior file if no subsequent
writer changed it, and reports an uncertain runtime rather than claiming success.
A crash between file write and reload cannot be made transactional with native
HTTP: stop clients, inspect the saved profile, and reapply before resuming.
Router CLI arguments still override INI values; success is not proof of capacity.

## Direct native llama.cpp integration > Downloads
_source: docs/spec-direct-llamacpp.md_

## Downloads

Public HF metadata lists unambiguous quant selectors and complete shard sets;
projectors and ambiguous variants are excluded from selectable primary weights.
No inference credential is forwarded to HF. A read-only live metadata check found
22 selectable variants for `unsloth/Qwen3.5-9B-GGUF`, including the existing
`Qwen3.5-9B-UD-Q4_K_XL.gguf` (5,966,095,584 bytes). No weights were downloaded. llama.cpp itself resolves/downloads
the selected repo/quant and its matching projector according to native policy.
Reported sizes are primary model files; the memory planner reserve includes the
projector/runtime/context. Missing size remains unknown.

A bounded durable job journal and native SSE terminal events distinguish completed,
failed, rejected and unknown transfers. Polling reconciles active byte progress;
a missing job is never itself evidence of success. Restart can lose an SSE event,
so unresolved transfers remain unknown until the cache listing proves installation
or a new event arrives. Noevia does not implement a separate downloader.

## Direct native llama.cpp integration > Qualification and production boundary
_source: docs/spec-direct-llamacpp.md_

## Qualification and production boundary

Reproducible local checks:

- `npm test`, `npm run typecheck`, `npm run build` from `apps/web`.
- `node apps/web/qa/llamacpp-http.cjs`: real authenticated HTTP, cold/auto routing,
  changed allocation, failed load, native identities/status privacy, profile
  apply/conflict and capability endpoints against a synthetic router.
- `PLAYWRIGHT_MODULE=<existing module> node apps/web/qa/models-settings.cjs`: real browser,
  native profile controls, stale revision/draft recovery, explicit reload action,
  keyboard focus, light/dark 375/768/1440 layouts. Screenshots visually inspected.
- `DB_PATH=/tmp/noevia-native-diary/index.db services/diary/.venv/bin/python -m pytest
  services/diary/tests/test_native_router.py`: actual HTTP chat/aux/embedding model
  identity and embedding order. Synthetic strings only; no Diary corpus.

`experiments/direct-llamacpp/router-contract.sh` (archived; see git history at `8714a4be`) ran on the deployment host against existing
image ID `sha256:<hash>`.
The disposable container had no GPU devices or actual model files. It verified
native listing/can_remove, non-autoloading props, preset-delete refusal, asynchronous
load failure, and explicit reload. It was removed afterward. The optional Compose
overlay passes the host's Docker Compose v2.40.3 config validation. The host warns
that swap-limit enforcement is unavailable; this test does not establish a memory
limit guarantee for real GPU workloads.

This is application/API/synthetic qualification. The earlier Vulkan high-context
trials remain workload evidence for their exact profiles; they are not an end-to-end
noevia cutover test. Still required before production backend replacement: a
quiescent GPU window, chat/vision/tools/Diary model swapping, long-context plus output
reserve, cancellation, memory reserve, and restoration of the original production
backend. Never send test prompts to the real Diary or import/edit its corpus.
The current release was already pushed/deployed before this rewrite; do not
repeat that rollout or infer authorization for an unqualified backend cutover.

Source contract: [pinned llama.cpp server documentation](https://github.com/ggml-org/llama.cpp/blob/b10920/tools/server/README.md),
[pinned router](https://github.com/ggml-org/llama.cpp/blob/b10920/tools/server/server-models.cpp),
[per-slot props](https://github.com/ggml-org/llama.cpp/blob/b10920/tools/server/server-context.cpp),
[metrics](https://github.com/ggml-org/llama.cpp/blob/b10920/tools/server/server-task.cpp).

Final local verification: **423 web tests passed; 218 Diary tests passed, 3 skipped**
(two existing dependency deprecation warnings). Typecheck and build passed. Native
HTTP and native-profile/model-guidance browser regressions passed. Native tests
cover reload exclusion across chat and all lifecycle mutations, aborted load
waiting, public variant filtering, durable download outcomes, profile recovery,
all three write approvals and vision-to-answer switching. Production rechecked:
web/Diary/OCR all `55b2767`, healthy, zero restarts and no OOM. No disposable native
contract container remains. No new production deployment was performed.

## Module role-engine/lib.rs
_source: rs/crates/role-engine/src/lib.rs_

noevia-core's `server/role-engine.cjs` in Rust (#702, part of #511; R7): the Code pipeline's
role engine. A task pins ONE model ([`RoleEngine::pin_model`]); every role call
([`Session::call`]) sends exactly that id, refuses when the router reports another chat model
resident, streams the answer through the `stream-guard` validator and runs at most one bounded
correction. The prompt is system + one user turn whose prefix (frame + shared dossier) is
byte-identical across roles and revisions, so the engine's prompt cache is reused.

This module is the pure layer; [`engine`] holds the async layer and its injected dependencies.
Every behaviour is replayed against fixtures recorded from the Node code
(tools/gen-fixtures.cjs, the sha256 of each source in [`SOURCES`]).

Strings are JS strings held the [`js_json::wtf16`] way: a lone surrogate (from a `\uD83D`
escape in an engine event or in the task state) is a mapped character, written back by
`JSON.stringify` exactly as Node writes it, and fed to the validator as the one code unit it is.

# Named differences from Node

- D1 `pinModel({ thinking })` refuses a non-boolean `thinking` (`invalid`); here it is a `bool`,
so that refusal cannot arise. Role budgets ([`RoleBudget`]) and the call's `maxTokens` /
`maxBytes` are numbers (a Node override with a non-number value is not representable).
- D2 `sseDeltas` refuses a response without a readable body (`no_stream`); a Rust
[`engine::Body`] always exists, so that failure cannot arise.
- D3 the router listing's 8 s timeout and `redirect: 'error'` belong to the transport: the GET
carries [`engine::Request::timeout_ms`] = 8000 and every transport must refuse redirects.
- D4 `sseDeltas` buffers without bound: a body that never sends a newline, or one that streams
endless reasoning deltas, grows memory for ever. Here an unterminated line longer than
[`MAX_SSE_LINE_BYTES`] (4 MiB) or more than [`MAX_SSE_ATTEMPT_BYTES`] (64 MiB) read in one
attempt stops the stream as a transport fault (`error`, logged `code: "transport"`), and lines
are cut with a cursor instead of copying the rest of the buffer per line.

## Module src/role.rs
_source: rs/bins/noevia-model-manager/src/sections/role.rs_

The system routing role: the value `models.roles.json` gives a section that the router runs as
its own service (never configured, tuned or auto-configured here).

noevia#2093 phase 1: readers accept both the role name and the legacy role key. The legacy key
stays accepted until phase 3 of that migration; writers, the oracle generators and the files on
disk do not change in phase 1. A rename or delete of a section moves or drops whatever role
value the file holds, so a file that has the legacy key keeps it.

## Module chat-prepare/lib.rs
_source: rs/crates/chat-prepare/src/lib.rs_

The native chat turn's preparation (track R8, phase 2): the system message and the replayed
history of a turn, as noevia-core's `server/chat.cjs` `handleChat` builds them before routing
(its `sysParts`, `msgs` and `wire`). Slice P1: a turn without a project; slice P2a: what a
project turn adds that needs neither retrieval nor tools to be computed; slice P3a: its
instruction skills ([`skills`]). Pure: the caller reads the account files, the project record
and the clock and passes them in.

- [`account`]: `account-instructions.cjs` `read` and `systemPart` (style, advanced controls,
response language, the custom text).
- [`time`]: `current-time-part.cjs` `systemPart`, `calendarFacts`, `fixedNow`.
- [`memory`]: `account-memory.cjs` `read` and `systemPart`.
- [`identity`] (noevia-rs#994): the runtime identity block (the served model id, where it runs, and
the tool-use line when tools are offered), built from the turn's data by the caller once the
route is known and passed in [`Turn::trailing`].
- [`history`]: the filter, `HISTORY_CAP` cut and map of `body.history`, then
`normalizeReplayHistory`.
- [`names`]: `quoted-name.cjs` `quoteName` and `quotedNames`.
- [`skills`] (slice P3a): the instruction-skill parts, [`project::ProjectTurn::skills`].
- [`shared`]: `shared-context.cjs` `read` and `forChat` (the recent Code tasks part).
- [`sources`]: `source-readability.cjs` (`isUnreadable`, `isWaiting`, `readable`,
`waitingNotice`), `source-coverage.cjs` `coverageNote`, and chat.cjs's not-ready and
stored-only lines.
- [`project`]: the project parts in chat.cjs's order and a shadow project's knowledge block in
front of the user's message.
- [`frame`] (slice P4a): `chat-frame-steering.cjs` `storedFrame`, `frameBlock` and `gateBias`,
and chat.cjs's rules for reading the frame; [`frame::frame_part`] is the first
[`Turn::trailing`] part (recorded in `tests/fixtures/node-frame.v1.json`, written by
`tests/record_frame.cjs`).
- [`route`] (slice P5a): what a routed turn asks of the model besides its messages: the
reasoning effort ([`effort`], `reasoning-effort.cjs`), the Fast route's thinking switch and
the task-aware sampling presets ([`sampling`], `sampling-presets.cjs` in full), as chat.cjs
~1405-1430 computes them (recorded in `tests/fixtures/node-route.v1.json`, written by
`tests/record_route.cjs`, which runs those lines of the pinned chat.cjs). `wantsAuto`,
`routedRole` and the provider row come from [`roles`] (P5b) and the later routing slices. Named
differences: two hosts Node's URL parser and the `url` crate read apart (a Unicode 16
letter, a mixed-direction label), see [`effort::local_engine`]; every other recorded case
(8,466 URL pairs and rows among them) replays byte for byte.
- [`roles`] (slice P5b): which model answers the turn and as which role, before P

## Module chat-prepare/system_one.rs
_source: rs/crates/chat-prepare/src/system_one.rs_

The Automatic classification chat.cjs asks for (`classifyFastOrSmart`, slice P5b): noevia-core
`server/system-one-router.cjs` `classifyWithDetails`, `clearlySimple` and `ROUTE_LABELS`, and
`decision-wording.cjs` `normalizeWording`. It asks the decision service (feature
`systemOneRouting`) which role answers, and otherwise falls back to the auto router
([`crate::router`]); either way it states its `routingDecision`.

The flow, with the caller answering the seams ([`Router::start`]):
- [`Start::Fallback`]: run the auto router, then [`Router::fallback`] with its role.
- [`Start::Simple`]: a plainly simple ask goes Fast with no call.
- [`Start::Decide`]: send the request to the decision service (`decisions.decide`), then
[`Router::accepted`] of its result; when that is `None`, run the auto router; then
[`Router::decided`] with the role.

The decision log (`log`, `recordDecision`) is text-free logging and not ported.

## Module model-decider/lib.rs
_source: rs/crates/model-decider/src/lib.rs_

Which of an Automatic turn's models fits the request best.

Today's choice (noevia-core `auto-router.cjs` and `system-one-router.cjs`, ported in
`chat-prepare`) reads the message and names a role: Fast, Smart or Code. It never looks at
what the role's model measurably does well, how fast it is, how much context it holds or which
model is loaded. This crate adds that, from measurements:

- [`table`]: the capability table, one versioned JSON file of what the model scorecard holds per
model and quant (the suite scores, timings at three prompt sizes, native and proven context,
weights size) and the policy the score weighs it with. A scripted tune can write a new file;
[`Table::parse`] checks every field and refuses the whole table on any fault.
- [`classify`](mod@classify): the request read with fixed rules (task type, difficulty), with the
decision model's verdict used only where the rules cannot tell.
- [`pick`]: hard filters (served, private data stays local, context, vision, tools, memory), a
fit score (measured quality for the task against the wait), a margin that keeps a loaded
model unless another is clearly better, and one line that explains the pick with codes only.

What stays as it is: a pin of the caller's always wins; a Code or Creative role still gets its
own kind of request; a cloud candidate never answers a private turn; and without a usable table
or with a model the table has not measured there is no pick ([`Source::Fallback`]): the caller
keeps its current default.

Pure: no file, clock, network or process is touched; the same table and request give the same
pick. The message is read and dropped: no part of it is in a [`Decision`] or its line.

## Module autorouter/lib.rs
_source: rs/crates/autorouter/src/lib.rs_

Autorouter v2.1 — Unified Harness Router & Specialist Arbiter.

Gated behind `AutorouterConfig::enabled` (`autoRouterV2`, default **OFF**).
Consumes L2's `QueueDepthProvider` and `ThinkingPolicyProvider` via traits so there is
zero file overlap with L2's router priority queue and fast-thinking front rule.

Hard invariants:
1. Zero hard-coded model names in code (roles, tiers, capabilities, and config profiles only).
2. `diary_private` / sealed / local-only turns ALWAYS fail closed to `local_only = true`
even during a complete System 1 outage.
3. User-saved role pins ALWAYS win.
4. Every fallback is counted and alertable (zero silent fallback).
5. System 1 classifier calls run with `enable_thinking: false` independently of role defaults
and model IDs, with a measured-p95 deadline.
6. Telemetry and audit records are strictly counts & enum codes — never raw turn text.

## Module noevia-server/model_decider.rs
_source: rs/bins/noevia-server/src/model_decider.rs_

The model decider for handed-off Automatic turns (`crates/model-decider`).

Core prepares the turn and names who chose its role in `route.source` (chat.cjs, auto-router.cjs,
system-one-router.cjs). When core's decision model chose in time (`decision_model`) or another
path kept core's pick, the decider reads the turn beside core's pick on a blocking thread (at
most [`MAX_RUNNING`] at a time, the rest skipped) and logs whether it agrees without delaying
the turn. When core's decision model did not choose (`decision_model_unavailable` or
`decision_model_timeout`), [`apply`] runs the decider and uses its pick for the turn.

The line holds no text of the turn: `model decider: pick=<role> source=<s> reason=<code>
task=<t> difficulty=<d> sure=<0|1> hinted=<0|1> images=<0|1> tools=<0|1> need=<tokens>
loaded=<roles> scores=<role:tenths,...> table=<revision> core=<role> agree=<0|1|->`, or
`model decider: skip <reason>` (`busy`, `manual`, `compact`, `provider`, `roles`).

The turn's own task only takes [`Seen`] from the frame (flags, the text sizes, the start of the
new message: one pass, no copy of the history).

What the front does not know yet is left to the table: the context each role's model is served
with (its native size counts) and whether a projector is loaded. Core's verdict is passed as the
decision model's hint, which the rules use only for a message they cannot read.

Row 53: the decider's pick is USED, not only observed, when core says the decision model did not
choose: the prepared frame's `route.source` is `decision_model_unavailable` (not configured, not
loaded, unreachable) or `decision_model_timeout` (it missed core's sealed deadline). A manual pick
or a role pin (`manual`, `role_pin`) and every other source keep core's role; `decision_model`
keeps it too, with the verdict passed as the hint (as before). No table, no roles or no pick:
core's role stands. One line says what was chosen and why (`model decider: use|keep ...`, no text).

Switch: `NOEVIA_RUST_MODEL_DECIDER` (config.rs): unset or `1` is on (the default); `0` is off
(core's pick runs, nothing is read or logged). Any other value, an empty one too, fails closed to
off with one log line that does not repeat the value. It only matters for turns
`NOEVIA_CHAT_EXECUTOR` sends to the native executor.

