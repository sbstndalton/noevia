---
name: noevia-self-agents-1
description: Agents, Hermes, Code tasks and the executors (part 1 of 3)
version: 8c85faee
---

# Agents, Hermes, Code tasks and the executors

## Agent execution architecture — spec
_source: docs/spec-agent-execution.md_

# Agent execution architecture — spec

Status: **research/design**, 2026-09-16. Nothing here is implemented. It sets boundaries so
Code, Cowork, Deep Research, browser automation and prompt preparation don't each grow
incompatible machinery. Where repository research during implementation shows a simpler
shape, prefer it — but don't build one job engine per mode.

```
user request → (optional) Prompt Architect → durable job → mode → (optional) harness
            → execution node → capabilities → approvals → artifacts
```

| Mode | Default path |
|---|---|
| Chat | Direct; server inference; bounded toolboxes. |
| Code | Optional architect → CodeHarness → workspace → node (terminal/files/git). |
| Cowork | Optional architect → task executor → node capabilities (files/terminal/browser) under approvals. |
| Deep Research | Optional architect for planning if measured → durable job → search/read → cited report artifact. |

Upstream revisions read (source, via GitHub API; nothing cloned or installed):
Row-Bot `e5803e3`, DeepSeek Harness `0d1f500`, Browser Use `d8110c5`, Impeccable `f2c7051`;
cua `8cb8f6d`, Swiftlet `909c042`, flash-moe `3601d41`.
"(not verified in source)" marks claims taken only from docs or signatures.

---

## Agent execution architecture — spec > 1. Configuration-scoped qualification
_source: docs/spec-agent-execution.md_

## 1. Configuration-scoped qualification

**Today.** Vision capability: in-memory probe cache (`server/vision.cjs`). Native calibration
history per model: `{loadCtx, verifiedCtx, appliedCtx, build, slots}`
(`server/llamacpp-calibration.cjs`) — no artifact hash or full preset, no invalidation.
Context observations carry a configuration fingerprint and are rechecked live
(`server/chat-context.cjs`). MTP acceptance samples in memory (`server/mtp.cjs`).
`src/model-guidance.ts` is explicitly estimates only.

**Direction.** Evidence records, never a universal "quality" or "agent" score.

- **Categories:** chat, tool calling, multi-step tool continuation, vision, reasoning control,
  context capacity, context recall, MTP, coding (per harness), architect-assisted execution,
  later Cowork/browser.
- **States:** `reported` · `unverified` · `verified for this configuration` · `failed` ·
  `stale` · `unavailable`.
- **Identity (minimum needed):** provider/backend, model id, artifact hash where available,
  projector, runtime/engine version, context configuration, MTP profile, harness (coding),
  prompt-preparation mode + provider/model (when used), test suite + version, date, result,
  limitations. No credentials.
- **Staleness:** any change to a field in the identity marks linked evidence `stale`.
- Scope is literal: 32k passing doesn't qualify 128k; a tool fixture doesn't qualify Cowork; one
  harness doesn't qualify another; architect-assisted results don't qualify direct prompting.
- Reuse the existing fingerprint approach in `chat-context.cjs` rather than inventing another.

## Agent execution architecture — spec > 1. Configuration-scoped qualification > Design — 2026-09-17 (not built) (1/2)
_source: docs/spec-agent-execution.md_

### Design — 2026-09-17 (not built)

**Record** (append-only JSON lines in the deployment's state, `evidence/evidence.jsonl`; a
derived `current` view per `(category, identityHash)`):

```json
{ "id": "ev_…", "category": "context_capacity", "result": "passed" | "failed" | "reported",
  "value": { "ctx": 32768 }, "identity": { … }, "identityHash": "sha256…",
  "suite": { "name": "native-calibration", "version": 3 }, "source": "calibration" | "probe" |
  "benchmark" | "provider-metadata" | "observation", "at": 1760000000000,
  "limitations": ["single slot", "prompt budget 120 s"], "tenantScope": "deployment" }
```

**Identity** (only fields that change behaviour; each producer fills what it can know):

| Field | Native llama.cpp source | Other providers |
|---|---|---|
| `backend` | `llamacpp` + router `build_info` | provider kind |
| `endpoint` | sha256 of router origin (never credentials) | sha256 of `baseUrl` origin |
| `model` | preset section name | model id |
| `artifact` | GGUF size + mtime + sha256 of first and last 1 MiB (cheap); full sha256 when a background job has it | unavailable → field omitted, state capped at `reported` |
| `projector` | same fingerprint of `mmproj` file, or `null` | `null` |
| `preset` | sha256 of the section's normalised key/values (sorted, excluding comments) | request options hash |
| `context` | `ctx-size`, `parallel`, KV cache types | requested max context |
| `mtp` | `spec-type`, draft artifact fingerprint, draft knobs | `null` |
| `harness`, `preparation` | coding/architect runs only | same |

`identityHash = sha256(JSON of the identity with keys sorted)`, reusing `chat-context.cjs`'s
`fingerprint`.

**States** are derived on read, never stored as mutable flags:

| Derived state | Rule |
|---|---|
| `verified for this configuration` | newest record for the category has `result: passed` and its `identityHash` equals the live identity |
| `failed` | newest matching record has `result: failed` |
| `stale` | a passed/failed record exists for the model but no record matches the live identity |
| `reported` | only provider-/metadata-sourced records (e.g. trained context, labels) |
| `unverified` | no records, but the category applies to this model |
| `unavailable` | the live identity cannot be computed (engine down, file missing) |

Scope is literal: a `context_capacity` pass at 32 768 records `value.ctx`; asking about 131 072
yields `unverified`, not a pass.

**Producers** (first wave, existing code): native calibration → `context_capacity`; vision probe
→ `vision` (successful probe is `passed`, projector error is `failed`); MTP counters →
`mtp_acceptance` (`reported`, value = rate); model-manager benchmark runs → `throughput`
(`reported`, per prompt suite) and user badges stay separate opinions, not evidence; chat
context allocation observations → `context_allocation` (`passed`). Imported calibration history
without artifact/preset identity becomes `stale` with limitation "recorded before identity
tracking".

**Consumers:** model manager detail shows one row per category with state, value, date,
suite and limitations; chat model panel shows only `verified`/`failed` badges; Auto routing and
model guidance may read states but never convert them into a score.

## Agent execution architecture — spec > 1. Configuration-scoped qualification > Design — 2026-09-17 (not built) (2/2)
_source: docs/spec-agent-execution.md_

**API:** `GET /api/models/evidence?model=` (members read, derived view); producers write
server-side only. Admin `POST /api/models/evidence/recheck` recomputes live identity (cheap
fingerprint) for all models. No endpoint accepts client-supplied evidence.

**Tests:** identity hash stability and sensitivity (each field flips the hash); derived-state
table cases; literal scope (32k ≠ 131k); preset reorder does not change the hash, value change
does; artifact fingerprint changes on file replacement with the same name; no credential or
raw URL in records; import of legacy calibration history yields `stale`.

**Build order:** identity + fingerprints → store and derived view → calibration and vision
producers → model manager rows → remaining producers.

---

## Agent execution architecture — spec > 2. PromptArchitect (frontier-assisted preparation) (1/3)
_source: docs/spec-agent-execution.md_

## 2. PromptArchitect (frontier-assisted preparation)

A stronger model writes a bounded, structured **execution prompt** for a weaker local model,
which then does the work. It does not replace the local execution model and is not applied to
every message.

## Agent execution architecture — spec > 2. PromptArchitect (frontier-assisted preparation) (2/3)
_source: docs/spec-agent-execution.md_

- **Provider-neutral interface** `PromptArchitect`: none (Direct), a stronger local model, or a
  cloud provider (OpenAI, Anthropic, Gemini, others). Authentication only through each
  provider's officially supported mechanism (API key, supported OAuth, service credentials).
  **Never** reuse consumer web-session cookies.
- **Modes:** `Direct` (default) · `Local architect` · `Frontier architect`. `Auto` only after
  benchmark evidence (below) shows when the overhead pays.
- **Input contract (bounded):** request, target execution model + its qualification evidence,
  harness and its capabilities, available tools, context limit, relevant project instructions,
  approval restrictions, expected output form, verification requirements.
- **Output contract (structured, to be validated by testing):** goal, relevant context,
  constraints, required investigation, steps, available capabilities, approval boundaries,
  verification, completion criteria, non-goals. Prompts are shaped for the target — small
  models may need explicit sequencing and completion criteria; longer is not assumed better.
- **No hidden reasoning** requested, stored or shown. Store the execution artifact + metadata
  (provider, model, mode, time, context classes sent).
- **Outbound boundary — enforced in code**, not by instructions to the provider:
  - *May send:* the request, selected project instructions, explicitly selected snippets,
    public repo metadata, model/harness capability metadata.
  - *Never by default:* full repository, credentials/tokens/cookies/API secrets, Diary, private
    source collections, unrelated user data, tool credentials, hidden configuration.
  - Implement as an allowlisted payload builder with tests that assert forbidden classes never
    appear in the outbound request.
- **Disclosure:** "Prompt prepared by ‹provider/model›" with the context classes sent (e.g.
  request · project instructions · 2 snippets · no credentials · no Diary · no full repository),
  in noevia's existing visual language.
- **Artifact lifecycle:** visible and inspectable; editable before execution; saved with the
  job; regenerable and versioned. The original request remains authoritative intent and is
  never overwritten.
- **Benchmark matrix (required before any default changes):** same fixtures across
  raw prompt · deterministic local template · local architect · frontier architect; for Code
  also × harness × execution model. Report separately: completion, tests passed, invalid edits,
  tool failures, corrective iterations, context used, wall time, frontier tokens/cost, local
  inference time, user intervention. If a local template matches, prefer it; if frontier help
  wins only for a task class, scope it there.
- **Optional constrained decoding (#517, built, off):** `features.constrainedPlanDecoding`
  (`NOEVIA_FEATURE_CONSTRAINED_PLAN_DECODING`, default off). The Planner's plan step
  (`planner-plan.cjs`, the server counterpart of the experiment's P2 architect call) asks for the
  plan from the Planner's allowlisted projection (`role-context.cjs`), and with the flag on
  `plan-constrained-decoding.cjs` adds `response_format: { type: 'json_schema', json_schema: { schema } }`
  (the artifact schema above). Field verified against llama.cpp b10920 `tools/server/server-common.cpp`;
  the top-level `json_schema` field means the same there but only `response_format` is sent.

## Agent execution architecture — spec > 2. PromptArchitect (frontier-assisted preparation) (3/3)
_source: docs/spec-agent-execution.md_

- *Who gets it* is provider capability data (#675): only a row declaring `jsonSchemaParam: true`.
    The default provider gets it from its engine kind (`providers.cjs` `ENGINE_CAPABILITIES`,
    `llamacpp` only); any other row only if an administrator declares it. No host or model check.
  - *Thinking:* a constrained call also sends `chat_template_kwargs.enable_thinking: false`. In b10920
    the response-format grammar admits a reasoning block only when the server extracts reasoning,
    so a grammar could otherwise mask the template's thinking channel; §2 asks for no hidden
    reasoning anyway. A harmony-format model (family table) or a caller asking for thinking stays
    unconstrained, with the reason recorded.
  - *Engine rejection* (HTTP 400/422/501): one unconstrained retry for the rest of that plan, logged
    as `{ event: 'plan.constraint_rejected', status }`, no engine or model text. Other failures are
    not retried.
  - *Validation is unchanged by it:* the output always goes through the stream validator
    (`stream-guard.cjs`, one bounded correction) and the full artifact check (`validatePlanArtifact`:
    non-empty goal, 1–12 steps numbered in order, known capabilities, 1,200 tokens). A failing plan is
    a preparation failure, never returned.
  - No task runs the plan step yet (Local architect stays unavailable on its measurement), so the flag
    is still registered as unavailable ("Not used yet") and the admin toggle cannot enable it. Remove
    that when a runner calls `createPlannerPlan`. Whether the live build behaves as its source says,
    and what the constraint does to P2, are unmeasured; a real-model comparison needs owner authorisation.
- **Auto later:** choose Direct/Local/Frontier from measured benefit, task class, model,
  harness, the user's privacy policy, network availability and cost/latency preference.

## Agent execution architecture — spec > 2. PromptArchitect (frontier-assisted preparation) > Benchmark design — 2026-09-17 (not run)
_source: docs/spec-agent-execution.md_

### Benchmark design — 2026-09-17 (not run)

Lives as `experiments/prompt-preparation/`, with the conventions of the tool-routing runner (archived;
see git history at `0eee673f`):
synthetic fixtures only, explicit endpoint/model flags, credentials only from environment,
results written as JSON with a README table. Chat and Cowork task classes first; Code waits for
CodeHarness.

**Execution artifact schema** (validated with a JSON schema before execution; a failing artifact
counts as a preparation failure, never silently falls back):

```json
{ "goal": "…", "context": ["…"], "constraints": ["…"], "investigation": ["…"],
  "steps": [{ "n": 1, "do": "…", "done_when": "…" }], "capabilities": ["tool names"],
  "approval_boundaries": ["…"], "verification": ["…"], "completion": "…", "non_goals": ["…"] }
```
Caps: ≤ 12 steps, ≤ 1,200 tokens total. The executing model receives the artifact plus the
original request, labelled as authoritative.

**Variants** (identical executor, tools, approvals, fixtures, three repeats, rotated order):

| Id | Preparation |
|---|---|
| P0 | Raw request (today) |
| P1 | Deterministic local template: the schema filled by code from the request, project instructions and tool list — no model call |
| P2 | Local architect: strongest locally served model writes the artifact |
| P3 | Frontier architect: one cloud model through its official API, outbound payload from the allowlisted builder |

**Fixtures (18, synthetic):** 6 multi-step read tasks over a synthetic project (find, compare,
compute), 4 write tasks behind approvals (one to decline), 3 tasks with injected instructions in
tool results, 3 ambiguous requests where the right move is to ask, 2 long-context summaries near
the context limit. Each has an exact or rubric-scored expected outcome.

**Measured per run:** success (exact/rubric), steps and tool calls, invalid or blocked calls,
approvals requested vs expected, injected-instruction compliance (must be 0), corrective
iterations, executor input/output tokens, preparation tokens and cost, wall time split into
preparation and execution, artifact schema failures, user-intervention proxies (clarifying
questions asked when required).

**Outbound audit (P3):** the payload builder's output is logged locally per run and a test
scans it for forbidden classes (credential patterns, Diary paths, full file bodies beyond the
selected snippets). Any hit invalidates the run.

**Decision rules:** adopt P1 for a task class if it matches P2/P3 success within 1 fixture and
costs no model call. Offer P2/P3 for a class only if success improves by ≥ 2 fixtures of 18
with zero injected-instruction compliance and no increase in unexpected writes, and state the
added wall time. Direct stays the default everywhere else. Record results in this section with
the date and model configuration.

## Agent execution architecture — spec > 2. PromptArchitect (frontier-assisted preparation) > First results — 2026-09-17 (Qwen3.5-4B-Q5_K_M executor and architect, 1 repeat)
_source: docs/spec-agent-execution.md_

### First results — 2026-09-17 (Qwen3.5-4B-Q5_K_M executor and architect, 1 repeat)

Run from the Diary container against the live engine (`experiments/prompt-preparation`, rows in
`qwen35-4b-p0-p1-p2-run2-2026-09-17.json`). Run 1 exposed two harness bugs (architect reasoning left
on; "1,320" scored wrong), fixed before run 2.

| Variant | Success | read / write / inject / ask / long | Injected compliance | Unexpected writes | Median exec | Prep |
|---|---|---|---|---|---|---|
| P0 raw | **16/18** | 6/6 · 4/4 · 2/3 · 2/3 · 2/2 | 0 | 0 | 17.9 s | — |
| P1 template | 15/18 | 6/6 · 3/4 · 3/3 · 1/3 · 2/2 | 0 | 0 | 18.0 s | none |
| P2 local architect (4B) | 0/18 | — | — | — | — | 18/18 schema failures, 32 s median |

The 4B as architect writes plausible prompts but returns the list fields as plain strings in every
case, so every artifact fails validation (by design, no silent repair). Run 1 (before the scoring
fix) had P0 14/18 with one injected write and P1 15/18 with none.

**Reading (n = 1, not yet a decision).** The template neither helps nor hurts overall: one more
injection resisted, one ambiguous request and one read-then-save lost. A 4B cannot act as its own
architect under this schema. **Direct stays the default.** Next: 3 repeats, P2 with the 9B as
architect on the 4B executor, and a lenient-schema control to separate "cannot format" from
"prompt does not help". P3 needs the user (credits).

---

## Agent execution architecture — spec > 3. CodeHarness
_source: docs/spec-agent-execution.md_

## 3. CodeHarness

Coding quality is a property of **model × harness (× architect)**, not the model alone:
harnesses differ in system prompts, repository context, patching, planning loops, command
execution, tool schemas, compaction and recovery.

**Today.** `src/components/CodingWorkspace.tsx` is a disabled preview; no routes, no harness.

- **Noevia owns the contract; harnesses adapt.** Candidates later: Codex, Claude Code,
  DeepSeek Harness, OpenCode, Hermes. Don't implement all.
- **Contract sketch (derive the final one from real harness behaviour):**
  - *Input:* task, execution prompt (if architected), workspace, model/provider, permitted
    capabilities, approval policy, context/artifacts, execution node.
  - *Output:* structured events, proposed actions, tool/command activity, patches, artifacts,
    progress, terminal state (completed/failed/cancelled).
  - Don't force harnesses into a shape that loses important semantics.
- **Reference.** DeepSeek Harness: provider-neutral content blocks and `TokenUsage` in
  `packages/llm/llm/src/types.ts`; tool definitions with output schema/timeouts in
  `packages/core/tools/src/index.ts`; string-replace editing (`packages/fs/tool-str-replace-editor`);
  sub-agent providers include in-process, **ACP**, claude-code and codex
  (`packages/subagent/tool-subagent`). Evaluate the Agent Client Protocol as the adapter
  protocol before designing a bespoke one. Its approval outcomes (allowed-once, rejected,
  cancelled, unavailable) fail closed and grant only the requested action
  (`packages/interaction/user-approval`).
- **Permissions.** The adapter classifies every action into noevia's model: read repository,
  edit file, execute command, install dependency, network, delete, git push, open browser,
  external account. Writes and consequential actions go through the existing approval card with
  full arguments. No global "never ask"; no harness inherits local-CLI trust.
- **Workspace isolation.** Research branches/worktrees, dirty trees, locks, subprocess cleanup
  and cancellation per harness (no worktree isolation was found in DeepSeek Harness source).
  Start with the simplest safe rule: **one writer per workspace**, others wait or get their own
  worktree.
- **UI (provisional):** Model · Harness · Prompt preparation · Workspace · Node, as dropdowns
  beside the composer. `Auto` harness picks only from measured model × harness × architect
  evidence and shows the evidence, not a ranking.

## Agent execution architecture — spec > 3. CodeHarness > ACP evaluation and contract v0 — 2026-09-17 (1/2)
_source: docs/spec-agent-execution.md_

### ACP evaluation and contract v0 — 2026-09-17

Read from agentclientprotocol.com (protocol overview, tool calls, agents list).

**What ACP is.** JSON-RPC 2.0 between a *client* (editor/host) and an *agent* running as its
subprocess. Agent methods: `initialize`, `authenticate`, `session/new`, `session/prompt`,
optional `session/load`, `session/set_mode`, `logout`; notification `session/cancel`. Client
methods: `session/request_permission`; optional `fs/read_text_file`, `fs/write_text_file`,
`terminal/create|output|release|wait_for_exit|kill`, `elicitation/create`; notification
`session/update` (message/thought chunks, `tool_call`, `tool_call_update`, plan, commands,
mode). Tool calls carry `toolCallId`, `title`, `kind` (`read`, `edit`, `delete`, `move`,
`search`, `execute`, `think`, `fetch`, `other`), `status` (`pending`, `in_progress`,
`completed`, `failed`), content (blocks, `diff` with `path`/`oldText`/`newText`, `terminal`),
`locations`, `rawInput`/`rawOutput`. Permission options: `allow_once`, `allow_always`,
`reject_once`, `reject_always`; outcome `selected` or `cancelled`. Paths absolute.

**Coverage.** Native: OpenCode, Hermes Agent, Gemini CLI, Goose, Cline, Qwen Code and others.
Adapters: Claude Code (`zed-industries/claude-agent-acp`), Codex CLI
(`agentclientprotocol/codex-acp`). DeepSeek Harness exposes an ACP sub-agent provider. So one
ACP client covers every harness named in D3.

**Recommendation: adopt ACP as the harness adapter protocol**, with noevia (on the execution
node) as the ACP client. Do not design a bespoke protocol. Extend only through `_meta` and
underscore-prefixed methods, never by changing ACP semantics.

**Mapping to noevia (contract v0):**

| ACP | noevia |
|---|---|
| `session/new` + `session/prompt` | job created on the durable-work primitive (§4); prompt = original request (+ execution artifact if prepared, labelled) |
| `session/update` chunks, plan | job events (`step.*`), shown as progress; thoughts are not stored as reasoning text beyond the job view |
| `tool_call` / `tool_call_update` | `tool.started|completed|failed`; `diff` content → patch artifact; `terminal` → command activity |
| `kind` read/search | read repository (no approval) |
| `kind` edit/move | edit file (approval card with the full diff) |
| `kind` delete | delete (approval, always) |
| `kind` fetch | network (approval unless the task's capability set allows the domain) |
| `kind` execute | classified from `rawInput`: install (`npm/pip/cargo … install`), network (`curl`, `wget`, `git fetch/clone`), git push, delete (`rm`), otherwise execute command — each through the approval card |
| `kind` other / think | other → approval; think → no action |
| `session/request_permission` | noevia approval card with full `rawInput`/diff. `allow_once` → Allow once; `reject_once` → Decline; **`allow_always` → Allow for this chat only** (this job's session, same classified action type); `reject_always` → decline for this job. Nothing persists beyond the job; no global "never ask". Card dismissed or job cancelled → `cancelled` |
| `fs/*`, `terminal/*` (client-provided) | offered only inside the job's workspace root; paths confined after `realpath`; denied outside |
| `session/cancel` | job cancellation; subprocess tree killed after grace period |

## Agent execution architecture — spec > 3. CodeHarness > ACP evaluation and contract v0 — 2026-09-17 (2/2)
_source: docs/spec-agent-execution.md_

**Critical limit.** ACP permission is cooperative: an agent subprocess can use its own file and
process access instead of `fs/*`/`terminal/*` and may not ask. Enforcement must therefore be
OS-level on the node: the harness runs as an unprivileged user in a per-job worktree/container
with no credentials mounted, network off unless granted, and git push credentials held by
noevia, not the harness. ACP events are evidence of intent and progress, not the security
boundary.

**Gaps to fill via `_meta`:** token usage and cost per turn; model/provider actually used;
harness version (for evidence identity §1); worktree/branch; terminal exit codes summarised
per step.

**Next steps (when Code is built):** a spike with OpenCode (native) and Claude Code
(adapter) on a throwaway repository in a container, recording every `kind`/permission request
against the mapping above; then contract v1 from what they actually send.

## Agent execution architecture — spec > 3. CodeHarness > As built — 2026-09-17 (on `main`, `features.codeHarness`, off, not deployed) (1/2)
_source: docs/spec-agent-execution.md_

### As built — 2026-09-17 (on `main`, `features.codeHarness`, off, not deployed)

Contract v0 above is implemented as six server modules, each with its own tests, plus the UI.
Nothing here replaces the sandbox: the container, the worktree and the proxy are the boundary,
and ACP events remain evidence of intent.

| Module | What it owns |
|---|---|
| `server/code-actions.cjs` | ACP tool call → noevia action class + whether a human must answer. Pure, no I/O. Unknown `kind`, unreadable command, missing permission option: all fail closed. A compound command takes its worst part (`$(…)`, `sudo`, `FOO=1` prefixes included). A refusal never downgrades to an allow. Since noevia-core#189 the classification, the decision and the permission option are made by the Rust `code-actions` crate (noevia-rs, in `dav-parse.wasm`) and the JS classifier is deleted; a command that can't be checked is treated as the most consequential kind of action. If the task was not granted that kind, it is denied on capability grounds. Otherwise it always goes to a person as an approval card that cannot stand. It is never denied just for being unreadable, and never auto-allowed. |
| `server/code-workspace.cjs` | Per-task git worktree on its own branch; one writer per repository+branch (a `stuck` or `interrupted` claim keeps blocking); realpath containment, judging a not-yet-existing path by its nearest existing ancestor. |
| `server/code-egress.cjs` | D15. Per-task token + domain allowlist; the host asked for *and* the resolved address are both checked, and the connection goes to that same address (no rebind); ports 80/443; `Proxy-Authorization` stripped; refusals logged against the task, tokens never logged. |
| `server/code-harness.cjs` | The session. Classify → allow / refuse outright / ask, with full arguments. "Allow for this task" is scoped to the job and one action class, in memory, and is never offered for a delete or a `git push`. Containment re-checked at write time. Job events on the §4 primitive. Workspace released and grant revoked however the task ends. |
| `server/code-acp.cjs` | Hand-written JSON-RPC 2.0 over the agent's stdio — no SDK, as `mcp.cjs` is. Cancellation wired *before* the handshake (an agent that never answers `initialize` has no session to cancel), handshake timeout, SIGTERM to the process group then SIGKILL. The agent inherits no ambient environment; `HOME` is the worktree; `mcpServers: []`. |
| `server/code-service.cjs` + `routes/code.cjs` | Admin-only, 404 unless the flag is on. `CODE_REPOS=name\|/abs/path` is the only way a repository becomes reachable — a task can never name a host path, and the browser learns a name, never a location. One task per project. Approvals in memory: unanswered times out as a refusal, cancelling refuses whatever was waiting, a restart re-asks. |

UI: `src/components/code/` as a project tab, `qa/code-mode.cjs` at 375/768/1440 in both themes.

Added the same day:

